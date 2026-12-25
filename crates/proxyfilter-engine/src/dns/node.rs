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
    let servers = servers(node);
    if servers.is_empty() || host.parse::<IpAddr>().is_ok() || !super::service::public_name(host) {
        return super::resolve_direct(host, port).await;
    }
    // Bound to one node: a result never answers for another node's resolvers.
    let scope = format!("server\n{}\n{}", node.id, node.dns.join("\n"));
    let ips = match CACHE.get(&scope, host) {
        Some(ips) => ips,
        None => {
            let own = lookup(&servers, host, |server, query| async move {
                let guard = super::outbound_guard();
                // A DoH server written as a name follows the global DNS.
                if let DnsUpstream::Https(url) = &server {
                    if url.ip().is_none() {
                        let ip = super::resolve_direct(&url.host, url.port)
                            .await?
                            .first()
                            .map(|a| a.ip())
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
                    .collect(),
            };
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
