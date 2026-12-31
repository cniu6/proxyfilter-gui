//! UDP sessions for redirect engines: one upstream socket per app endpoint and
//! original destination, with replies sent back through an engine-specific path.

use super::{Intercepted, Relay};
use crate::sniff;
use crate::tun::stack::udp_policy_block_reason;
use crate::tun::upstream::{self, UdpReply};
use crate::EngineContext;
use parking_lot::Mutex;
use proxyfilter_core::{
    MemLogCategory, MemLogLevel, RuleAction, RuleSource, TransportProtocol, UpstreamRoute,
};
use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// Hard ceiling on UDP sessions per redirect engine; the configured flow
/// limit usually applies first.
pub(crate) const MAX_UDP_SESSIONS: usize = 65_536;
/// Datagrams kept while the sending app is being identified.
const PENDING_DATAGRAMS: usize = 8;
/// How long a refused flow stays refused before it is looked at again, so a
/// blocked stream is not re-identified for every datagram.
const REFUSED_FOR: Duration = Duration::from_secs(10);

/// A session being opened off the receive loop.
struct Pending {
    buffered: Vec<Vec<u8>>,
    /// `None` while undecided; `Some(None)` when refused.
    outcome: Option<Option<mpsc::Sender<Vec<u8>>>>,
    since: Instant,
}

enum Slot {
    Open(mpsc::Sender<Vec<u8>>),
    Pending(Arc<Mutex<Pending>>),
}

impl Slot {
    fn alive(&self) -> bool {
        match self {
            Self::Open(tx) => !tx.is_closed(),
            Self::Pending(p) => {
                let p = p.lock();
                match &p.outcome {
                    None => true,
                    Some(Some(tx)) => !tx.is_closed(),
                    Some(None) => p.since.elapsed() < REFUSED_FOR,
                }
            }
        }
    }
}

/// Opens the way back from an original destination to the app.
pub(crate) trait ReturnPath: Send + Sync + 'static {
    /// A sink that delivers datagrams to `flow.src` so the app sees them come
    /// from `flow.dst`.
    fn open(&self, flow: &Intercepted) -> io::Result<Box<dyn ReturnSink>>;
}

/// Sends reply payloads for one session. Must not block; a full buffer drops
/// the datagram, as the network would.
pub(crate) trait ReturnSink: Send + 'static {
    fn send(&mut self, payload: &[u8]) -> io::Result<()>;
}

/// Session table owned by one receive loop.
pub(crate) struct UdpHub {
    relay: Relay,
    path: Arc<dyn ReturnPath>,
    sessions: HashMap<(SocketAddr, SocketAddr, Option<String>), Slot>,
    limit: usize,
    policy: Option<(std::sync::Weak<EngineContext>, u64)>,
}

impl UdpHub {
    pub(crate) fn new(relay: Relay, path: Arc<dyn ReturnPath>) -> Self {
        Self {
            relay,
            path,
            sessions: HashMap::new(),
            limit: MAX_UDP_SESSIONS,
            policy: None,
        }
    }

    /// Live sessions, for tests and diagnostics.
    #[allow(dead_code)]
    pub(crate) fn len(&self) -> usize {
        self.sessions.len()
    }

    /// Forward one datagram from the app, opening a session on first use.
    /// Identifying the app runs on the lookup thread; the receive loop never
    /// waits for it.
    pub(crate) fn dispatch(
        &mut self,
        ctx: &Arc<EngineContext>,
        flow: Intercepted,
        payload: Vec<u8>,
        rt: &tokio::runtime::Handle,
    ) {
        // The same source/destination tuple may outlive a policy publication.
        // Re-evaluate it after a new context or a probe-driven rules revision.
        let version = ctx.rules.version();
        if self.policy.as_ref().is_none_or(|(prior, old)| {
            *old != version || !std::ptr::eq(prior.as_ptr(), Arc::as_ptr(ctx))
        }) {
            self.sessions.clear();
            self.policy = Some((Arc::downgrade(ctx), version));
        }
        let domain_key = flow
            .dst
            .ip()
            .is_unspecified()
            .then(|| flow.domain.as_deref().map(str::to_ascii_lowercase))
            .flatten();
        let key = (flow.src, flow.dst, domain_key);
        let payload = match self.forward(key.clone(), payload) {
            Some(payload) => payload,
            None => return,
        };
        let limit = self.limit.min(crate::limits::flow_limit(ctx));
        if self.sessions.len() >= limit {
            self.sessions.retain(|_, slot| slot.alive());
            if self.sessions.len() >= limit {
                crate::limits::note_limit_reached(ctx, self.relay.mode.short_name(), limit);
                return;
            }
        }
        let (relay, path) = (self.relay, Arc::clone(&self.path));
        // An engine that already knows the app decides at once, unless the
        // rules need a host name that this datagram only begins to spell.
        let incomplete = || {
            relay.wants_host(ctx, &flow, TransportProtocol::Udp)
                && sniff::quic_host(std::slice::from_ref(&payload)) == sniff::Found::More
        };
        if flow.owner.is_some() && !incomplete() {
            let tx = open_session(relay, &path, ctx, flow, vec![payload], rt);
            self.sessions.insert(
                key,
                match tx {
                    Some(tx) => Slot::Open(tx),
                    None => refused(),
                },
            );
            return;
        }
        let pending = Arc::new(Mutex::new(Pending {
            buffered: vec![payload],
            outcome: None,
            since: Instant::now(),
        }));
        self.sessions
            .insert(key, Slot::Pending(Arc::clone(&pending)));
        let (ctx, handle) = (Arc::clone(ctx), rt.clone());
        rt.spawn(async move {
            let mut flow = flow;
            if flow.owner.is_none() {
                flow.owner =
                    crate::process::resolver::resolve((TransportProtocol::Udp, flow.src, flow.dst))
                        .await;
            }
            wait_for_hello(relay, &ctx, &flow, &pending).await;
            let mut guard = pending.lock();
            if Arc::strong_count(&pending) <= 1 {
                // Evicted by a policy reload or cap cleanup while owner lookup ran.
                return;
            }
            let buffered = std::mem::take(&mut guard.buffered);
            guard.outcome = Some(open_session(relay, &path, &ctx, flow, buffered, &handle));
            guard.since = Instant::now();
        });
    }

    /// Deliver to an existing session. Returns the payload when a new session
    /// has to be opened for it.
    fn forward(
        &mut self,
        key: (SocketAddr, SocketAddr, Option<String>),
        payload: Vec<u8>,
    ) -> Option<Vec<u8>> {
        let Some(slot) = self.sessions.get(&key) else {
            return Some(payload);
        };
        let tx = match slot {
            Slot::Open(tx) => tx.clone(),
            Slot::Pending(pending) => {
                let mut p = pending.lock();
                match &p.outcome {
                    None => {
                        if p.buffered.len() < PENDING_DATAGRAMS {
                            p.buffered.push(payload);
                        }
                        return None;
                    }
                    Some(None) if p.since.elapsed() < REFUSED_FOR => return None,
                    Some(None) => {
                        drop(p);
                        self.sessions.remove(&key);
                        return Some(payload);
                    }
                    Some(Some(tx)) => {
                        let tx = tx.clone();
                        drop(p);
                        self.sessions.insert(key.clone(), Slot::Open(tx.clone()));
                        tx
                    }
                }
            }
        };
        match tx.try_send(payload) {
            Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => None,
            Err(mpsc::error::TrySendError::Closed(payload)) => {
                self.sessions.remove(&key);
                Some(payload)
            }
        }
    }
}

/// A QUIC ClientHello may need two datagrams. Give the second one a moment to
/// arrive when a rule may hinge on the host name inside.
async fn wait_for_hello(
    relay: Relay,
    ctx: &EngineContext,
    flow: &Intercepted,
    pending: &Mutex<Pending>,
) {
    if !relay.wants_host(ctx, flow, TransportProtocol::Udp) {
        return;
    }
    let deadline = Instant::now() + sniff::QUIC_WAIT;
    while sniff::quic_host(&pending.lock().buffered) == sniff::Found::More
        && Instant::now() < deadline
    {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Whether an upstream path can relay datagrams.
pub(crate) fn carries_udp(route: &UpstreamRoute) -> bool {
    let node = &route.exit;
    !route.is_chain()
        && node.supports_udp
        && node.protocol.supports_mixed_udp()
        && node.auth_issue().is_none()
}

fn refused() -> Slot {
    Slot::Pending(Arc::new(Mutex::new(Pending {
        buffered: Vec::new(),
        outcome: Some(None),
        since: Instant::now(),
    })))
}

/// Decide one new flow and start its relay. `None` means it was refused and
/// already recorded; the datagrams are dropped, as the network would.
fn open_session(
    relay: Relay,
    path: &Arc<dyn ReturnPath>,
    ctx: &Arc<EngineContext>,
    flow: Intercepted,
    payloads: Vec<Vec<u8>>,
    rt: &tokio::runtime::Handle,
) -> Option<mpsc::Sender<Vec<u8>>> {
    let dns = ctx.dns_cfg.load_full();
    let announced = if relay.wants_host(ctx, &flow, TransportProtocol::Udp) {
        sniff::quic_host(&payloads).host()
    } else {
        None
    };
    let decision = relay.decide(ctx, &flow, announced.as_deref(), TransportProtocol::Udp)?;
    let req = decision.target;
    let proxied = matches!(req.action, RuleAction::Proxy(_));
    // A DNS question behind a node without UDP is asked over TCP by `run_udp`.
    if proxied && flow.dst.port() != 53 && !req.node.as_ref().is_some_and(carries_udp) {
        req.flow.block();
        ctx.telemetry.mem_logs().push(
            MemLogLevel::Warn,
            MemLogCategory::Bypass,
            &decision.label,
            format!(
                "{} UDP proxy rejected -> {} (requires SOCKS5/Shadowsocks UDP)",
                relay.mode.short_name(),
                flow.dst
            ),
        );
        return None;
    }
    let protection = ctx.protection.load_full();
    if decision.source != RuleSource::LoopGuard {
        if let Some(reason) = udp_policy_block_reason(&protection, &dns, flow.dst.port(), proxied) {
            req.flow.block();
            ctx.telemetry.mem_logs().push(
                MemLogLevel::Warn,
                MemLogCategory::Bypass,
                &decision.label,
                format!(
                    "{} UDP policy rejected ({reason}) -> {}:{}",
                    relay.mode.short_name(),
                    flow.dst.ip(),
                    flow.dst.port()
                ),
            );
            return None;
        }
    }
    let mut sink = match path.open(&flow) {
        Ok(sink) => sink,
        Err(err) => {
            req.flow.fail_with(crate::failure::io_reason(err.kind()));
            ctx.telemetry.mem_logs().push(
                MemLogLevel::Error,
                MemLogCategory::Error,
                &decision.label,
                format!(
                    "{} UDP return path failed -> {}: {err}",
                    relay.mode.short_name(),
                    flow.dst
                ),
            );
            return None;
        }
    };
    let idle = Duration::from_secs(dns.udp_session_timeout_secs.clamp(1, 86_400));
    let (tx, rx) = mpsc::channel::<Vec<u8>>(32);
    let (reply_tx, mut reply_rx) = mpsc::channel::<Vec<u8>>(32);
    for payload in payloads {
        let _ = tx.try_send(payload);
    }
    rt.spawn(upstream::run_udp(
        req,
        flow.src,
        idle,
        rx,
        UdpReply::Payload(reply_tx),
    ));
    rt.spawn(async move {
        while let Some(datagram) = reply_rx.recv().await {
            match sink.send(&datagram) {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
                Err(_) => break,
            }
        }
    });
    Some(tx)
}
