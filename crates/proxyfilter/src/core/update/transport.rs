//! End-to-end TLS even when a user selects a GitHub CONNECT proxy.
use super::{release, Asset, Check, Download, Fault, Target};
use reqwest::{redirect, Client, Response, StatusCode, Url};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

const API: &str = "https://api.github.com/repos/cniu6/proxyfilter-gui/releases";
const MAX_METADATA: usize = 1024 * 1024;

pub(super) fn allowed_redirect(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(
            url.host_str(),
            Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com")
        )
}

pub(super) fn client(proxy: &str) -> Result<Client, Fault> {
    let mut builder = Client::builder()
        .user_agent(concat!("ProxyFilterGUI/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .no_proxy()
        .referer(false)
        .connect_timeout(Duration::from_secs(8))
        .read_timeout(Duration::from_secs(20))
        .redirect(redirect::Policy::custom(|attempt| {
            // Do not follow redirects from the metadata API, which supplies the trusted digest.
            if attempt.previous().len() <= 3
                && allowed_redirect(attempt.url())
                && attempt.previous().first().and_then(Url::host_str) == Some("github.com")
            {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }));
    if !proxy.is_empty() {
        let url = Url::parse(proxy).map_err(|_| Fault::Proxy)?;
        if proxy.len() > 512
            || !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.host_str().is_none()
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
            || url.port() == Some(0)
            || proxy.contains(['@', '\\'])
            || proxy.chars().any(char::is_whitespace)
        {
            return Err(Fault::Proxy);
        }
        builder = builder.proxy(reqwest::Proxy::https(url).map_err(|_| Fault::Proxy)?);
    }
    builder.build().map_err(|_| Fault::Network)
}

fn check_status(response: &Response) -> Result<(), Fault> {
    match response.status() {
        StatusCode::OK => Ok(()),
        StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => Err(Fault::RateLimit),
        _ => Err(Fault::Network),
    }
}

async fn metadata(client: &Client, suffix: &str) -> Result<Response, Fault> {
    client
        .get(format!("{API}{suffix}"))
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|_| Fault::Network)
}

async fn bounded_body(mut response: Response) -> Result<Vec<u8>, Fault> {
    check_status(&response)?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| Fault::Network)? {
        if bytes.len() + chunk.len() > MAX_METADATA {
            return Err(Fault::Metadata);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

pub(super) fn no_latest(list: &[u8]) -> Result<Check, Fault> {
    #[derive(serde::Deserialize)]
    struct Entry {
        prerelease: bool,
        draft: bool,
    }
    let entries: Vec<Entry> = serde_json::from_slice(list).map_err(|_| Fault::Metadata)?;
    if entries.iter().all(|item| item.prerelease || item.draft) {
        Ok(Check::Unpublished)
    } else {
        Err(Fault::Metadata)
    }
}

pub(super) async fn latest(proxy: &str, target: Target) -> Result<Check, Fault> {
    let client = client(proxy)?;
    let response = metadata(&client, "/latest").await?;
    if response.status() == StatusCode::NOT_FOUND {
        // An inaccessible repository also returns 404. Confirm public access before
        // telling a user the project hasn't published its first stable build.
        let list = bounded_body(metadata(&client, "?per_page=1").await?).await?;
        return no_latest(&list);
    }
    release::parse(
        &bounded_body(response).await?,
        env!("CARGO_PKG_VERSION"),
        target,
    )
}

pub(super) async fn download(
    proxy: &str,
    asset: Asset,
    count: &AtomicU64,
) -> Result<Download, Fault> {
    let response = client(proxy)?
        .get(&asset.url)
        .timeout(Duration::from_secs(300))
        .send()
        .await
        .map_err(|_| Fault::Network)?;
    receive(response, asset, count).await
}

pub(super) async fn receive(
    mut response: Response,
    asset: Asset,
    count: &AtomicU64,
) -> Result<Download, Fault> {
    check_status(&response)?;
    if response
        .content_length()
        .is_some_and(|length| length != asset.size)
    {
        return Err(Fault::InvalidAsset);
    }
    let mut builder = tempfile::Builder::new();
    builder.prefix("ProxyFilterGUI-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let staged = Download {
        dir: builder.tempdir().map_err(|_| Fault::Storage)?,
        asset,
    };
    let mut file = tokio::fs::File::create_new(staged.path())
        .await
        .map_err(|_| Fault::Storage)?;
    let mut hasher = Sha256::new();
    let mut received = 0;
    while let Some(chunk) = response.chunk().await.map_err(|_| Fault::Network)? {
        received += chunk.len() as u64;
        if received > staged.asset.size {
            return Err(Fault::InvalidAsset);
        }
        file.write_all(&chunk).await.map_err(|_| Fault::Storage)?;
        hasher.update(&chunk);
        count.store(received, Ordering::Relaxed);
    }
    if received != staged.asset.size || format!("{:x}", hasher.finalize()) != staged.asset.digest {
        return Err(Fault::InvalidAsset);
    }
    file.flush().await.map_err(|_| Fault::Storage)?;
    file.sync_all().await.map_err(|_| Fault::Storage)?;
    Ok(staged)
}
