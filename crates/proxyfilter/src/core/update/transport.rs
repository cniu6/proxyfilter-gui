//! End-to-end TLS for direct GitHub access, explicit CONNECT proxies, and HTTPS mirrors.
use super::{release, Asset, Check, Download, Fault, Target, UpdateRoute};
use reqwest::{header::HeaderMap, redirect, Client, Response, StatusCode, Url};
use sha2::{Digest, Sha256};
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::AsyncWriteExt;

const API: &str = "https://api.github.com/repos/cniu6/proxyfilter-gui/releases";
#[cfg(test)]
pub(super) const API_URL_FOR_TEST: &str = API;
const MAX_METADATA: usize = 1024 * 1024;
const MAX_ROUTE_INPUT: usize = 2048;
const MAX_SINGLE_URL: usize = 512;
const MAX_MIRRORS: usize = 16;

pub(super) const BUILTIN_MIRRORS: &[&str] = &[
    "https://gh-proxy.com/",
    "https://gh-proxy.org/",
    "https://ghproxy.net/",
    "https://ghfast.top/",
    "https://gitclone.com/",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MirrorEndpoint {
    /// Normalized prefix without a trailing slash, e.g. `https://gh-proxy.com`.
    pub(super) prefix: String,
    /// Lowercase hostname, e.g. `gh-proxy.com`.
    pub(super) host: String,
    /// `gitclone.com` only serves `github.com/...` downloads, never `api.github.com`.
    pub(super) gitclone: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum UpdateRouteSpec {
    /// Empty or `"auto"`: Direct (fast-fail) followed by compatible built-in mirrors.
    Auto,
    /// `"direct"`: Direct only, no mirrors or proxy.
    Direct,
    /// Explicit HTTP/HTTPS forward proxy preserving strict CONNECT tunnel behavior.
    ForwardProxy(Url),
    /// One or more user-specified HTTPS mirror prefixes tried in order only.
    Mirrors(Vec<MirrorEndpoint>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Candidate {
    Direct,
    ForwardProxy(Url),
    Mirror(MirrorEndpoint),
}

impl Candidate {
    pub(super) fn route(&self) -> UpdateRoute {
        match self {
            Self::Direct => UpdateRoute::Direct,
            Self::ForwardProxy(_) => UpdateRoute::Proxy,
            Self::Mirror(mirror) => UpdateRoute::Mirror(mirror.host.clone()),
        }
    }

    pub(super) fn target_url(&self, original: &str) -> Option<String> {
        match self {
            Self::Direct | Self::ForwardProxy(_) => Some(original.to_owned()),
            Self::Mirror(mirror) => rewrite_mirror_url(mirror, original),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct AttemptTimeouts {
    connect: Duration,
    headers: Duration,
}

impl AttemptTimeouts {
    fn for_candidate(candidate: &Candidate, has_fallback: bool, is_download: bool) -> Self {
        if has_fallback {
            match candidate {
                Candidate::Direct => Self {
                    connect: Duration::from_millis(2500),
                    headers: Duration::from_millis(3500),
                },
                Candidate::Mirror(_) | Candidate::ForwardProxy(_) => Self {
                    connect: Duration::from_secs(4),
                    headers: Duration::from_secs(if is_download { 10 } else { 8 }),
                },
            }
        } else {
            Self {
                connect: Duration::from_secs(8),
                headers: Duration::from_secs(if is_download { 300 } else { 15 }),
            }
        }
    }
}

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

pub(super) fn allowed_mirror_redirect(url: &Url, mirror_host: &str) -> bool {
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return false;
    }
    let Some(host) = bare_host(url) else {
        return false;
    };
    let host_lower = host.to_ascii_lowercase();
    let mirror_bare = mirror_host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(mirror_host)
        .to_ascii_lowercase();
    host_lower == mirror_bare
        || host_lower == "github.com"
        || (host_lower.ends_with(".githubusercontent.com")
            && host_lower.len() > ".githubusercontent.com".len())
}

fn is_private_or_local_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    a == 0
        || a >= 240
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || (a == 100 && (b & 0xc0) == 64)
        || (a == 198 && (b == 18 || b == 19))
}

fn is_private_or_local_ipv6(ip: Ipv6Addr) -> bool {
    let seg = ip.segments();
    if seg[0] == 0 && seg[1] == 0 && seg[2] == 0 && seg[3] == 0 && seg[4] == 0 && seg[5] == 0xffff {
        let v4 = Ipv4Addr::new(
            (seg[6] >> 8) as u8,
            (seg[6] & 0xff) as u8,
            (seg[7] >> 8) as u8,
            (seg[7] & 0xff) as u8,
        );
        return is_private_or_local_ipv4(v4);
    }
    // NAT64 well-known prefix 64:ff9b::/96 and local-use NAT64 64:ff9b:1::/48.
    let is_nat64 = (seg[0] == 0x0064
        && seg[1] == 0xff9b
        && seg[2] == 0
        && seg[3] == 0
        && seg[4] == 0
        && seg[5] == 0)
        || (seg[0] == 0x0064 && seg[1] == 0xff9b && seg[2] == 0x0001);
    is_nat64
        || ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (seg[0] & 0xfe00) == 0xfc00
        || (seg[0] & 0xffc0) == 0xfe80
}

pub(super) fn is_private_or_local_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_private_or_local_ipv4(v4),
        IpAddr::V6(v6) => is_private_or_local_ipv6(v6),
    }
}

fn bare_host(url: &Url) -> Option<&str> {
    let host = url.host_str()?;
    Some(
        host.strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(host),
    )
}

fn is_ip_host(url: &Url) -> bool {
    bare_host(url).is_some_and(|h| h.parse::<IpAddr>().is_ok())
}

fn is_disallowed_mirror_host(url: &Url) -> bool {
    let Some(bare) = bare_host(url) else {
        return true;
    };
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => is_private_or_local_ipv4(v4),
            IpAddr::V6(v6) => is_private_or_local_ipv6(v6),
        };
    }
    let lower = bare.to_ascii_lowercase();
    lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".internal")
        || !lower.contains('.')
}

fn parse_common_url(raw: &str) -> Result<Url, Fault> {
    let lower = raw.to_ascii_lowercase();
    if raw.len() > MAX_SINGLE_URL
        || raw.contains(['@', '\\'])
        || raw.chars().any(char::is_whitespace)
        || lower.contains("..")
        || lower.contains("%2e%2e")
        || lower.contains(".%2e")
        || lower.contains("%2e.")
    {
        return Err(Fault::Proxy);
    }
    let url = Url::parse(raw).map_err(|_| Fault::Proxy)?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.host_str().is_none()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.port() == Some(0)
    {
        return Err(Fault::Proxy);
    }
    Ok(url)
}

fn parse_forward_proxy_url(raw: &str) -> Result<Url, Fault> {
    let url = parse_common_url(raw)?;
    if url.path() != "/" {
        return Err(Fault::Proxy);
    }
    Ok(url)
}

fn is_gitclone_host(host: &str) -> bool {
    host == "gitclone.com" || host.ends_with(".gitclone.com")
}

fn parse_mirror_url(raw: &str) -> Result<MirrorEndpoint, Fault> {
    let url = parse_common_url(raw)?;
    if url.scheme() != "https" || is_disallowed_mirror_host(&url) || url.path().contains("..") {
        return Err(Fault::Proxy);
    }
    let host = bare_host(&url).ok_or(Fault::Proxy)?.to_ascii_lowercase();
    let prefix = url.as_str().trim_end_matches('/').to_owned();
    let gitclone = is_gitclone_host(&host);
    Ok(MirrorEndpoint {
        prefix,
        host,
        gitclone,
    })
}

pub(super) fn parse_route(input: &str) -> Result<UpdateRouteSpec, Fault> {
    if input.len() > MAX_ROUTE_INPUT {
        return Err(Fault::Proxy);
    }
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return Ok(UpdateRouteSpec::Auto);
    }
    if trimmed.eq_ignore_ascii_case("direct") {
        return Ok(UpdateRouteSpec::Direct);
    }
    let tokens: Vec<&str> = trimmed
        .split(|ch: char| ch == ',' || ch.is_whitespace())
        .filter(|part| !part.is_empty())
        .collect();
    if tokens.is_empty() {
        return Ok(UpdateRouteSpec::Auto);
    }
    if tokens.len() == 1 {
        let token = tokens[0];
        let url = parse_common_url(token)?;
        let has_non_default_port = url.port().is_some_and(|p| p != 443);
        let is_forward_proxy = url.scheme() == "http"
            || (url.path() == "/"
                && (has_non_default_port || is_ip_host(&url) && url.port().is_some()));
        if is_forward_proxy {
            return parse_forward_proxy_url(token).map(UpdateRouteSpec::ForwardProxy);
        }
        let mirror = parse_mirror_url(token)?;
        return Ok(UpdateRouteSpec::Mirrors(vec![mirror]));
    }
    if tokens.len() > MAX_MIRRORS {
        return Err(Fault::Proxy);
    }
    let mut mirrors = Vec::with_capacity(tokens.len());
    for token in tokens {
        let mirror = parse_mirror_url(token)?;
        if !mirrors
            .iter()
            .any(|m: &MirrorEndpoint| m.prefix == mirror.prefix)
        {
            mirrors.push(mirror);
        }
    }
    Ok(UpdateRouteSpec::Mirrors(mirrors))
}

pub(super) fn rewrite_mirror_url(mirror: &MirrorEndpoint, target_url: &str) -> Option<String> {
    if mirror.gitclone {
        let rest = target_url.strip_prefix("https://github.com/")?;
        if mirror.prefix.ends_with("/github.com") {
            Some(format!("{}/{rest}", mirror.prefix))
        } else {
            Some(format!("{}/github.com/{rest}", mirror.prefix))
        }
    } else {
        let parsed = Url::parse(target_url).ok()?;
        if parsed.scheme() != "https" {
            return None;
        }
        Some(format!("{}/{target_url}", mirror.prefix))
    }
}

fn builtin_mirrors() -> Vec<MirrorEndpoint> {
    BUILTIN_MIRRORS
        .iter()
        .filter_map(|raw| parse_mirror_url(raw).ok())
        .collect()
}

/// The version, size and SHA-256 decide what gets installed, so they come only
/// from GitHub itself, directly or through the user's forward proxy. Mirrors
/// carry nothing but the download, which is checked against that digest.
pub(super) fn metadata_candidates(spec: &UpdateRouteSpec) -> Vec<Candidate> {
    match spec {
        UpdateRouteSpec::ForwardProxy(url) => vec![Candidate::ForwardProxy(url.clone())],
        _ => vec![Candidate::Direct],
    }
}

pub(super) fn candidates_for(
    spec: &UpdateRouteSpec,
    target_url: &str,
    preferred: Option<&UpdateRoute>,
) -> Vec<Candidate> {
    let mut list = match spec {
        UpdateRouteSpec::Auto => {
            let mut candidates = Vec::with_capacity(1 + BUILTIN_MIRRORS.len());
            candidates.push(Candidate::Direct);
            for mirror in builtin_mirrors() {
                if rewrite_mirror_url(&mirror, target_url).is_some() {
                    candidates.push(Candidate::Mirror(mirror));
                }
            }
            candidates
        }
        UpdateRouteSpec::Direct => vec![Candidate::Direct],
        UpdateRouteSpec::ForwardProxy(url) => vec![Candidate::ForwardProxy(url.clone())],
        UpdateRouteSpec::Mirrors(mirrors) => mirrors
            .iter()
            .filter(|mirror| rewrite_mirror_url(mirror, target_url).is_some())
            .cloned()
            .map(Candidate::Mirror)
            .collect(),
    };
    if let Some(pref) = preferred {
        if let Some(pos) = list.iter().position(|c| &c.route() == pref) {
            if pos > 0 {
                let winner = list.remove(pos);
                list.insert(0, winner);
            }
        }
    }
    list
}

fn base_client_builder(timeouts: AttemptTimeouts) -> reqwest::ClientBuilder {
    Client::builder()
        .user_agent(concat!("ProxyFilterGUI/", env!("PF_DISPLAY_VERSION")))
        .https_only(true)
        .no_proxy()
        .referer(false)
        .connect_timeout(timeouts.connect)
        .read_timeout(Duration::from_secs(20))
}

fn build_direct_or_proxy_client(
    proxy: Option<Url>,
    timeouts: AttemptTimeouts,
) -> Result<Client, Fault> {
    let mut builder = base_client_builder(timeouts).redirect(redirect::Policy::custom(|attempt| {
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
    if let Some(url) = proxy {
        builder = builder.proxy(reqwest::Proxy::https(url).map_err(|_| Fault::Proxy)?);
    }
    builder.build().map_err(|_| Fault::Network)
}

/// Rejects mirror DNS resolutions that point at loopback, private, link-local,
/// or NAT64 addresses (preventing DNS-rebinding SSRF via custom HTTPS mirrors).
struct PublicMirrorResolver;

pub(super) fn filter_public_mirror_addrs(
    addrs: impl IntoIterator<Item = std::net::SocketAddr>,
) -> Result<Vec<std::net::SocketAddr>, std::io::Error> {
    let mut public = Vec::new();
    for addr in addrs {
        if is_private_or_local_ip(addr.ip()) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "mirror hostname resolved to a non-public IP address",
            ));
        }
        public.push(addr);
    }
    if public.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "mirror hostname returned no public addresses",
        ));
    }
    Ok(public)
}

impl reqwest::dns::Resolve for PublicMirrorResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let resolved = tokio::net::lookup_host((host.as_str(), 443)).await?;
            let public = filter_public_mirror_addrs(resolved)?;
            let iter: reqwest::dns::Addrs = Box::new(public.into_iter());
            Ok(iter)
        })
    }
}

fn build_mirror_client(mirror_host: String, timeouts: AttemptTimeouts) -> Result<Client, Fault> {
    base_client_builder(timeouts)
        .dns_resolver(std::sync::Arc::new(PublicMirrorResolver))
        .redirect(redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() <= 5 && allowed_mirror_redirect(attempt.url(), &mirror_host)
            {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .map_err(|_| Fault::Network)
}

fn build_candidate_client(
    candidate: &Candidate,
    timeouts: AttemptTimeouts,
) -> Result<Client, Fault> {
    match candidate {
        Candidate::Direct => build_direct_or_proxy_client(None, timeouts),
        Candidate::ForwardProxy(url) => build_direct_or_proxy_client(Some(url.clone()), timeouts),
        Candidate::Mirror(mirror) => build_mirror_client(mirror.host.clone(), timeouts),
    }
}

/// Validates and builds a direct or explicit forward-proxy client.
/// Mirror lists are rejected here; use `latest`/`download` for mirror routing.
#[cfg(test)]
pub(super) fn client(proxy: &str) -> Result<Client, Fault> {
    let timeouts = AttemptTimeouts {
        connect: Duration::from_secs(8),
        headers: Duration::from_secs(15),
    };
    match parse_route(proxy)? {
        UpdateRouteSpec::Auto | UpdateRouteSpec::Direct => {
            build_direct_or_proxy_client(None, timeouts)
        }
        UpdateRouteSpec::ForwardProxy(url) => build_direct_or_proxy_client(Some(url), timeouts),
        UpdateRouteSpec::Mirrors(_) => Err(Fault::Proxy),
    }
}

fn check_status(response: &Response) -> Result<(), Fault> {
    match response.status() {
        StatusCode::OK => Ok(()),
        StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => {
            let now = SystemTime::now().duration_since(UNIX_EPOCH);
            let now = now.unwrap_or_default().as_secs();
            Err(Fault::RateLimit(limit_end(response.headers(), now)))
        }
        _ => Err(Fault::Network),
    }
}

/// When GitHub lifts its limit: `retry-after` seconds from now, or the reset
/// time of a used-up quota. Anything past a day is not believed.
pub(super) fn limit_end(headers: &HeaderMap, now: u64) -> Option<u64> {
    let number = |name: &str| headers.get(name)?.to_str().ok()?.parse::<u64>().ok();
    let end = match number("retry-after") {
        Some(wait) => now.saturating_add(wait),
        None if number("x-ratelimit-remaining") == Some(0) => number("x-ratelimit-reset")?,
        None => return None,
    };
    (end > now && end - now <= 86_400).then_some(end)
}

async fn metadata(
    client: &Client,
    url: &str,
    timeouts: AttemptTimeouts,
) -> Result<Response, Fault> {
    let req = client
        .get(url)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .timeout(Duration::from_secs(15))
        .send();
    tokio::time::timeout(timeouts.headers, req)
        .await
        .map_err(|_| Fault::Network)?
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

pub(super) async fn try_candidates<T, F, Fut>(
    candidates: Vec<Candidate>,
    is_download: bool,
    mut attempt: F,
) -> Result<(T, UpdateRoute), Fault>
where
    F: FnMut(Candidate, AttemptTimeouts) -> Fut,
    Fut: Future<Output = Result<T, Fault>>,
{
    if candidates.is_empty() {
        return Err(Fault::Network);
    }
    let total = candidates.len();
    let mut last_fault = Fault::Network;
    for (idx, candidate) in candidates.into_iter().enumerate() {
        let has_fallback = idx + 1 < total;
        let timeouts = AttemptTimeouts::for_candidate(&candidate, has_fallback, is_download);
        let route = candidate.route();
        match attempt(candidate, timeouts).await {
            Ok(value) => return Ok((value, route)),
            Err(Fault::Storage) => return Err(Fault::Storage),
            Err(fault) => {
                last_fault = fault;
            }
        }
    }
    Err(last_fault)
}

async fn fetch_latest_via(
    candidate: Candidate,
    timeouts: AttemptTimeouts,
    target: Target,
) -> Result<Check, Fault> {
    let latest_url = candidate
        .target_url(&format!("{API}/latest"))
        .ok_or(Fault::Network)?;
    let client = build_candidate_client(&candidate, timeouts)?;
    let response = metadata(&client, &latest_url, timeouts).await?;
    if response.status() == StatusCode::NOT_FOUND {
        // An inaccessible repository or stale mirror also returns 404. Confirm
        // public access on the same candidate before reporting unpublished.
        let list_url = candidate
            .target_url(&format!("{API}?per_page=1"))
            .ok_or(Fault::Network)?;
        let list = bounded_body(metadata(&client, &list_url, timeouts).await?).await?;
        return no_latest(&list);
    }
    release::parse(&bounded_body(response).await?, crate::VERSION, target)
}

pub(super) async fn latest(proxy: &str, target: Target) -> Result<(Check, UpdateRoute), Fault> {
    let spec = parse_route(proxy)?;
    try_candidates(metadata_candidates(&spec), false, |candidate, timeouts| {
        fetch_latest_via(candidate, timeouts, target)
    })
    .await
}

async fn fetch_download_via(
    candidate: Candidate,
    timeouts: AttemptTimeouts,
    asset: Asset,
    count: &AtomicU64,
) -> Result<Download, Fault> {
    count.store(0, Ordering::Relaxed);
    let url = candidate.target_url(&asset.url).ok_or(Fault::Network)?;
    let client = build_candidate_client(&candidate, timeouts)?;
    let req = client.get(&url).timeout(Duration::from_secs(300)).send();
    let response = tokio::time::timeout(timeouts.headers, req)
        .await
        .map_err(|_| Fault::Network)?
        .map_err(|_| Fault::Network)?;
    receive(response, asset, count).await
}

pub(super) async fn download(
    proxy: &str,
    asset: Asset,
    preferred: Option<UpdateRoute>,
    count: &AtomicU64,
) -> Result<(Download, UpdateRoute), Fault> {
    let spec = parse_route(proxy)?;
    let candidates = candidates_for(&spec, &asset.url, preferred.as_ref());
    try_candidates(candidates, true, |candidate, timeouts| {
        let asset = asset.clone();
        async move { fetch_download_via(candidate, timeouts, asset, count).await }
    })
    .await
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
    if received != staged.asset.size || super::hex(&hasher.finalize()) != staged.asset.digest {
        return Err(Fault::InvalidAsset);
    }
    file.flush().await.map_err(|_| Fault::Storage)?;
    file.sync_all().await.map_err(|_| Fault::Storage)?;
    Ok(staged)
}
