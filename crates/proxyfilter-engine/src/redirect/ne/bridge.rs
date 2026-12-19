//! Our end of the system extension's loopback bridge: authenticate each
//! connection, then relay it through the same rule path as every other
//! redirect engine. Platform-independent, so it is tested on any OS.

use super::wire::{self, Endpoint, Header, KIND_TCP, KIND_UDP, TOKEN_LEN};
use crate::transparent::runner;
use crate::transparent::udp::{ReturnPath, ReturnSink, UdpHub};
use crate::transparent::{reset, Intercepted, Relay, Slots};
use crate::tun::stack::{preview_flow_target, udp_policy_rejects};
use crate::EngineContext;
use arc_swap::ArcSwap;
use proxyfilter_core::{ProxyProtocol, RuleAction, RuleSource, TransportProtocol};
use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};

/// How long the extension may take to send a header.
const HEADER_TIMEOUT: Duration = Duration::from_secs(5);

/// Accept bridge connections until shutdown.
pub(crate) async fn serve(
    listener: TcpListener,
    token: [u8; TOKEN_LEN],
    ctx: Arc<ArcSwap<EngineContext>>,
    relay: Relay,
    mut stop: watch::Receiver<bool>,
) {
    let slots = Slots::new();
    loop {
        let accepted = tokio::select! {
            _ = runner::stopped(&mut stop) => return,
            accepted = listener.accept() => accepted,
        };
        let Ok((sock, peer)) = accepted else {
            tokio::time::sleep(Duration::from_millis(20)).await;
            continue;
        };
        // Only this host may talk to the bridge; the token proves it is ours.
        if !peer.ip().to_canonical().is_loopback() {
            continue;
        }
        let limit = crate::limits::flow_limit(&ctx.load());
        let Some(slot) = slots.try_take(limit) else {
            crate::limits::note_limit_reached(&ctx.load(), relay.mode.short_name(), limit);
            reset(&sock);
            continue;
        };
        let ctx = ctx.clone();
        tokio::spawn(async move {
            let _slot = slot;
            handle(sock, token, ctx, relay).await;
        });
    }
}

async fn handle(
    mut sock: TcpStream,
    token: [u8; TOKEN_LEN],
    ctx: Arc<ArcSwap<EngineContext>>,
    relay: Relay,
) {
    let header = match tokio::time::timeout(HEADER_TIMEOUT, Header::read(&mut sock)).await {
        Ok(Ok(h)) if wire::token_matches(&h.token, &token) => h,
        _ => {
            reset(&sock);
            return;
        }
    };
    let owner = (header.pid != 0)
        .then(|| crate::process::process_by_pid(header.pid, &header.path))
        .flatten();
    let src = match header.src {
        Endpoint::Addr(a) => a,
        _ => SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)),
    };
    match header.kind {
        KIND_TCP => {
            let Some((dst, domain)) = parse_destination(&header.dst) else {
                reset(&sock);
                return;
            };
            let flow = Intercepted {
                src,
                dst,
                domain,
                owner,
                local: None,
            };
            relay.tcp(ctx.load_full(), sock, flow).await;
        }
        KIND_UDP => udp(sock, ctx, relay, src, owner).await,
        _ => reset(&sock),
    }
}

/// Separate IP literals from genuine domain names without performing any DNS query,
/// so blocked and proxy-routed domains never leak through the local system resolver.
fn parse_destination(ep: &Endpoint) -> Option<(SocketAddr, Option<String>)> {
    match ep {
        Endpoint::Addr(a) => Some((*a, None)),
        Endpoint::Host(host, port) => {
            let bare = host
                .strip_prefix('[')
                .and_then(|h| h.strip_suffix(']'))
                .unwrap_or(host);
            if let Ok(ip) = bare.parse::<IpAddr>() {
                let addr = SocketAddr::new(ip, *port);
                wire::valid_address(&addr).then_some((addr, None))
            } else {
                Some((
                    SocketAddr::from((Ipv4Addr::UNSPECIFIED, *port)),
                    Some(host.clone()),
                ))
            }
        }
        Endpoint::None => None,
    }
}

async fn resolve_host(host: &str, port: u16) -> Option<SocketAddr> {
    let bare = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    tokio::time::timeout(HEADER_TIMEOUT, tokio::net::lookup_host((bare, port)))
        .await
        .ok()?
        .ok()?
        .find(wire::valid_address)
}

enum UdpDomainKind {
    Block,
    Proxy,
    Direct,
}

fn classify_udp_domain(
    ctx: &EngineContext,
    owner: Option<&crate::process::RunningProcessInfo>,
    host: &str,
    placeholder: SocketAddr,
) -> UdpDomainKind {
    let (pid, name, path) = owner
        .map(|p| (p.pid, p.name.as_str(), p.path.as_str()))
        .unwrap_or((0, "", ""));
    let dns = ctx.dns_cfg.load_full();
    let snapshot = ctx.rules.snapshot();
    // Use non-counting preview so per-datagram classification neither inflates
    // hit counts nor advances round-robin load-balance state.
    let outcome = preview_flow_target(
        &dns,
        &snapshot,
        &ctx.loop_guard,
        (pid, name, path),
        Some(host),
        placeholder,
        TransportProtocol::Udp,
    );
    let proxied = match &outcome.action {
        RuleAction::Block | RuleAction::AdaptiveGroup { .. } => return UdpDomainKind::Block,
        RuleAction::Proxy(id) => {
            let Some(route) = snapshot.lookup_route(id) else {
                return UdpDomainKind::Block;
            };
            let n = &route.exit;
            if route.is_chain()
                || n.protocol != ProxyProtocol::Socks5
                || !n.supports_udp
                || n.username.is_some()
                || n.password.is_some()
            {
                return UdpDomainKind::Block;
            }
            true
        }
        RuleAction::Direct | RuleAction::DirectNic(_) => false,
    };
    let protection = ctx.protection.load_full();
    if outcome.rule_source != RuleSource::LoopGuard
        && udp_policy_rejects(&protection, &dns, placeholder.port(), proxied)
    {
        UdpDomainKind::Block
    } else if proxied {
        UdpDomainKind::Proxy
    } else {
        UdpDomainKind::Direct
    }
}

/// One app UDP flow: datagrams in frames, each with its own destination.
async fn udp(
    sock: TcpStream,
    ctx: Arc<ArcSwap<EngineContext>>,
    relay: Relay,
    src: SocketAddr,
    owner: Option<crate::process::RunningProcessInfo>,
) {
    const DNS_CACHE_TTL: Duration = Duration::from_secs(30);
    const DNS_CACHE_MAX: usize = 64;
    let (mut rd, mut wr) = sock.into_split();
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(256);
    let writer = tokio::spawn(async move {
        while let Some(frame) = rx.recv().await {
            if wr.write_all(&frame).await.is_err() {
                return;
            }
        }
    });
    let mut hub = UdpHub::new(relay, Arc::new(Framed(tx)));
    let mut dns_cache: HashMap<(String, u16), (SocketAddr, Instant)> = HashMap::new();
    let rt = tokio::runtime::Handle::current();
    while let Ok((ep, payload)) = wire::read_frame(&mut rd).await {
        let Some((mut dst, domain)) = parse_destination(&ep) else {
            continue;
        };
        let cur_ctx = ctx.load_full();
        if let Some(host) = domain.as_deref() {
            // Only resolve locally for direct rules; proxied UDP sends ATYP=3
            // straight to the SOCKS5 upstream so hostnames never leak locally.
            if matches!(
                classify_udp_domain(&cur_ctx, owner.as_ref(), host, dst),
                UdpDomainKind::Direct
            ) {
                let key = (host.to_ascii_lowercase(), dst.port());
                let now = Instant::now();
                let cached = dns_cache
                    .get(&key)
                    .and_then(|(addr, exp)| (*exp > now).then_some(*addr));
                let resolved = match cached {
                    Some(addr) => Some(addr),
                    None => {
                        let got = resolve_host(host, dst.port()).await;
                        if let Some(addr) = got {
                            if dns_cache.len() >= DNS_CACHE_MAX {
                                dns_cache.retain(|_, (_, exp)| *exp > now);
                                if dns_cache.len() >= DNS_CACHE_MAX {
                                    dns_cache.clear();
                                }
                            }
                            dns_cache.insert(key, (addr, now + DNS_CACHE_TTL));
                        }
                        got
                    }
                };
                let Some(addr) = resolved else {
                    continue;
                };
                dst = addr;
            }
        }
        let flow = Intercepted {
            src,
            dst,
            domain,
            owner: owner.clone(),
            local: None,
        };
        hub.dispatch(&cur_ctx, flow, payload, &rt);
    }
    // The extension closed the flow: end every session and the writer.
    drop(hub);
    writer.abort();
}

/// Replies go back over the bridge, stamped with the address they came from.
struct Framed(mpsc::Sender<Vec<u8>>);

struct FramedSink {
    tx: mpsc::Sender<Vec<u8>>,
    from: Endpoint,
}

impl ReturnPath for Framed {
    fn open(&self, flow: &Intercepted) -> io::Result<Box<dyn ReturnSink>> {
        let from = if !flow.dst.ip().is_unspecified() {
            Endpoint::Addr(flow.dst)
        } else if let Some(host) = &flow.domain {
            Endpoint::Host(host.clone(), flow.dst.port())
        } else {
            Endpoint::Addr(flow.dst)
        };
        Ok(Box::new(FramedSink {
            tx: self.0.clone(),
            from,
        }))
    }
}

impl ReturnSink for FramedSink {
    fn send(&mut self, payload: &[u8]) -> io::Result<()> {
        match self.tx.try_send(wire::frame(&self.from, payload)?) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(_)) => Err(io::ErrorKind::WouldBlock.into()),
            Err(mpsc::error::TrySendError::Closed(_)) => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }
}
