//! UDP sessions for redirect engines: one upstream socket per app endpoint and
//! original destination, with replies sent back through an engine-specific path.

use super::{Intercepted, Relay};
use crate::tun::stack::udp_policy_rejects;
use crate::tun::upstream::{self, UdpReply};
use crate::EngineContext;
use proxyfilter_core::{
    MemLogCategory, MemLogLevel, ProxyProtocol, RuleAction, RuleSource, TransportProtocol,
};
use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

/// Most concurrent UDP sessions per redirect engine.
pub(crate) const MAX_UDP_SESSIONS: usize = 2048;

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
    sessions: HashMap<(SocketAddr, SocketAddr, Option<String>), mpsc::Sender<Vec<u8>>>,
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
        let payload = match self.sessions.get(&key) {
            Some(tx) => match tx.try_send(payload) {
                Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => return,
                Err(mpsc::error::TrySendError::Closed(payload)) => {
                    self.sessions.remove(&key);
                    payload
                }
            },
            None => payload,
        };
        if self.sessions.len() >= self.limit {
            self.sessions.retain(|_, tx| !tx.is_closed());
            if self.sessions.len() >= self.limit {
                return;
            }
        }
        let dns = ctx.dns_cfg.load_full();
        let Some(decision) = self.relay.decide(ctx, &flow, TransportProtocol::Udp) else {
            return;
        };
        let req = decision.target;
        let proxied = matches!(req.action, RuleAction::Proxy(_));
        if proxied {
            let socks5_udp = req.node.as_ref().is_some_and(|route| {
                let n = &route.exit;
                !route.is_chain()
                    && n.protocol == ProxyProtocol::Socks5
                    && n.supports_udp
                    && n.username.is_none()
                    && n.password.is_none()
            });
            if !socks5_udp {
                req.flow.block();
                ctx.telemetry.mem_logs().push(
                    MemLogLevel::Warn,
                    MemLogCategory::Bypass,
                    &decision.label,
                    format!(
                        "{} UDP proxy rejected -> {} (requires authless SOCKS5 UDP)",
                        self.relay.mode.short_name(),
                        flow.dst
                    ),
                );
                return;
            }
        }
        let protection = ctx.protection.load_full();
        if decision.source != RuleSource::LoopGuard
            && udp_policy_rejects(&protection, &dns, flow.dst.port(), proxied)
        {
            req.flow.block();
            return;
        }
        let mut sink = match self.path.open(&flow) {
            Ok(sink) => sink,
            Err(err) => {
                req.flow.fail();
                ctx.telemetry.mem_logs().push(
                    MemLogLevel::Error,
                    MemLogCategory::Error,
                    &decision.label,
                    format!(
                        "{} UDP return path failed -> {}: {err}",
                        self.relay.mode.short_name(),
                        flow.dst
                    ),
                );
                return;
            }
        };
        let idle = Duration::from_secs(dns.udp_session_timeout_secs.clamp(1, 86_400));
        let (tx, rx) = mpsc::channel::<Vec<u8>>(32);
        let (reply_tx, mut reply_rx) = mpsc::channel::<Vec<u8>>(32);
        let _ = tx.try_send(payload);
        self.sessions.insert(key, tx);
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
    }
}
