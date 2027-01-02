//! A node's own resolvers: for its server address, asked from here, and for
//! the names it is sent to, asked through the node itself.

use super::{transport, wire};
use crate::upstream::UpstreamStream;
use anyhow::{Context, Result};
use parking_lot::Mutex;
use proxyfilter_core::{parse_dns_upstream, DnsUpstream, ProxyNode};
use std::collections::HashMap;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(3);

/// Recent answers, so a busy page does not open a tunnel per connection.
#[derive(Default)]
pub(super) struct Cache(Mutex<Answers>);

/// Addresses and when they were looked up, by who asked and for which name.
type Answers = HashMap<(String, String), (Instant, Vec<IpAddr>)>;

impl Cache {
    const TTL: Duration = Duration::from_secs(60);
    const ENTRIES: usize = 2048;

    pub(super) fn get(&self, scope: &str, name: &str) -> Option<Vec<IpAddr>> {
        let key = (scope.to_owned(), name.to_ascii_lowercase());
        let map = self.0.lock();
        let (at, ips) = map.get(&key)?;
        (at.elapsed() < Self::TTL).then(|| ips.clone())
    }

    pub(super) fn put(&self, scope: &str, name: &str, ips: &[IpAddr]) {
        self.put_at(scope, name, ips, Instant::now());
    }

    fn put_at(&self, scope: &str, name: &str, ips: &[IpAddr], now: Instant) {
        let key = (scope.to_owned(), name.to_ascii_lowercase());
        let mut map = self.0.lock();
        if !map.contains_key(&key) && map.len() >= Self::ENTRIES {
            map.retain(|_, (at, _)| now.saturating_duration_since(*at) < Self::TTL);
            if map.len() >= Self::ENTRIES {
                evict_oldest_batch(&mut map, Self::ENTRIES);
            }
        }
        map.insert(key, (now, ips.to_vec()));
    }
}

/// Evict the oldest 25% batch when all cached entries are still fresh so a full
/// cache never triggers a thundering herd with a total clear.
fn evict_oldest_batch(map: &mut Answers, limit: usize) {
    let drop_count = (limit / 4).max(1).min(map.len());
    let mut entries: Vec<((String, String), Instant)> =
        map.iter().map(|(k, (at, _))| (k.clone(), *at)).collect();
    if drop_count < entries.len() {
        entries.select_nth_unstable_by_key(drop_count, |(_, at)| *at);
    }
    for (key, _) in entries.into_iter().take(drop_count) {
        map.remove(&key);
    }
}

static CACHE: LazyLock<Cache> = LazyLock::new(Cache::default);

fn servers(node: &ProxyNode) -> Vec<DnsUpstream> {
    node.dns
        .iter()
        .filter_map(|text| parse_dns_upstream(text))
        .filter(|u| u.ip().is_none_or(|ip| usable(&ip)))
        .collect()
}

/// The address of `node`'s own server (`host` without brackets). Its own
/// resolvers are asked first, from here; one that only the node can reach
/// (an intranet DNS) cannot name the node itself, so the global DNS answers
/// when they give nothing.
pub async fn resolve_node(
    node: &ProxyNode,
    host: &str,
    port: u16,
) -> std::io::Result<Vec<SocketAddr>> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        if !usable(&ip) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "invalid proxy server address",
            ));
        }
        return Ok(vec![SocketAddr::new(ip, port)]);
    }
    let host = host.trim_end_matches('.');
    let servers = servers(node);
    if servers.is_empty() || !super::service::public_name(host) {
        let addrs: Vec<SocketAddr> = super::resolve_direct(host, port)
            .await?
            .into_iter()
            .filter(|a| usable(&a.ip()))
            .collect();
        if addrs.is_empty() {
            return Err(std::io::Error::other("no usable proxy server address"));
        }
        return Ok(addrs);
    }
    // Bound to one node: a result never answers for another node's resolvers.
    let scope = format!("server\n{}\n{}", node.id, node.dns.join("\n"));
    let cached = CACHE.get(&scope, host).and_then(|ips| {
        let valid: Vec<IpAddr> = ips.into_iter().filter(usable).collect();
        (!valid.is_empty()).then_some(valid)
    });
    let ips = match cached {
        Some(ips) => ips,
        None => {
            let own = lookup(&servers, host, |server, query| async move {
                let guard = super::outbound_guard();
                // A DoH server written as a name follows the global DNS.
                if let DnsUpstream::Https(url) = &server {
                    if url.ip().is_none() {
                        let ip = super::resolve_direct(&url.host, url.port)
                            .await?
                            .into_iter()
                            .map(|a| a.ip())
                            .find(usable)
                            .context("无法解析 DoH 服务器地址")?;
                        // The certificate is still checked against the name.
                        return transport::direct_at(url, ip, &query, guard).await;
                    }
                }
                transport::direct(&server, &query, guard, &[]).await
            })
            .await;
            let ips = match own {
                Ok(ips) => ips,
                Err(_) => super::resolve_direct(host, port)
                    .await?
                    .into_iter()
                    .map(|a| a.ip())
                    .filter(usable)
                    .collect(),
            };
            if ips.is_empty() {
                return Err(std::io::Error::other("no usable proxy server address"));
            }
            CACHE.put(&scope, host, &ips);
            ips
        }
    };
    Ok(ips
        .into_iter()
        .map(|ip| SocketAddr::new(ip, port))
        .collect())
}

/// The address to ask `node` to connect to instead of the name `host`, looked
/// up with the node's own resolvers through the node. `open` tunnels to a
/// resolver by way of the node. `None` leaves the name to the proxy (no
/// resolvers of its own, an address already, or a local name).
pub async fn resolve_through<F, Fut>(
    node: &ProxyNode,
    host: &str,
    open: F,
) -> Result<Option<IpAddr>>
where
    F: Fn(String, u16) -> Fut,
    Fut: Future<Output = Result<UpstreamStream>>,
{
    let host = host.trim_end_matches('.');
    let servers = servers(node);
    if servers.is_empty() || host.parse::<IpAddr>().is_ok() || !super::service::public_name(host) {
        return Ok(None);
    }
    let scope = format!("through\n{}\n{}", node.id, node.dns.join("\n"));
    if let Some(ips) = CACHE.get(&scope, host) {
        return Ok(ips.first().copied());
    }
    // IPv4 first: more proxy exits reach it, and it keeps one address family.
    let mut last = None;
    for qtype in [wire::TYPE_A, wire::TYPE_AAAA] {
        for server in &servers {
            let query = query(host, qtype)?;
            let ask = async {
                let (target, port) = match server {
                    DnsUpstream::Plain(addr) => (addr.ip().to_string(), addr.port()),
                    DnsUpstream::Https(url) => (url.host.clone(), url.port),
                };
                let (io, _, _) = open(target, port).await?.into_parts();
                transport::over_stream(io, server, &query).await
            };
            match tokio::time::timeout(TIMEOUT, ask).await {
                Ok(Ok(response)) => match wire::parse_response_addrs(&response) {
                    Ok(parsed) if parsed.rcode == wire::RCODE_OK => {
                        let ips: Vec<IpAddr> = parsed.addrs.into_iter().filter(usable).collect();
                        if !ips.is_empty() {
                            CACHE.put(&scope, host, &ips);
                            return Ok(ips.first().copied());
                        }
                        // No record of this family; the next one may have it.
                        break;
                    }
                    _ => last = Some(anyhow::anyhow!("节点 DNS 返回错误")),
                },
                Ok(Err(err)) => last = Some(err),
                Err(_) => last = Some(anyhow::anyhow!("节点 DNS 超时")),
            }
        }
    }
    Err(last.unwrap_or_else(|| anyhow::anyhow!("节点 DNS 无法解析目标域名")))
}

pub(super) fn usable(ip: &IpAddr) -> bool {
    let ip = ip.to_canonical();
    !ip.is_unspecified()
        && !ip.is_multicast()
        && !matches!(ip, IpAddr::V4(v4) if v4.is_broadcast())
        && !super::current().is_some_and(|s| s.owns(ip))
}

fn query(name: &str, qtype: u16) -> Result<Vec<u8>> {
    wire::build_query(super::service::next_id(), name, qtype).context("域名无法编码")
}

/// A and AAAA from the first server that answers each.
async fn lookup<F, Fut>(servers: &[DnsUpstream], name: &str, ask: F) -> Result<Vec<IpAddr>>
where
    F: Fn(DnsUpstream, Vec<u8>) -> Fut,
    Fut: Future<Output = Result<Vec<u8>>>,
{
    let family = |qtype| {
        let ask = &ask;
        async move {
            for server in servers {
                let query = query(name, qtype).ok()?;
                let Ok(Ok(response)) =
                    tokio::time::timeout(TIMEOUT, ask(server.clone(), query)).await
                else {
                    continue;
                };
                match wire::parse_response_addrs(&response) {
                    Ok(parsed) if parsed.rcode == wire::RCODE_OK => return Some(parsed.addrs),
                    _ => continue,
                }
            }
            None
        }
    };
    let (a, aaaa) = tokio::join!(family(wire::TYPE_A), family(wire::TYPE_AAAA));
    let ips: Vec<IpAddr> = a.into_iter().chain(aaaa).flatten().filter(usable).collect();
    anyhow::ensure!(!ips.is_empty(), "无法解析代理节点地址");
    Ok(ips)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxyfilter_core::ProxyProtocol;
    use tokio::net::UdpSocket;

    #[tokio::test]
    async fn resolve_node_handles_trailing_dot_fqdn_and_rejects_fakeip_pool_answers() {
        let resolver = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let resolver_addr = resolver.local_addr().unwrap();
        tokio::spawn(async move {
            let mut buf = [0u8; 512];
            while let Ok((n, peer)) = resolver.recv_from(&mut buf).await {
                let Ok(q) = wire::parse_query(&buf[..n]) else {
                    continue;
                };
                let ips: &[IpAddr] = if q.name == "proxy-fqdn.example" && q.qtype == wire::TYPE_A {
                    &[IpAddr::V4(std::net::Ipv4Addr::new(198, 51, 100, 42))]
                } else {
                    &[]
                };
                let resp = wire::build_response(&q, wire::RCODE_OK, ips, 60);
                let _ = resolver.send_to(&resp, peer).await;
            }
        });

        let node = ProxyNode {
            ipsec_psk: None,
            id: "fqdn-node".into(),
            name: "fqdn-node".into(),
            protocol: ProxyProtocol::Socks5,
            host: "proxy-fqdn.example.".into(),
            port: 1080,
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            tls_fragment: false,
            supports_udp: false,
            bind_nic_id: None,
            dns: vec![resolver_addr.to_string()],
            tags: vec![],
            latency_ms: None,
            healthy: false,
        };

        let resolved = resolve_node(&node, "proxy-fqdn.example.", 1080)
            .await
            .expect("trailing-dot FQDN must query node.dns instead of falling through to OS DNS");
        assert_eq!(resolved, vec!["198.51.100.42:1080".parse().unwrap()]);
    }

    #[test]
    fn cache_evicts_expired_first_then_oldest_quarter_without_clearing_newest() {
        let cache = Cache::default();
        let base = Instant::now();
        let ip = [IpAddr::V4(std::net::Ipv4Addr::new(198, 51, 100, 1))];
        for i in 0..Cache::ENTRIES {
            let at = base + Duration::from_millis(i as u64);
            cache.put_at("s", &format!("h{i}.example"), &ip, at);
        }
        assert_eq!(cache.0.lock().len(), Cache::ENTRIES);

        // Updating an existing entry when full must not evict anything.
        let refresh_at = base + Duration::from_millis(Cache::ENTRIES as u64);
        cache.put_at("s", "h2047.example", &ip, refresh_at);
        assert_eq!(cache.0.lock().len(), Cache::ENTRIES);

        // All entries are still within the 60s TTL; inserting a new key must evict
        // the oldest 25% (512 entries) and keep the newest 75%.
        let next_at = base + Duration::from_millis(Cache::ENTRIES as u64 + 1);
        cache.put_at("s", "fresh.example", &ip, next_at);
        {
            let map = cache.0.lock();
            assert_eq!(map.len(), Cache::ENTRIES - Cache::ENTRIES / 4 + 1);
            assert!(map.contains_key(&("s".into(), "fresh.example".into())));
            for i in 0..(Cache::ENTRIES / 4) {
                assert!(
                    !map.contains_key(&("s".into(), format!("h{i}.example"))),
                    "oldest entry h{i}.example should be evicted"
                );
            }
            for i in (Cache::ENTRIES / 4)..Cache::ENTRIES {
                assert!(
                    map.contains_key(&("s".into(), format!("h{i}.example"))),
                    "newer entry h{i}.example should be retained"
                );
            }
        }

        // Refill to capacity with entries that will expire before the next insert.
        let cache2 = Cache::default();
        let old = Instant::now() - Cache::TTL - Duration::from_secs(1);
        let fresh = Instant::now();
        for i in 0..10 {
            cache2.put_at("s", &format!("exp{i}.example"), &ip, old);
        }
        for i in 10..Cache::ENTRIES {
            cache2.put_at("s", &format!("live{i}.example"), &ip, fresh);
        }
        cache2.put_at("s", "newest.example", &ip, fresh);
        let map2 = cache2.0.lock();
        assert_eq!(map2.len(), Cache::ENTRIES - 10 + 1);
        assert!(!map2.contains_key(&("s".into(), "exp0.example".into())));
        assert!(map2.contains_key(&("s".into(), "live10.example".into())));
        assert!(map2.contains_key(&("s".into(), "newest.example".into())));
    }
}
