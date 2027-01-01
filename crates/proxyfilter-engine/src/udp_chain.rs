//! UDP through a proxy chain. Every hop opens a relay of its own: a SOCKS5 hop
//! over a control connection tunneled through the hops in front of it, a
//! Shadowsocks server on its own port. A datagram is framed once per hop, the
//! exit's framing innermost, and sent to the entry, so each relay only learns
//! the next one and nothing goes around a hop. See `docs/PROXY_CHAIN.md` §4.3.

use crate::chain::{bare_host, tunnel, HOP_TIMEOUT};
use crate::mixed::udp::wire::{self, Datagram, Target};
use crate::udp_socket::resolve_socks5_relay_host;
use crate::upstream::{shadowsocks, socks5, Credentials, Io, UpstreamStream};
use anyhow::{ensure, Context as _, Result};
use parking_lot::Mutex;
use proxyfilter_core::{ProxyNode, ProxyProtocol, UpstreamRoute};
use std::future::{poll_fn, Future};
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, ReadBuf};
use tokio::net::TcpStream;

pub(crate) struct UdpChain {
    /// Entry first, exit last.
    hops: Vec<Hop>,
    /// A SOCKS5 relay lives only as long as the connection that opened it.
    controls: Mutex<Vec<Box<dyn Io>>>,
}

struct Hop {
    /// `None` frames with a SOCKS5 UDP header.
    shadowsocks: Option<shadowsocks::UdpSession>,
    /// This hop's relay as the hop in front is told to reach it.
    relay: Target,
}

impl UdpChain {
    /// Open a relay on every hop of `route`. `entry` is the entry node's
    /// resolved address and `dial` connects to it. Later hops are reached, and
    /// their names resolved, by the hop in front. Returns the chain and the
    /// address its datagrams are sent to.
    pub async fn connect<F, Fut>(
        route: &UpstreamRoute,
        entry: SocketAddr,
        dial: F,
    ) -> Result<(Self, SocketAddr)>
    where
        F: Fn() -> Fut,
        Fut: Future<Output = Result<TcpStream>>,
    {
        ensure!(route.carries_udp(), "代理链有跳点不支持 UDP");
        crate::chain::check_route(route)?;
        let nodes: Vec<&ProxyNode> = route
            .via
            .iter()
            .chain(std::iter::once(&route.exit))
            .collect();
        let mut hops = Vec::with_capacity(nodes.len());
        let mut controls = Vec::new();
        let mut first = entry;
        for (i, node) in nodes.iter().enumerate() {
            let host = bare_host(&node.host);
            let (framing, port) = if node.protocol == ProxyProtocol::Shadowsocks {
                (Some(shadowsocks::UdpSession::from_node(node)?), node.port)
            } else {
                let mut stream = UpstreamStream::new(dial().await?)?;
                for pair in nodes[..=i].windows(2) {
                    stream =
                        tunnel(stream, pair[0], bare_host(&pair[1].host), pair[1].port).await?;
                }
                let (mut control, _, _) = stream.into_parts();
                // The relay learns the sender from the first datagram.
                let associate = socks5::request(
                    &mut control,
                    Credentials::of(node),
                    socks5::UDP_ASSOCIATE,
                    // The address family of the control connection does not
                    // matter to a wildcard.
                    "0.0.0.0",
                    0,
                );
                let (bound, port) = tokio::time::timeout(HOP_TIMEOUT, associate)
                    .await
                    .context("SOCKS5 UDP ASSOCIATE timed out")??;
                ensure!(port != 0, "SOCKS5 UDP 中继端口无效");
                check_relay_host(&bound, host, (i == 0).then(|| entry.ip()))?;
                controls.push(control);
                (None, port)
            };
            if i == 0 {
                first = SocketAddr::new(entry.ip(), port);
            }
            let host = match host.parse::<IpAddr>() {
                Ok(ip) => ip.to_canonical().to_string(),
                Err(_) => host.to_owned(),
            };
            hops.push(Hop {
                shadowsocks: framing,
                relay: Target { host, port },
            });
        }
        let controls = Mutex::new(controls);
        Ok((Self { hops, controls }, first))
    }

    /// The datagram to send to the entry for `payload` to reach `host:port`.
    pub fn seal(&self, host: &str, port: u16, payload: &[u8]) -> Result<Vec<u8>> {
        let mut target = Target {
            host: host.to_owned(),
            port,
        };
        let mut data = payload.to_vec();
        for hop in self.hops.iter().rev() {
            data = match &hop.shadowsocks {
                Some(ss) => ss.seal(&target.host, target.port, &data)?,
                None => {
                    let mut framed =
                        wire::target_header(&target).context("invalid SOCKS5 UDP target")?;
                    framed.extend_from_slice(&data);
                    framed
                }
            };
            target = hop.relay.clone();
        }
        Ok(data)
    }

    /// Unwrap a datagram from the entry: the source the exit saw and its
    /// payload. `None` for anything that did not come back along the chain.
    pub fn open(&self, packet: &[u8]) -> Option<((String, u16), Vec<u8>)> {
        let mut data = packet.to_vec();
        let mut source = None;
        for (i, hop) in self.hops.iter().enumerate() {
            let (from, inner) = match &hop.shadowsocks {
                Some(ss) => {
                    let ((host, port), inner) = ss.open(&data)?;
                    (Target { host, port }, inner)
                }
                None => {
                    let frame = Datagram::parse_raw(&data)?;
                    (frame.target, frame.payload.to_vec())
                }
            };
            if let Some(next) = self.hops.get(i + 1) {
                if !next.relay.accepts_reply(&from) {
                    return None;
                }
            }
            source = Some(from);
            data = inner;
        }
        source.map(|from| ((from.host, from.port), data))
    }

    /// Ready once any hop's control connection ends, which ends its relay.
    pub fn poll_closed(&self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        for control in self.controls.lock().iter_mut() {
            let mut byte = [0];
            let mut probe = ReadBuf::new(&mut byte);
            if let Poll::Ready(read) = Pin::new(control).poll_read(cx, &mut probe) {
                return Poll::Ready(match read {
                    Ok(()) if !probe.filled().is_empty() => Err(io::ErrorKind::InvalidData.into()),
                    other => other,
                });
            }
        }
        Poll::Pending
    }

    pub async fn closed(&self) -> io::Result<()> {
        poll_fn(|cx| self.poll_closed(cx)).await
    }
}

/// A SOCKS5 server names its relay. Datagrams only ever go to the configured
/// hop: a wildcard, the hop itself, or the private address a server behind a
/// 1:1 NAT reports is accepted as the hop; another public address is not. For
/// a later hop configured by name, the address it gives is not used.
fn check_relay_host(bound: &str, node: &str, entry: Option<IpAddr>) -> Result<()> {
    if let Some(hop) = entry.or_else(|| node.parse().ok()) {
        resolve_socks5_relay_host(bound, node, hop)?;
    } else if !bound.eq_ignore_ascii_case(node) {
        bound.parse::<IpAddr>().context("SOCKS5 UDP 中继主机无效")?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "udp_chain_tests.rs"]
pub(crate) mod tests;
