//! Shared data plane for redirect engines (nftables, eBPF, pf, Network
//! Extension).
//!
//! The operating system hands these engines an accepted socket or datagram
//! together with the destination the app originally asked for. From there the
//! policy is identical to the TUN stack: find the owning app, evaluate the
//! rules once, then block, relay directly or relay through the chosen node.
//! A failure on a proxied or blocked route never falls back to direct.

#[cfg(target_os = "linux")]
pub(crate) mod linux_sock;
#[cfg(unix)]
pub(crate) mod runner;
#[cfg(unix)]
pub(crate) mod serve;
#[cfg(target_os = "linux")]
pub(crate) mod zero_copy;
// Windows redirects TCP only, so the UDP return path is unused there.
#[cfg_attr(windows, allow(dead_code))]
pub(crate) mod udp;

use crate::process::RunningProcessInfo;
use crate::sniff;
use crate::tun::device::OutboundGuard;
use crate::tun::stack::build_record_for_target;
use crate::tun::upstream::{self, UpstreamTarget};
use crate::EngineContext;
use proxyfilter_core::telemetry::FlowGuard;
use proxyfilter_core::{
    is_multicast_or_link_local, EngineMode, MemLogCategory, MemLogLevel, RuleAction,
    TransportProtocol,
};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;

/// One connection or datagram flow the OS redirected to us.
#[derive(Debug, Clone)]
pub(crate) struct Intercepted {
    /// The app's own socket address.
    pub src: SocketAddr,
    /// The destination the app asked for before the redirect (port-only placeholder when `domain` is un-resolved).
    pub dst: SocketAddr,
    /// Original hostname when the OS hook intercepted a domain-addressed flow (e.g. macOS NetworkExtension).
    pub domain: Option<String>,
    /// The owner when the hook already knows it (eBPF, Network Extension, WFP).
    /// `None` means look it up from the system socket table.
    pub owner: Option<RunningProcessInfo>,
    /// Where the OS delivered the flow to us, when replies must leave from there.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub local: Option<SocketAddr>,
}

/// The engine-specific parts of a redirect data plane.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Relay {
    pub mode: EngineMode,
    /// Name shown for flows whose app cannot be identified.
    pub unknown_name: &'static str,
    /// Keeps our own upstream sockets out of the redirect.
    pub guard: OutboundGuard,
}

/// Rule decision for one intercepted flow, plus its accounting guard.
pub(crate) struct Decision {
    pub target: UpstreamTarget,
    pub label: String,
    #[cfg_attr(windows, allow(dead_code))]
    pub source: proxyfilter_core::RuleSource,
}

impl Relay {
    /// Whether this flow's rules may hinge on a host name it has yet to send.
    pub(crate) fn wants_host(
        &self,
        ctx: &EngineContext,
        flow: &Intercepted,
        protocol: TransportProtocol,
    ) -> bool {
        flow.domain.is_none()
            && sniff::wants_host(
                ctx,
                &ctx.rules.snapshot(),
                sniff::app_of(flow.owner.as_ref()),
                flow.dst,
                protocol,
            )
    }

    /// Identify the app, evaluate the rules and open the accounting record.
    /// `announced` is the host name found in the flow's first bytes, if any.
    /// Returns `None` after recording a block.
    pub(crate) fn decide(
        &self,
        ctx: &Arc<EngineContext>,
        flow: &Intercepted,
        announced: Option<&str>,
        protocol: TransportProtocol,
    ) -> Option<Decision> {
        // Callers look the owner up beforehand, off this thread, when the
        // hook did not supply it. `None` here means the app is unknown.
        let owner = flow.owner.clone();
        let (pid, name, path) = owner.map(|p| (p.pid, p.name, p.path)).unwrap_or_default();
        let dns = ctx.dns_cfg.load_full();
        let snapshot = ctx.rules.snapshot();
        let shown_host = flow.domain.as_deref().or(announced);
        // An IPv4 address seen through an IPv6 socket must still meet IPv4 rules.
        let dst = SocketAddr::new(flow.dst.ip().to_canonical(), flow.dst.port());
        let (outcome, by_name) = sniff::evaluate_named(
            ctx,
            &snapshot,
            (pid, &name, &path),
            shown_host,
            dst,
            protocol,
        );
        let node = match &outcome.action {
            RuleAction::Proxy(id) => snapshot.lookup_route_for(id, protocol),
            _ => None,
        };
        let nic = match &outcome.action {
            RuleAction::DirectNic(id) => Some(id.clone()),
            _ => outcome
                .via_nic
                .clone()
                .or_else(|| node.as_ref().and_then(|n| n.entry().bind_nic_id.clone())),
        };
        let mut record = build_record_for_target(
            self.mode,
            self.unknown_name,
            pid,
            &name,
            &path,
            protocol,
            flow.src,
            shown_host,
            dst,
            &outcome,
            nic.as_deref(),
        );
        if flow.domain.is_none() {
            record.dst_ip = Some(dst.ip());
            record.is_ipv6 = dst.is_ipv6();
        }
        let protection = ctx.protection.load_full();
        let guard: FlowGuard = ctx.telemetry.begin_flow(
            record,
            outcome.eval_ns,
            &outcome.action,
            protection.handle_direct_connections,
        );
        let process_name = name.clone();
        let label = if name.is_empty() {
            self.unknown_name.to_owned()
        } else {
            name
        };
        let missing_proxy = matches!(outcome.action, RuleAction::Proxy(_)) && node.is_none();
        let not_unicast = dns.bypass_lan_multicast
            && !dst.ip().is_unspecified()
            && (is_multicast_or_link_local(dst.ip())
                || crate::tun::broadcast::is_local_broadcast(dst.ip()));
        if missing_proxy
            || not_unicast
            || matches!(
                outcome.action,
                RuleAction::Block | RuleAction::AdaptiveGroup { .. }
            )
        {
            if !guard.block() {
                // A resent SYN or datagram of an attempt already logged and
                // counted: keep the rule's hit count at one per attempt.
                snapshot.uncount(&outcome);
                return None;
            }
            let shown_dst = match shown_host {
                Some(host) => format!("{host}:{}", dst.port()),
                None => dst.to_string(),
            };
            ctx.telemetry.mem_logs().push(
                MemLogLevel::Warn,
                MemLogCategory::Bypass,
                &label,
                format!(
                    "{} {protocol:?} blocked -> {} [{}]",
                    self.mode.short_name(),
                    shown_dst,
                    outcome.rule_name
                ),
            );
            return None;
        }
        let source = outcome.rule_source;
        // A direct flow keeps the address the app chose.
        let named =
            by_name && flow.domain.is_none() && matches!(outcome.action, RuleAction::Proxy(_));
        let domain = flow
            .domain
            .clone()
            .or_else(|| announced.filter(|_| named).map(str::to_owned));
        Some(Decision {
            source,
            target: UpstreamTarget {
                forwarded: None,
                ctx: Arc::clone(ctx),
                dst,
                domain,
                named,
                pid,
                process_name,
                process_path: path,
                action: outcome.action,
                node,
                nic,
                nic_missing_policy: outcome.nic_missing_policy,
                guard: self.guard,
                flow: guard,
            },
            label,
        })
    }

    /// Decide and relay one redirected TCP connection until either side closes.
    pub(crate) async fn tcp(&self, ctx: Arc<EngineContext>, client: TcpStream, flow: Intercepted) {
        let mut flow = flow;
        if flow.owner.is_none() {
            flow.owner =
                crate::process::resolver::resolve((TransportProtocol::Tcp, flow.src, flow.dst))
                    .await;
        }
        let announced = if self.wants_host(&ctx, &flow, TransportProtocol::Tcp) {
            sniff::peek_host(&client, flow.dst.port()).await
        } else {
            None
        };
        let Some(decision) = self.decide(&ctx, &flow, announced.as_deref(), TransportProtocol::Tcp)
        else {
            reset(&client);
            return;
        };
        let req = decision.target;
        let start = Instant::now();
        let upstream = tokio::select! {
            biased;
            _ = req.flow.aborted() => {
                req.flow.close();
                reset(&client);
                return;
            }
            res = upstream::connect_tcp(&req, req.dst) => match res {
                Ok(stream) => stream,
                Err(err) => {
                    // A failed connection is listed by name too, if its app has spoken.
                    let mut first = vec![0u8; 16 * 1024];
                    if let Ok(n) = client.try_read(&mut first) {
                        sniff::NameProbe::new(&req.flow).stream(&req.flow, &first[..n]);
                    }
                    let proxied = matches!(req.action, RuleAction::Proxy(_));
                    let route = crate::failure::route_tag(&req.action);
                    let reason = crate::failure::classify(&err, proxied);
                    req.flow.fail_with(reason);
                    crate::failure::log_dial_failure_with(
                        ctx.telemetry.mem_logs(),
                        &decision.label,
                        req.dst,
                        route,
                        proxied,
                        reason,
                        format!(
                            "{} TCP dial failed -> {} [{route}]: {err}",
                            self.mode.short_name(),
                            req.dst
                        ),
                    );
                    reset(&client);
                    return;
                }
            }
        };
        req.flow
            .set_rtt_ms(start.elapsed().as_millis().min(u32::MAX as u128) as u32);
        let mut client = client;
        let dns = (req.dst.port() == 53).then(|| {
            let proxied = matches!(req.action, RuleAction::Proxy(_));
            (&*ctx.loop_guard, &*ctx.protection, proxied)
        });
        splice(&mut client, upstream, req.flow, dns).await;
    }
}

/// Move bytes both ways between a connected client and its upstream until either
/// side ends or the user disconnects the flow, then record how it ended.
pub(crate) async fn splice(
    client: &mut TcpStream,
    upstream: crate::upstream::UpstreamStream,
    flow: FlowGuard,
    dns: DnsCheck<'_>,
) {
    crate::udp_socket::configure_tcp_keepalive(client);
    if let Some(upstream) = upstream.tcp_ref() {
        crate::udp_socket::configure_tcp_keepalive(upstream);
    }
    // Plain sockets can move bulk data without copying it through here.
    #[cfg(target_os = "linux")]
    if let Some(upstream) = upstream.tcp_ref().filter(|_| dns.is_none()) {
        let result = tokio::select! {
            biased;
            _ = flow.aborted() => None,
            res = zero_copy::relay(client, upstream, &flow, sniff::NameProbe::new(&flow)) => {
                Some(res)
            }
        };
        return settle(client, flow, result);
    }
    let result = {
        let (client_in, client_out) = client.split();
        let (up_in, up_out) = upstream.into_split();
        tokio::select! {
            biased;
            _ = flow.aborted() => None,
            res = async {
                tokio::try_join!(
                    pump(client_in, up_out, &flow, true, dns),
                    pump(up_in, client_out, &flow, false, None),
                )
            } => Some(res.map(|_| ())),
        }
    };
    settle(client, flow, result);
}

/// Close a relayed flow the way it ended; `None` means it was disconnected.
fn settle(client: &TcpStream, flow: FlowGuard, result: Option<std::io::Result<()>>) {
    match result {
        None => {
            reset(client);
            flow.close();
        }
        Some(Ok(())) => flow.close(),
        Some(Err(err)) => {
            if cut_off(err.kind()) {
                // A plain close would make a broken download look complete.
                reset(client);
            }
            flow.end_relay(crate::failure::io_reason(err.kind()));
        }
    }
}

/// Make the coming close a reset, so the app fails fast as on a firewall reject.
/// A zero linger never blocks the dropping thread.
#[allow(deprecated)]
pub(crate) fn reset(stream: &TcpStream) {
    let _ = stream.set_linger(Some(std::time::Duration::ZERO));
}

/// Whether a relay error means the connection broke, rather than an upstream
/// that merely skipped its closing handshake (common with TLS proxies).
pub(crate) fn cut_off(kind: std::io::ErrorKind) -> bool {
    use std::io::ErrorKind::{ConnectionAborted, ConnectionReset, TimedOut};
    matches!(kind, ConnectionReset | ConnectionAborted | TimedOut)
}

/// Whether a `shutdown()` error simply means the peer already closed its end,
/// so the opposite relay direction must still be allowed to drain its tail bytes.
pub(crate) fn is_peer_closed_error(kind: std::io::ErrorKind) -> bool {
    use std::io::ErrorKind::{BrokenPipe, ConnectionReset, NotConnected};
    matches!(kind, NotConnected | BrokenPipe | ConnectionReset)
}

/// Port-53 checks for an upload direction: the guard, live protection
/// settings and whether the flow is proxied.
pub(crate) type DnsCheck<'a> = Option<(
    &'a crate::LoopGuard,
    &'a arc_swap::ArcSwap<proxyfilter_core::AdvancedProtectionConfig>,
    bool,
)>;

/// Copy one direction, accounting each written chunk, then half-close. With
/// `dns`, only whole, allowed TCP DNS messages are forwarded.
pub(crate) async fn pump(
    mut input: impl AsyncRead + Unpin,
    mut output: impl AsyncWrite + Unpin,
    flow: &FlowGuard,
    upload: bool,
    dns: DnsCheck<'_>,
) -> std::io::Result<()> {
    const MIN_RELAY_BUF: usize = 32 * 1024;
    const MAX_RELAY_BUF: usize = 256 * 1024;
    let mut buf = vec![0u8; MIN_RELAY_BUF];
    let mut frames = crate::loop_guard::DnsFrames::default();
    let mut name = if upload {
        sniff::NameProbe::new(flow)
    } else {
        sniff::NameProbe::off()
    };
    loop {
        let n = input.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        name.stream(flow, &buf[..n]);
        // Grow at 75% fill so MSS-aligned reads (1460 B / 8960 B) ramp smoothly.
        let grow = dns.is_none() && n * 4 >= buf.len() * 3;
        let ready;
        let out = match dns {
            Some((guard, protection, proxied)) => {
                let current = protection.load_full();
                ready = frames
                    .push(&buf[..n], guard, &current, proxied)
                    .map_err(std::io::Error::other)?;
                &ready[..]
            }
            None => &buf[..n],
        };
        output.write_all(out).await?;
        // An encrypting upstream may still hold the bytes, and the peer may
        // wait for them before it says anything.
        output.flush().await?;
        if upload {
            flow.add_bytes(out.len() as u64, 0);
        } else {
            flow.add_bytes(0, out.len() as u64);
        }
        if grow && buf.len() < MAX_RELAY_BUF {
            buf.resize((buf.len() * 2).min(MAX_RELAY_BUF), 0);
        }
    }
    if let Err(err) = output.shutdown().await {
        if !is_peer_closed_error(err.kind()) {
            return Err(err);
        }
    }
    Ok(())
}

/// Count of live relays, released when the guard drops.
#[cfg(any(unix, test))]
pub(crate) struct Slots(Arc<std::sync::atomic::AtomicUsize>);

#[cfg(any(unix, test))]
impl Slots {
    pub(crate) fn new() -> Self {
        Self(Arc::new(std::sync::atomic::AtomicUsize::new(0)))
    }

    /// Take one slot unless `limit` are already in use.
    pub(crate) fn try_take(&self, limit: usize) -> Option<SlotGuard> {
        use std::sync::atomic::Ordering;
        let mut current = self.0.load(Ordering::Relaxed);
        loop {
            if current >= limit {
                return None;
            }
            match self.0.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Some(SlotGuard(Arc::clone(&self.0))),
                Err(seen) => current = seen,
            }
        }
    }
}

/// One occupied relay slot.
#[cfg(any(unix, test))]
pub(crate) struct SlotGuard(Arc<std::sync::atomic::AtomicUsize>);

#[cfg(any(unix, test))]
impl Drop for SlotGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod half_close_tests {
    use super::*;
    use std::io;
    use std::pin::Pin;
    use std::task::{Context, Poll};

    struct ShutdownErrWriter(io::ErrorKind);

    impl AsyncWrite for ShutdownErrWriter {
        fn poll_write(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            Poll::Ready(Ok(buf.len()))
        }

        fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }

        fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Err(io::Error::from(self.0)))
        }
    }

    /// Accepts everything but delivers it only when flushed, as an encrypting
    /// stream does under back-pressure.
    #[derive(Default)]
    struct HoldsUntilFlush {
        held: Vec<u8>,
        delivered: Arc<std::sync::Mutex<Vec<u8>>>,
    }

    impl AsyncWrite for HoldsUntilFlush {
        fn poll_write(
            mut self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            self.held.extend_from_slice(buf);
            Poll::Ready(Ok(buf.len()))
        }

        fn poll_flush(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            let held = std::mem::take(&mut self.held);
            self.delivered.lock().unwrap().extend(held);
            Poll::Ready(Ok(()))
        }

        fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            self.poll_flush(cx)
        }
    }

    #[tokio::test]
    async fn a_chunk_is_delivered_while_the_sender_stays_open() {
        let store = Arc::new(proxyfilter_core::TelemetryStore::new());
        let flow = store.begin_flow(test_record(), 0, &RuleAction::Direct, true);
        let (mut app, input) = tokio::io::duplex(64);
        let output = HoldsUntilFlush::default();
        let delivered = Arc::clone(&output.delivered);
        app.write_all(b"request").await.unwrap();
        let seen = async {
            while *delivered.lock().unwrap() != b"request" {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        };
        tokio::select! {
            res = pump(input, output, &flow, true, None) => panic!("pump ended: {res:?}"),
            res = tokio::time::timeout(std::time::Duration::from_secs(2), seen) => {
                res.expect("the chunk stayed buffered");
            }
        }
    }

    fn test_record() -> proxyfilter_core::ConnectionRecord {
        proxyfilter_core::ConnectionRecord {
            id: 1,
            timestamp_ms: 0,
            pid: 0,
            process_name: "test".into(),
            process_path: String::new(),
            protocol: TransportProtocol::Tcp,
            is_ipv6: false,
            src_addr: "127.0.0.1:1".into(),
            dst_host: "127.0.0.1".into(),
            dst_ip: None,
            dst_port: 80,
            rule_name: "test".into(),
            rule_source: proxyfilter_core::RuleSource::User,
            action_label: "Direct".into(),
            engine_used: EngineMode::NftRedirect,
            nic_name: String::new(),
            up_bytes: 0,
            down_bytes: 0,
            rtt_ms: 0,
            lifetime_ms: 0,
            state: proxyfilter_core::ConnectionState::Active,
            failure: None,
        }
    }

    #[tokio::test]
    async fn half_close_peer_closed_error_preserves_opposite_tail_bytes() {
        let store = Arc::new(proxyfilter_core::TelemetryStore::new());
        let flow = store.begin_flow(test_record(), 0, &RuleAction::Direct, true);

        for kind in [
            io::ErrorKind::NotConnected,
            io::ErrorKind::BrokenPipe,
            io::ErrorKind::ConnectionReset,
        ] {
            let up = pump(
                std::io::Cursor::new(b"hi".as_slice()),
                ShutdownErrWriter(kind),
                &flow,
                true,
                None,
            );
            let down = async {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                let mut out = Vec::new();
                pump(
                    std::io::Cursor::new(b"final-bytes".as_slice()),
                    &mut out,
                    &flow,
                    false,
                    None,
                )
                .await?;
                Ok::<_, io::Error>(out)
            };
            let ((), drained) = tokio::try_join!(up, down).unwrap();
            assert_eq!(drained, b"final-bytes", "kind={kind:?}");
        }
    }
}
