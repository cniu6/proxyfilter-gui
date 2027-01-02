//! Downloading the data behind `geosite:`, `geoip:` and `list:` rules. Nothing
//! is fetched unless the user asks; rules read whatever is on disk.

use super::UnifiedCore;
use proxyfilter_core::rulesets;
use reqwest::{redirect, Client, Url};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::task::JoinHandle;

/// v2fly's published data. The checksum file sits beside each, as `.sha256sum`.
const GEOSITE_URL: &str =
    "https://github.com/v2fly/domain-list-community/releases/latest/download/dlc.dat";
const GEOIP_URL: &str = "https://github.com/v2fly/geoip/releases/latest/download/geoip.dat";

const MAX_GEO: usize = 96 * 1024 * 1024;
const MAX_LIST: usize = 8 * 1024 * 1024;
const MAX_CHECKSUM: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RuleDataFault {
    /// The download proxy is not an HTTP or HTTPS address.
    Proxy,
    Network,
    TooLarge,
    /// The file is not what its checksum says, or not rule data at all.
    Rejected,
    Storage,
    /// Downloaded, but the rules could not be reloaded with it.
    Apply,
}

/// When each geo file was downloaded; `None` when it has not been.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct RuleDataStatus {
    pub(crate) geosite: Option<SystemTime>,
    pub(crate) geoip: Option<SystemTime>,
}

fn modified(path: PathBuf) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

fn is_disallowed_ip(ip: std::net::IpAddr) -> bool {
    match ip.to_canonical() {
        std::net::IpAddr::V4(v4) => {
            let oct = v4.octets();
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                || (oct[0] == 100 && (64..=127).contains(&oct[1]))
        }
        std::net::IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || v6.is_unique_local()
                || v6.is_unicast_link_local()
        }
    }
}

fn allowed_url(url: &Url, github_only: bool) -> bool {
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    if let Some(domain) = url.domain() {
        return !domain.is_empty()
            && (!github_only
                || domain == "github.com"
                || domain.ends_with(".githubusercontent.com"));
    }
    if github_only {
        return false;
    }
    let bare = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    bare.parse::<std::net::IpAddr>()
        .is_ok_and(|ip| !is_disallowed_ip(ip))
}

fn client(proxy: &str, github_only: bool) -> Result<Client, RuleDataFault> {
    let redirects = redirect::Policy::custom(move |attempt| {
        if allowed_url(attempt.url(), github_only) && attempt.previous().len() < 5 {
            attempt.follow()
        } else {
            attempt.error("redirect not allowed")
        }
    });
    let mut builder = Client::builder()
        .redirect(redirects)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(600))
        .user_agent(concat!("ProxyFilterGUI/", env!("CARGO_PKG_VERSION")));
    let proxy = proxy.trim();
    builder = if proxy.is_empty() {
        builder.no_proxy()
    } else {
        let url = Url::parse(proxy).map_err(|_| RuleDataFault::Proxy)?;
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
            return Err(RuleDataFault::Proxy);
        }
        builder.proxy(reqwest::Proxy::all(url).map_err(|_| RuleDataFault::Proxy)?)
    };
    builder.build().map_err(|_| RuleDataFault::Network)
}

async fn fetch(client: &Client, url: &str, limit: usize) -> Result<Vec<u8>, RuleDataFault> {
    let mut response = client
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|_| RuleDataFault::Network)?;
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| RuleDataFault::Network)? {
        if body.len() + chunk.len() > limit {
            return Err(RuleDataFault::TooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// A geo file, only if it matches the checksum published beside it.
async fn fetch_geo(client: &Client, url: &str) -> Result<Vec<u8>, RuleDataFault> {
    let sums = fetch(client, &format!("{url}.sha256sum"), MAX_CHECKSUM).await?;
    let expected = String::from_utf8_lossy(&sums)
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let body = fetch(client, url, MAX_GEO).await?;
    let found: String = Sha256::digest(&body)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if found != expected || !rulesets::looks_like_dat(&body) {
        return Err(RuleDataFault::Rejected);
    }
    Ok(body)
}

/// A list with at least one usable entry, and how many lines were not.
async fn fetch_list(client: &Client, url: &str) -> Result<(Vec<u8>, usize, usize), RuleDataFault> {
    let body = fetch(client, url, MAX_LIST).await?;
    let text = std::str::from_utf8(&body).map_err(|_| RuleDataFault::Rejected)?;
    // A web page answered in place of a list.
    if text.trim_start().starts_with('<') {
        return Err(RuleDataFault::Rejected);
    }
    let (entries, skipped) = rulesets::list_counts(text);
    if entries == 0 {
        return Err(RuleDataFault::Rejected);
    }
    Ok((body, entries, skipped))
}

fn rule_sets_dir(data_dir: &Path) -> Result<PathBuf, RuleDataFault> {
    let dir = data_dir.join(rulesets::DIRECTORY);
    match std::fs::symlink_metadata(&dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(RuleDataFault::Storage);
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir_all(&dir).map_err(|_| RuleDataFault::Storage)?;
            let meta = std::fs::symlink_metadata(&dir).map_err(|_| RuleDataFault::Storage)?;
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(RuleDataFault::Storage);
            }
        }
        Err(_) => return Err(RuleDataFault::Storage),
    }
    Ok(dir)
}

fn stage_file(dir: &Path, body: &[u8]) -> Result<tempfile::NamedTempFile, RuleDataFault> {
    use std::io::Write;
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|_| RuleDataFault::Storage)?;
    file.write_all(body).map_err(|_| RuleDataFault::Storage)?;
    file.as_file()
        .sync_all()
        .map_err(|_| RuleDataFault::Storage)?;
    Ok(file)
}

/// Download both geo files into `data_dir`; neither is replaced unless both
/// arrived whole.
pub(super) async fn save_geo(data_dir: &Path, proxy: &str) -> Result<(), RuleDataFault> {
    let client = client(proxy, true)?;
    let site = fetch_geo(&client, GEOSITE_URL).await?;
    let ips = fetch_geo(&client, GEOIP_URL).await?;
    let dir = rule_sets_dir(data_dir)?;
    let site_tmp = stage_file(&dir, &site)?;
    let ips_tmp = stage_file(&dir, &ips)?;
    site_tmp
        .persist(dir.join(rulesets::GEOSITE_FILE))
        .map_err(|_| RuleDataFault::Storage)?;
    ips_tmp
        .persist(dir.join(rulesets::GEOIP_FILE))
        .map_err(|_| RuleDataFault::Storage)?;
    Ok(())
}

/// Download one list into `data_dir`; `(usable entries, skipped lines)`.
pub(super) async fn save_list(
    data_dir: &Path,
    url: &str,
    proxy: &str,
) -> Result<(usize, usize), RuleDataFault> {
    let parsed = Url::parse(url).map_err(|_| RuleDataFault::Rejected)?;
    if !allowed_url(&parsed, false) {
        return Err(RuleDataFault::Rejected);
    }
    let client = client(proxy, false)?;
    let (body, entries, skipped) = fetch_list(&client, parsed.as_str()).await?;
    store(data_dir, &rulesets::list_file(url), &body)?;
    Ok((entries, skipped))
}

/// Replace `name` in the data folder, whole or not at all.
fn store(data_dir: &Path, name: &str, body: &[u8]) -> Result<(), RuleDataFault> {
    let dir = rule_sets_dir(data_dir)?;
    let file = stage_file(&dir, body)?;
    file.persist(dir.join(name))
        .map_err(|_| RuleDataFault::Storage)?;
    Ok(())
}

impl UnifiedCore {
    pub(crate) fn rule_data_status(&self) -> RuleDataStatus {
        let dir = self.data_dir.join(rulesets::DIRECTORY);
        RuleDataStatus {
            geosite: modified(dir.join(rulesets::GEOSITE_FILE)),
            geoip: modified(dir.join(rulesets::GEOIP_FILE)),
        }
    }

    /// When the list at `url` was downloaded.
    pub(crate) fn rule_list_updated(&self, url: &str) -> Option<SystemTime> {
        modified(
            self.data_dir
                .join(rulesets::DIRECTORY)
                .join(rulesets::list_file(url)),
        )
    }

    /// Delete the download of a list that is no longer subscribed.
    pub(crate) fn forget_rule_list(&self, url: &str) {
        let target = rulesets::list_file(url);
        let shared = self
            .config
            .read()
            .rule_lists
            .iter()
            .any(|list| list.url == url || rulesets::list_file(&list.url) == target);
        if shared {
            return;
        }
        let path = self.data_dir.join(rulesets::DIRECTORY).join(target);
        if let Err(error) = std::fs::remove_file(path) {
            tracing::debug!(%error, "rule list file not removed");
        }
    }

    /// Download both geo files. `proxy` is empty for a direct connection.
    pub(crate) fn download_geo_data(
        self: &Arc<Self>,
        proxy: String,
    ) -> JoinHandle<Result<(), RuleDataFault>> {
        let core = Arc::clone(self);
        self.runtime().spawn(async move {
            save_geo(&core.data_dir, &proxy).await?;
            tokio::task::spawn_blocking(move || core.reload_rule_data())
                .await
                .map_err(|_| RuleDataFault::Apply)?
        })
    }

    /// Download one subscribed list; `(usable entries, skipped lines)`.
    pub(crate) fn download_rule_list(
        self: &Arc<Self>,
        url: String,
        proxy: String,
    ) -> JoinHandle<Result<(usize, usize), RuleDataFault>> {
        let core = Arc::clone(self);
        self.runtime().spawn(async move {
            let counts = save_list(&core.data_dir, &url, &proxy).await?;
            tokio::task::spawn_blocking(move || core.reload_rule_data())
                .await
                .map_err(|_| RuleDataFault::Apply)??;
            Ok(counts)
        })
    }

    /// Apply the configuration again, which reads the new files.
    fn reload_rule_data(&self) -> Result<(), RuleDataFault> {
        let cfg = self.config.read().clone();
        self.apply_config(cfg)
            .map(drop)
            .map_err(|_| RuleDataFault::Apply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Answers each request with the body filed under its path, or 404.
    async fn serve(pages: Vec<(&'static str, Vec<u8>)>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut request = [0; 1024];
                let n = stream.read(&mut request).await.unwrap_or(0);
                let text = String::from_utf8_lossy(&request[..n]).into_owned();
                let path = text.split_whitespace().nth(1).unwrap_or_default();
                let (status, body) = match pages.iter().find(|p| p.0 == path) {
                    Some(page) => ("200 OK", page.1.clone()),
                    None => ("404 Not Found", Vec::new()),
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(&body).await;
            }
        });
        base
    }

    #[tokio::test]
    async fn a_download_is_kept_only_when_it_is_what_it_claims() {
        // One GeoSite entry with the code `A` and no domains.
        let dat = vec![0x0a, 3, 0x0a, 1, b'A'];
        let sum: String = Sha256::digest(&dat)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let base = serve(vec![
            ("/good", dat.clone()),
            ("/good.sha256sum", format!("{sum}  good\n").into_bytes()),
            ("/bad", dat.clone()),
            ("/bad.sha256sum", b"0000  bad\n".to_vec()),
            (
                "/list",
                b"example.com\n+.example.org\nPROCESS-NAME,x\n".to_vec(),
            ),
            ("/page", b"<!doctype html>\nexample.com\n".to_vec()),
        ])
        .await;
        let client = client("", false).unwrap();
        let url = |path: &str| format!("{base}{path}");
        assert_eq!(fetch_geo(&client, &url("/good")).await, Ok(dat));
        assert_eq!(
            fetch_geo(&client, &url("/bad")).await,
            Err(RuleDataFault::Rejected)
        );
        assert_eq!(
            fetch_geo(&client, &url("/missing")).await,
            Err(RuleDataFault::Network)
        );
        let (_, entries, skipped) = fetch_list(&client, &url("/list")).await.unwrap();
        assert_eq!((entries, skipped), (2, 1));
        assert_eq!(
            fetch_list(&client, &url("/page")).await.err(),
            Some(RuleDataFault::Rejected)
        );
        assert_eq!(
            fetch(&client, &url("/list"), 4).await,
            Err(RuleDataFault::TooLarge)
        );
    }

    #[test]
    fn only_web_proxies_are_taken() {
        assert!(client("http://127.0.0.1:1080", true).is_ok());
        for bad in ["socks5://127.0.0.1:1080", "127.0.0.1:1080", "nonsense"] {
            assert_eq!(client(bad, true).err(), Some(RuleDataFault::Proxy), "{bad}");
        }
    }
}
