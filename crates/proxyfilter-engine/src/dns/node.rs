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
        let mut map = self.0.lock();
        if map.len() >= Self::ENTRIES {
            map.retain(|_, (at, _)| at.elapsed() < Self::TTL);
            if map.len() >= Self::ENTRIES {
                map.clear();
            }
        }
        let key = (scope.to_owned(), name.to_ascii_lowercase());
        map.insert(key, (Instant::now(), ips.to_vec()));
    }
}

static CACHE: LazyLock<Cache> = LazyLock::new(Cache::default);

fn servers(node: &ProxyNode) -> Vec<DnsUpstream> {
    node.dns
        .iter()
        .filter_map(|text| parse_dns_upstream(text))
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
    let host = host.trim_end_matches('.');
    // Drop any node resolver whose literal IP points into the active FakeIP pool.
    let servers: Vec<DnsUpstream> = servers(node)
        .into_iter()
        .filter(|s| s.ip().is_none_or(|ip| !super::in_fake_pool(ip)))
        .collect();
    if servers.is_empty() || host.parse::<IpAddr>().is_ok() || !super::service::public_name(host) {
        return super::resolve_direct(host, port).await;
    }
    // Bound to one node: a result never answers for another node's resolvers.
    let scope = format!("server\n{}\n{}", node.id, node.dns.join("\n"));
    let cached = CACHE
        .get(&scope, host)
        .map(|ips| ips.into_iter().filter(usable_for_node).collect::<Vec<_>>());
    let ips = match cached {
        Some(ips) if !ips.is_empty() => ips,
        _ => {
            let own = lookup_with(
                &servers,
                host,
                usable_for_node,
                |server, query| async move {
                    let guard = super::outbound_guard();
                    // A DoH server written as a name follows the global DNS.
                    if let DnsUpstream::Https(url) = &server {
                        if url.ip().is_none() {
                            let ip = super::resolve_direct(&url.host, url.port)
                                .await?
                                .into_iter()
                                .map(|a| a.ip())
                                .find(usable_for_node)
                                .context("无法解析 DoH 服务器地址")?;
                            // The certificate is still checked against the name.
                            return transport::direct_at(url, ip, &query, guard).await;
                        }
                    }
                    transport::direct(&server, &query, guard, &[], None).await
                },
            )
            .await;
            let ips: Vec<IpAddr> = match own {
                Ok(ips) => ips,
                Err(_) => super::resolve_direct(host, port)
                    .await?
                    .into_iter()
                    .map(|a| a.ip())
                    .filter(usable_for_node)
                    .collect(),
            };
            if ips.is_empty() {
                return Err(std::io::Error::other("无法解析代理节点地址"));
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

fn usable(ip: &IpAddr) -> bool {
    let ip = ip.to_canonical();
    !ip.is_unspecified() && !ip.is_multicast() && !matches!(ip, IpAddr::V4(v4) if v4.is_broadcast())
}

/// Usable address for dialing a proxy node from this host: rejects FakeIP pool
/// answers so a poisoned or looped `node.dns` cannot steer proxy hops back into
/// our TUN/FakeIP trap.
fn usable_for_node(ip: &IpAddr) -> bool {
    usable_for_node_with(ip, super::in_fake_pool)
}

fn usable_for_node_with(ip: &IpAddr, is_fake: impl Fn(IpAddr) -> bool) -> bool {
    let ip = ip.to_canonical();
    usable(&ip) && !is_fake(ip)
}

fn query(name: &str, qtype: u16) -> Result<Vec<u8>> {
    wire::build_query(super::service::next_id(), name, qtype).context("域名无法编码")
}

/// A and AAAA from the first server that returns at least one allowed IP.
async fn lookup_with<A, F, Fut>(
    servers: &[DnsUpstream],
    name: &str,
    allow: A,
    ask: F,
) -> Result<Vec<IpAddr>>
where
    A: Fn(&IpAddr) -> bool,
    F: Fn(DnsUpstream, Vec<u8>) -> Fut,
    Fut: Future<Output = Result<Vec<u8>>>,
{
    let family = |qtype| {
        let ask = &ask;
        let allow = &allow;
        async move {
            for server in servers {
                let query = query(name, qtype).ok()?;
                let Ok(Ok(response)) =
                    tokio::time::timeout(TIMEOUT, ask(server.clone(), query)).await
                else {
                    continue;
                };
                match wire::parse_response_addrs(&response) {
                    Ok(parsed) if parsed.rcode == wire::RCODE_OK => {
                        let addrs: Vec<IpAddr> = parsed
                            .addrs
                            .into_iter()
                            .map(|ip| ip.to_canonical())
                            .filter(allow)
                            .collect();
                        if !addrs.is_empty() {
                            return Some(addrs);
                        }
                    }
                    _ => continue,
                }
            }
            None
        }
    };
    let (a, aaaa) = tokio::join!(family(wire::TYPE_A), family(wire::TYPE_AAAA));
    let mut ips: Vec<IpAddr> = Vec::new();
    for ip in a.into_iter().chain(aaaa).flatten() {
        if !ips.contains(&ip) {
            ips.push(ip);
        }
    }
    anyhow::ensure!(!ips.is_empty(), "无法解析代理节点地址");
    Ok(ips)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxyfilter_core::ProxyProtocol;
    use tokio::net::UdpSocket;

    fn test_node(id: &str, dns: Vec<String>) -> ProxyNode {
        ProxyNode {
            id: id.into(),
            name: id.into(),
            protocol: ProxyProtocol::Socks5,
            host: "proxy.example".into(),
            port: 1080,
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            supports_udp: true,
            bind_nic_id: None,
            dns,
            tags: vec![],
            latency_ms: None,
            healthy: true,
        }
    }

    #[test]
    fn usable_for_node_rejects_fake_ip_and_custom_pool() {
        let custom_pool = super::super::pool::FakePool::new(
            "10.200.0.0/16".parse().unwrap(),
            Some("fdfe:dcba:9876::/64".parse().unwrap()),
            128,
            Duration::from_secs(60),
        )
        .unwrap();
        let is_fake = |ip: IpAddr| proxyfilter_core::is_fake_ip(ip) || custom_pool.contains(ip);

        for bad in [
            "198.18.0.5",
            "::ffff:198.18.0.5",
            "10.200.1.9",
            "fdfe:dcba:9876::5",
            "0.0.0.0",
            "::",
            "224.0.0.1",
            "255.255.255.255",
        ] {
            let ip: IpAddr = bad.parse().unwrap();
            assert!(!usable_for_node_with(&ip, is_fake), "{bad}");
        }
        for good in ["192.0.2.7", "127.0.0.1", "2001:db8::1"] {
            let ip: IpAddr = good.parse().unwrap();
            assert!(usable_for_node_with(&ip, is_fake), "{good}");
        }
    }

    #[tokio::test]
    async fn resolve_node_rejects_fake_ip_answers_and_handles_trailing_dot_fqdn() {
        let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = udp.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let mut buf = [0u8; 512];
            for _ in 0..2 {
                let (n, peer) = udp.recv_from(&mut buf).await.unwrap();
                let q = wire::parse_query(&buf[..n]).unwrap();
                let ips: Vec<IpAddr> = if q.qtype == wire::TYPE_A {
                    vec!["198.18.0.5".parse().unwrap(), "192.0.2.44".parse().unwrap()]
                } else {
                    vec![]
                };
                let reply = wire::build_response(&q, wire::RCODE_OK, &ips, 60);
                udp.send_to(&reply, peer).await.unwrap();
            }
        });

        let node = test_node("fake-filter-node", vec![addr.to_string()]);
        let addrs = resolve_node(&node, "node-fqdn.example.", 443)
            .await
            .unwrap();
        task.await.unwrap();
        assert_eq!(addrs, vec!["192.0.2.44:443".parse::<SocketAddr>().unwrap()]);
    }

    #[tokio::test]
    async fn lookup_skips_resolver_returning_only_fake_ips() {
        let bad = DnsUpstream::Plain("192.0.2.1:53".parse().unwrap());
        let good = DnsUpstream::Plain("192.0.2.2:53".parse().unwrap());
        let ips = lookup_with(
            &[bad.clone(), good.clone()],
            "node.example",
            usable_for_node,
            move |server, query| async move {
                let q = wire::parse_query(&query).unwrap();
                let addrs: Vec<IpAddr> = match (server, q.qtype) {
                    (DnsUpstream::Plain(a), wire::TYPE_A)
                        if a.ip() == "192.0.2.1".parse::<IpAddr>().unwrap() =>
                    {
                        vec!["198.18.0.9".parse().unwrap()]
                    }
                    (DnsUpstream::Plain(a), wire::TYPE_A)
                        if a.ip() == "192.0.2.2".parse::<IpAddr>().unwrap() =>
                    {
                        vec!["192.0.2.77".parse().unwrap()]
                    }
                    _ => vec![],
                };
                Ok(wire::build_response(&q, wire::RCODE_OK, &addrs, 60))
            },
        )
        .await
        .unwrap();
        assert_eq!(ips, vec!["192.0.2.77".parse::<IpAddr>().unwrap()]);

        // When every resolver returns only FakeIPs, lookup fails closed.
        let err = lookup_with(
            &[bad],
            "node.example",
            usable_for_node,
            |_server, query| async move {
                let q = wire::parse_query(&query).unwrap();
                let addrs: Vec<IpAddr> = if q.qtype == wire::TYPE_A {
                    vec!["198.18.0.9".parse().unwrap()]
                } else {
                    vec![]
                };
                Ok(wire::build_response(&q, wire::RCODE_OK, &addrs, 60))
            },
        )
        .await;
        assert!(err.is_err());
    }
}
