//! RFC 1928 UDP ASSOCIATE. Only the TCP task owns the relay, its outbound
//! sockets and all upstream controls, so cancellation cannot leave a UDP task.
mod outbound;
mod policy;
#[cfg(test)]
mod tests;
pub(crate) mod wire;

use super::{socks, ClientProcess, Published};
use crate::mixed::Blocked;
use crate::sniff::{self, Found};
use crate::udp_socket::{
    configure_udp_socket, is_transient_udp_error, transient_udp_error_needs_backoff,
};
use anyhow::{ensure, Result};
use arc_swap::ArcSwap;
use outbound::{next_event, Flow, ProxyTransport, ReplyEvent};
use policy::{FlowFingerprint, Policy, ProxyTransportKey, Route, RouteDecision};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio::time::{sleep_until, timeout, timeout_at, Instant};
use wire::Datagram;

const MAX_FLOWS: usize = 64;
/// Datagrams held for one destination while its upstream is still opening.
/// Later ones are dropped, as a full socket buffer would drop them.
const QUEUED_PER_TARGET: usize = 32;
const IO_TIMEOUT: Duration = Duration::from_secs(5);
const OPEN_TIMEOUT: Duration = Duration::from_secs(15);
const ERROR_PAUSE: Duration = Duration::from_millis(50);
const BUF_SIZE: usize = 65_536;
/// UDP associations across all Mixed ports; each relays up to `MAX_FLOWS`.
static ASSOCIATIONS: Semaphore = Semaphore::const_new(1024);

#[derive(Clone)]
struct Session {
    active: Arc<ArcSwap<Published>>,
    published: Arc<Published>,
    process: ClientProcess,
    listener: SocketAddr,
    relay: SocketAddr,
    client: SocketAddr,
}

/// Serve a single explicit SOCKS5 request. The client's TCP address is never
/// taken from the request. A zero UDP port is learned from the first valid frame.
pub(super) async fn associate(
    mut control: TcpStream,
    listener: SocketAddr,
    source_host: String,
    source_port: u16,
    active: Arc<ArcSwap<Published>>,
    process: ClientProcess,
) -> Result<()> {
    let bind_ip = control.local_addr()?.ip().to_canonical();
    let peer = control.peer_addr()?.ip().to_canonical();
    let source = source_host.parse::<IpAddr>().map(|ip| ip.to_canonical());
    if !super::port::permits(&active.load().ctx, listener, peer)
        || !source.is_ok_and(|ip| ip.is_unspecified() || ip == peer)
    {
        return reject(&mut control, 2).await;
    }
    let Ok(_slot) = ASSOCIATIONS.try_acquire() else {
        return reject(&mut control, 1).await;
    };
    let Ok(socket) = UdpSocket::bind((bind_ip, 0)).await else {
        return reject(&mut control, 1).await;
    };
    configure_udp_socket(&socket);
    let relay = socket.local_addr()?;
    let mut session = Session {
        published: active.load_full(),
        active,
        process,
        listener,
        relay,
        client: SocketAddr::new(peer, source_port),
    };
    timeout(IO_TIMEOUT, socks::reply(&mut control, 0, Some(relay))).await??;
    let mut byte = [0];
    tokio::select! {
        biased;
        // EOF, read failure, or unexpected control data ends the association
        // even while an upstream handshake or name lookup is pending.
        result = control.read(&mut byte) => {
            ensure!(result? == 0, "unexpected data on UDP control stream");
            Ok(())
        }
        result = session.run(socket) => result,
    }
}

async fn reject(control: &mut TcpStream, status: u8) -> Result<()> {
    timeout(IO_TIMEOUT, socks::reply(control, status, None)).await?
}

struct PendingDirect {
    id: u64,
    target: wire::Target,
    announced: Option<String>,
    fingerprint: FlowFingerprint,
    queued: Vec<Vec<u8>>,
}

struct PendingProxy {
    id: u64,
    target: wire::Target,
    key: ProxyTransportKey,
    route: Route,
    /// `raws[0]` already passed `dns_check` in `Route::select`; `&raws[1..]`
    /// arrived while opening and are checked on flush.
    raws: Vec<Vec<u8>>,
    opened_at: Instant,
    resolved_named: Option<wire::Target>,
}

/// Destinations whose upstream or per-node DNS is still opening, with the
/// datagrams that arrived meanwhile.
#[derive(Default)]
struct Opening {
    next_transport_id: u64,
    direct_tasks: JoinSet<(u64, Result<Flow>)>,
    direct_targets: Vec<PendingDirect>,
    transport_tasks: JoinSet<(ProxyTransportKey, Result<ProxyTransport>)>,
    opening_transports: Vec<ProxyTransportKey>,
    waiting_proxy: Vec<PendingProxy>,
    dns_tasks: JoinSet<(u64, Result<Option<wire::Target>>)>,
    dns_pending: Vec<PendingProxy>,
}

impl Opening {
    fn next_id(&mut self) -> u64 {
        self.next_transport_id = self.next_transport_id.wrapping_add(1).max(1);
        self.next_transport_id
    }

    fn target_count(&self) -> usize {
        self.direct_targets.len() + self.waiting_proxy.len() + self.dns_pending.len()
    }

    fn queue_if_opening(&mut self, target: &wire::Target, raw: &[u8]) -> bool {
        if let Some(pending) = self.direct_targets.iter_mut().find(|p| p.target == *target) {
            if pending.queued.len() < QUEUED_PER_TARGET {
                pending.queued.push(raw.to_vec());
            }
            return true;
        }
        if let Some(pending) = self.waiting_proxy.iter_mut().find(|p| p.target == *target) {
            if pending.raws.len() <= QUEUED_PER_TARGET {
                pending.raws.push(raw.to_vec());
            }
            return true;
        }
        if let Some(pending) = self.dns_pending.iter_mut().find(|p| p.target == *target) {
            if pending.raws.len() <= QUEUED_PER_TARGET {
                pending.raws.push(raw.to_vec());
            }
            return true;
        }
        false
    }

    fn is_opening_transport(&self, key: &ProxyTransportKey) -> bool {
        self.opening_transports.contains(key)
    }

    fn references_key(&self, key: &ProxyTransportKey) -> bool {
        self.waiting_proxy.iter().any(|p| p.key == *key)
            || self.dns_pending.iter().any(|p| p.key == *key)
    }

    fn revalidate(&mut self, session: &Session, policy: &Policy) {
        self.direct_targets.retain(|p| {
            policy.revalidate_flow(
                session,
                &p.target,
                p.announced.as_deref(),
                None,
                &p.fingerprint,
            )
        });
        self.waiting_proxy.retain(|p| {
            policy.revalidate_flow(
                session,
                &p.target,
                p.route.announced.as_deref(),
                None,
                &p.route.fingerprint,
            )
        });
        self.dns_pending.retain(|p| {
            policy.revalidate_flow(
                session,
                &p.target,
                p.route.announced.as_deref(),
                None,
                &p.route.fingerprint,
            )
        });
    }
}

/// A destination given by address whose QUIC hello, which names the host, is
/// still incomplete although a domain rule may decide.
struct Hello {
    target: wire::Target,
    raws: Vec<Vec<u8>>,
    until: Instant,
}

fn quic_host(raws: &[Vec<u8>]) -> Found {
    let payloads: Vec<Vec<u8>> = raws
        .iter()
        .filter_map(|raw| Some(Datagram::parse(raw)?.payload.to_vec()))
        .collect();
    sniff::quic_host(&payloads)
}

fn prune_transports(transports: &mut Vec<ProxyTransport>, flows: &[Flow], opening: &Opening) {
    transports.retain(|t| {
        flows.iter().any(|f| f.transport_id() == Some(t.id)) || opening.references_key(&t.key)
    });
}

fn drop_transport_flows(flows: &mut Vec<Flow>, transport_id: u64, fail: bool) {
    let mut i = 0;
    while i < flows.len() {
        if flows[i].transport_id() == Some(transport_id) {
            let flow = flows.swap_remove(i);
            if fail {
                flow.fail();
            }
        } else {
            i += 1;
        }
    }
}

impl Session {
    async fn reply_dns_refused(&self, socket: &UdpSocket, frame: &Datagram<'_>) {
        if frame.target.port != 53 || self.client.port() == 0 {
            return;
        }
        let Some(refused) = crate::dns::wire::build_refused(frame.payload) else {
            return;
        };
        let Some(mut pkt) = wire::target_header(&frame.target) else {
            return;
        };
        pkt.extend_from_slice(&refused);
        let _ = socket.send_to(&pkt, self.client).await;
    }

    fn log_dns_block(&self, frame: &Datagram<'_>, reason: &str) {
        let proc_name = if self.process.name.is_empty() {
            "mixed-client"
        } else {
            &self.process.name
        };
        let dst = SocketAddr::new(
            frame
                .target
                .ip()
                .unwrap_or(IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED)),
            frame.target.port,
        );
        crate::failure::log_dns_guard(
            self.published.ctx.telemetry.mem_logs(),
            proc_name,
            "UDP",
            dst,
            reason,
        );
    }

    /// Synchronize with any updated `Published` context or policy snapshots.
    /// Returns `true` when the underlying `EngineContext` & `EngineMode` stayed
    /// the same (so surviving flows remain valid); returns `false` when the
    /// context changed and all prior state was torn down.
    fn sync_policy(
        &mut self,
        policy: &mut Policy,
        flows: &mut Vec<Flow>,
        transports: &mut Vec<ProxyTransport>,
        opening: &mut Opening,
        hellos: &mut Vec<Hello>,
    ) -> bool {
        let latest = self.active.load();
        let same_context =
            Arc::ptr_eq(&self.published.ctx, &latest.ctx) && self.published.mode == latest.mode;
        if !same_context {
            flows.clear();
            transports.clear();
            *opening = Opening::default();
            hellos.clear();
            self.published = self.active.load_full();
            *policy = Policy::load(&self.published.ctx);
            return false;
        }
        if Arc::ptr_eq(&self.published, &latest) && policy.current(&self.published.ctx) {
            return true;
        }
        self.published = self.active.load_full();
        *policy = Policy::load(&self.published.ctx);
        flows.retain(|f| {
            policy.revalidate_flow(
                self,
                &f.target,
                f.announced.as_deref(),
                Some(f.resolved_ip),
                &f.fingerprint,
            )
        });
        opening.revalidate(self, policy);
        prune_transports(transports, flows, opening);
        true
    }

    fn spawn_transport_open(
        &self,
        policy: &Policy,
        pending: &PendingProxy,
        deadline: Instant,
        opening: &mut Opening,
    ) {
        let key = pending.key.clone();
        if opening.is_opening_transport(&key) {
            return;
        }
        let id = opening.next_id();
        opening.opening_transports.push(key.clone());
        let session = self.clone();
        let policy = policy.clone();
        let target = pending.target.clone();
        let route_node = pending.route.node.clone();
        let route_named = pending.route.named.clone();
        let route_outcome = pending.route.outcome.clone();
        let route_record = pending.route.record.clone();
        let route_announced = pending.route.announced.clone();
        let route_fp = pending.route.fingerprint.clone();
        let limit = deadline.min(Instant::now() + OPEN_TIMEOUT);
        opening.transport_tasks.spawn(async move {
            let route = Route {
                outcome: route_outcome,
                node: route_node,
                record: route_record,
                named: route_named,
                announced: route_announced,
                fingerprint: route_fp,
                transport_key: Some(key.clone()),
            };
            let res = timeout_at(
                limit,
                ProxyTransport::open(id, &session, &policy, &target, &route),
            )
            .await
            .map_err(|_| anyhow::anyhow!("UDP proxy transport timed out"))
            .and_then(|r| r);
            (key, res)
        });
    }

    /// Attach a pending proxied destination to `transport`, send its initial
    /// packet plus any queued packets in order, and push the resulting `Flow`.
    /// Returns `false` when `transport` itself failed and must be dropped.
    async fn attach_and_flush_proxied(
        &self,
        socket: &UdpSocket,
        policy: &Policy,
        pending: PendingProxy,
        transport: &ProxyTransport,
        flows: &mut Vec<Flow>,
        deadline: &mut Instant,
    ) -> bool {
        if flows.len() >= MAX_FLOWS {
            return true;
        }
        if !policy.revalidate_flow(
            self,
            &pending.target,
            pending.route.announced.as_deref(),
            Some(transport.upstream_ip),
            &pending.route.fingerprint,
        ) {
            return true;
        }
        let mut flow = match Flow::attach_proxied(
            self,
            policy,
            &pending.target,
            pending.route,
            pending.resolved_named,
            transport,
            pending.opened_at,
        ) {
            Ok(flow) => flow,
            Err(error) => {
                tracing::debug!(%error, "UDP proxied target rejected on shared transport");
                return true;
            }
        };
        let mut iter = pending.raws.into_iter();
        if let Some(first_raw) = iter.next() {
            if let Some(frame) = Datagram::parse(&first_raw) {
                let limit = (*deadline).min(Instant::now() + IO_TIMEOUT);
                match timeout_at(limit, transport.send(&flow, &first_raw, frame.payload)).await {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => {
                        tracing::debug!(%error, "UDP proxied transport send failed");
                        flow.fail();
                        return false;
                    }
                    Err(_) => {
                        tracing::debug!("UDP proxied transport send timed out");
                        flow.fail();
                        return false;
                    }
                }
            }
        }
        for raw in iter {
            let Some(frame) = Datagram::parse(&raw) else {
                continue;
            };
            if let Some(reason) = policy.dns_check(self, &frame, true) {
                self.log_dns_block(&frame, reason);
                self.reply_dns_refused(socket, &frame).await;
                policy.block(
                    self,
                    &frame.target,
                    None,
                    policy::guard_reason(reason),
                    0,
                    &flow.action,
                );
                continue;
            }
            match timeout(IO_TIMEOUT, transport.send(&flow, &raw, frame.payload)).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    tracing::debug!(%error, "UDP proxied destination failed");
                    flow.fail();
                    return false;
                }
                Err(_) => {
                    tracing::debug!("UDP proxied destination timed out");
                    flow.fail();
                    return false;
                }
            }
        }
        let next_idle = Instant::now() + policy.idle();
        flow.expires = next_idle;
        flows.push(flow);
        *deadline = next_idle;
        true
    }

    /// Choose the route of a new destination and open or attach it.
    /// `raws` are its datagrams so far, `in_use` the total destinations held.
    #[allow(clippy::too_many_arguments)]
    async fn open(
        &self,
        socket: &UdpSocket,
        policy: &Policy,
        mut raws: Vec<Vec<u8>>,
        announced: Option<&str>,
        in_use: usize,
        deadline: &mut Instant,
        flows: &mut Vec<Flow>,
        transports: &mut Vec<ProxyTransport>,
        opening: &mut Opening,
    ) {
        let Some((target, payload_len, route)) = ({
            let Some(first_raw) = raws.first() else {
                return;
            };
            let Some(frame) = Datagram::parse(first_raw) else {
                return;
            };
            if in_use >= MAX_FLOWS {
                let preview = policy.preview_action(self, &frame.target, announced);
                policy.block(
                    self,
                    &frame.target,
                    announced,
                    (proxyfilter_core::RuleSource::UdpLimit, "UDP 目标数达到上限"),
                    preview.eval_ns,
                    &preview.action,
                );
                return;
            }
            policy.learn_address(self, &frame.target).await;
            match Route::select(self, policy, &frame, announced) {
                RouteDecision::Selected(route) => {
                    Some((frame.target.clone(), frame.payload.len(), *route))
                }
                RouteDecision::DnsRefused => {
                    self.reply_dns_refused(socket, &frame).await;
                    None
                }
                RouteDecision::Blocked => None,
            }
        }) else {
            return;
        };
        if let Some(key) = route.transport_key.clone() {
            let needs_node_dns = route.node.as_ref().is_some_and(|n| !n.exit.dns.is_empty())
                && target.host.parse::<IpAddr>().is_err();
            let pending_id = opening.next_id();
            let pending = PendingProxy {
                id: pending_id,
                target: target.clone(),
                key: key.clone(),
                route,
                raws,
                opened_at: Instant::now(),
                resolved_named: None,
            };
            if needs_node_dns {
                let session = self.clone();
                let policy = policy.clone();
                let target_clone = target.clone();
                let route_for_dns = Route {
                    outcome: pending.route.outcome.clone(),
                    node: pending.route.node.clone(),
                    record: pending.route.record.clone(),
                    named: pending.route.named.clone(),
                    announced: pending.route.announced.clone(),
                    fingerprint: pending.route.fingerprint.clone(),
                    transport_key: pending.route.transport_key.clone(),
                };
                let limit = (*deadline).min(Instant::now() + OPEN_TIMEOUT);
                opening.dns_pending.push(pending);
                opening.dns_tasks.spawn(async move {
                    let res = timeout_at(
                        limit,
                        Flow::resolve_node_dns(&session, &policy, &target_clone, &route_for_dns),
                    )
                    .await
                    .map_err(|_| anyhow::anyhow!("UDP node DNS timed out"))
                    .and_then(|r| r);
                    (pending_id, res)
                });
                return;
            }
            if let Some(pos) = transports.iter().position(|t| t.key == key) {
                let transport_id = transports[pos].id;
                let ok = self
                    .attach_and_flush_proxied(
                        socket,
                        policy,
                        pending,
                        &transports[pos],
                        flows,
                        deadline,
                    )
                    .await;
                if !ok {
                    transports.remove(pos);
                    drop_transport_flows(flows, transport_id, false);
                }
                return;
            }
            self.spawn_transport_open(policy, &pending, *deadline, opening);
            opening.waiting_proxy.push(pending);
            return;
        }

        // Direct / DirectNic: dedicated connected UDP socket per destination.
        let raw = raws.remove(0);
        let payload_offset = raw.len() - payload_len;
        let session = self.clone();
        let policy = policy.clone();
        let limit = (*deadline).min(Instant::now() + OPEN_TIMEOUT);
        let direct_id = opening.next_id();
        opening.direct_targets.push(PendingDirect {
            id: direct_id,
            target: target.clone(),
            announced: route.announced.clone(),
            fingerprint: route.fingerprint.clone(),
            queued: raws,
        });
        opening.direct_tasks.spawn(async move {
            let res = timeout_at(limit, async {
                let flow = Flow::open_direct(&session, &policy, &target, route).await?;
                let latest = session.active.load();
                if !Arc::ptr_eq(&session.published.ctx, &latest.ctx)
                    || session.published.mode != latest.mode
                {
                    drop(flow);
                    return Err(anyhow::anyhow!("context changed during UDP open"));
                }
                let current_policy = Policy::load(&latest.ctx);
                if !current_policy.revalidate_flow(
                    &session,
                    &flow.target,
                    flow.announced.as_deref(),
                    Some(flow.resolved_ip),
                    &flow.fingerprint,
                ) {
                    drop(flow);
                    return Err(anyhow::anyhow!("policy changed during UDP open"));
                }
                if let Err(e) = flow.send_direct(&raw[payload_offset..]).await {
                    flow.fail();
                    return Err(e);
                }
                Ok(flow)
            })
            .await
            .map_err(|_| anyhow::anyhow!("UDP destination timed out"))
            .and_then(|r| r);
            (direct_id, res)
        });
    }

    /// Send the datagrams that arrived for a direct destination while it was
    /// opening, in order, with the same DNS checks a cached flow applies.
    async fn flush_direct_queued(
        &self,
        socket: &UdpSocket,
        policy: &Policy,
        flow: &Flow,
        queued: &[Vec<u8>],
    ) -> bool {
        for raw in queued {
            let Some(frame) = Datagram::parse(raw) else {
                continue;
            };
            if let Some(reason) = policy.dns_check(self, &frame, false) {
                self.log_dns_block(&frame, reason);
                self.reply_dns_refused(socket, &frame).await;
                policy.block(
                    self,
                    &frame.target,
                    None,
                    policy::guard_reason(reason),
                    0,
                    &flow.action,
                );
                continue;
            }
            match timeout(IO_TIMEOUT, flow.send_direct(frame.payload)).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    tracing::debug!(%error, "UDP destination failed");
                    return false;
                }
                Err(_) => {
                    tracing::debug!("UDP destination timed out");
                    return false;
                }
            }
        }
        true
    }

    async fn run(&mut self, socket: UdpSocket) -> Result<()> {
        let mut policy = Policy::load(&self.published.ctx);
        let mut deadline = Instant::now() + policy.idle();
        let mut flows = Vec::<Flow>::new();
        let mut transports = Vec::<ProxyTransport>::new();
        let mut opening = Opening::default();
        let mut hellos = Vec::<Hello>::new();
        let mut incoming = vec![0; BUF_SIZE];
        let mut reply = vec![0; BUF_SIZE];
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Ok(());
            }
            let before = flows.len();
            flows.retain(|f| f.expires > now);
            if flows.len() != before {
                prune_transports(&mut transports, &flows, &opening);
            }
            if !hellos.is_empty() {
                self.sync_policy(
                    &mut policy,
                    &mut flows,
                    &mut transports,
                    &mut opening,
                    &mut hellos,
                );
            }
            while let Some(at) = hellos.iter().position(|h| h.until <= now) {
                // The rest never came: decide by address under the current policy.
                let late = hellos.swap_remove(at);
                let in_use = flows.len() + opening.target_count() + hellos.len();
                self.open(
                    &socket,
                    &policy,
                    late.raws,
                    None,
                    in_use,
                    &mut deadline,
                    &mut flows,
                    &mut transports,
                    &mut opening,
                )
                .await;
            }
            let wake = flows
                .iter()
                .map(|f| f.expires)
                .chain(hellos.iter().map(|h| h.until))
                .fold(deadline, Instant::min);
            tokio::select! {
                _ = sleep_until(wake) => continue,
                Some(joined) = opening.direct_tasks.join_next(), if !opening.direct_tasks.is_empty() => {
                    let same_ctx = self.sync_policy(
                        &mut policy,
                        &mut flows,
                        &mut transports,
                        &mut opening,
                        &mut hellos,
                    );
                    if let Ok((id, opened)) = joined {
                        let queued = opening
                            .direct_targets
                            .iter()
                            .position(|p| p.id == id)
                            .map(|i| opening.direct_targets.swap_remove(i).queued)
                            .unwrap_or_default();
                        match opened {
                            Ok(mut flow)
                                if same_ctx
                                    && flows.len() < MAX_FLOWS
                                    && policy.revalidate_flow(
                                        self,
                                        &flow.target,
                                        flow.announced.as_deref(),
                                        Some(flow.resolved_ip),
                                        &flow.fingerprint,
                                    ) =>
                            {
                                if self.flush_direct_queued(&socket, &policy, &flow, &queued).await {
                                    let next_idle = Instant::now() + policy.idle();
                                    flow.expires = next_idle;
                                    flows.push(flow);
                                    deadline = next_idle;
                                } else {
                                    flow.fail();
                                }
                            }
                            Ok(flow) => drop(flow),
                            Err(error) => tracing::debug!(%error, "UDP destination failed"),
                        }
                    }
                }
                Some(joined) = opening.dns_tasks.join_next(), if !opening.dns_tasks.is_empty() => {
                    let same_ctx = self.sync_policy(
                        &mut policy,
                        &mut flows,
                        &mut transports,
                        &mut opening,
                        &mut hellos,
                    );
                    if let Ok((id, resolved)) = joined {
                        let Some(pos) = opening.dns_pending.iter().position(|p| p.id == id) else {
                            continue;
                        };
                        let mut pending = opening.dns_pending.swap_remove(pos);
                        if !same_ctx {
                            continue;
                        }
                        match resolved {
                            Ok(resolved_named) => {
                                pending.resolved_named = resolved_named;
                                if let Some(t_pos) = transports.iter().position(|t| t.key == pending.key) {
                                    let tid = transports[t_pos].id;
                                    let ok = self
                                        .attach_and_flush_proxied(
                                            &socket,
                                            &policy,
                                            pending,
                                            &transports[t_pos],
                                            &mut flows,
                                            &mut deadline,
                                        )
                                        .await;
                                    if !ok {
                                        transports.remove(t_pos);
                                        drop_transport_flows(&mut flows, tid, false);
                                    }
                                } else {
                                    self.spawn_transport_open(&policy, &pending, deadline, &mut opening);
                                    opening.waiting_proxy.push(pending);
                                }
                            }
                            Err(error) => {
                                tracing::debug!(%error, "UDP node DNS failed");
                                Flow::record_open_error(
                                    self,
                                    &policy,
                                    pending.route,
                                    error.is::<Blocked>(),
                                );
                            }
                        }
                    }
                }
                Some(joined) = opening.transport_tasks.join_next(), if !opening.transport_tasks.is_empty() => {
                    let same_ctx = self.sync_policy(
                        &mut policy,
                        &mut flows,
                        &mut transports,
                        &mut opening,
                        &mut hellos,
                    );
                    if let Ok((key, opened)) = joined {
                        if let Some(pos) = opening.opening_transports.iter().position(|k| *k == key) {
                            opening.opening_transports.swap_remove(pos);
                        }
                        let mut waiting = Vec::new();
                        let mut i = 0;
                        while i < opening.waiting_proxy.len() {
                            if opening.waiting_proxy[i].key == key {
                                waiting.push(opening.waiting_proxy.remove(i));
                            } else {
                                i += 1;
                            }
                        }
                        if !same_ctx || waiting.is_empty() {
                            continue;
                        }
                        match opened {
                            Ok(transport) => {
                                let tid = transport.id;
                                let mut alive = true;
                                for pending in waiting {
                                    if !alive {
                                        Flow::record_open_error(self, &policy, pending.route, false);
                                        continue;
                                    }
                                    alive = self
                                        .attach_and_flush_proxied(
                                            &socket,
                                            &policy,
                                            pending,
                                            &transport,
                                            &mut flows,
                                            &mut deadline,
                                        )
                                        .await;
                                }
                                if alive
                                    && (flows.iter().any(|f| f.transport_id() == Some(tid))
                                        || opening.references_key(&transport.key))
                                {
                                    transports.push(transport);
                                } else if !alive {
                                    drop_transport_flows(&mut flows, tid, false);
                                }
                            }
                            Err(error) => {
                                tracing::debug!(%error, "UDP proxy transport failed");
                                let blocked = error.is::<Blocked>();
                                for pending in waiting {
                                    Flow::record_open_error(self, &policy, pending.route, blocked);
                                }
                            }
                        }
                    }
                }
                event = next_event(&mut flows, &mut transports, &mut reply) => {
                    match event {
                        ReplyEvent::FlowAborted { index } => {
                            if index < flows.len() {
                                flows.swap_remove(index);
                                prune_transports(&mut transports, &flows, &opening);
                            }
                        }
                        ReplyEvent::Direct { index, read } => {
                            // Keep a busy socket from starving later entries.
                            let mut flow = flows.remove(index);
                            match read {
                                Ok(Some(size)) => {
                                    let same_ctx = self.sync_policy(
                                        &mut policy,
                                        &mut flows,
                                        &mut transports,
                                        &mut opening,
                                        &mut hellos,
                                    );
                                    if same_ctx
                                        && policy.revalidate_flow(
                                            self,
                                            &flow.target,
                                            flow.announced.as_deref(),
                                            Some(flow.resolved_ip),
                                            &flow.fingerprint,
                                        )
                                    {
                                        match flow.respond_direct(&socket, self.client, &reply[..size]).await {
                                            Ok(delivered) => {
                                                if delivered {
                                                    let next_idle = Instant::now() + policy.idle();
                                                    flow.expires = next_idle;
                                                    deadline = next_idle;
                                                }
                                                flows.push(flow);
                                            }
                                            Err(error) => {
                                                tracing::debug!(%error, "UDP response failed");
                                                flow.fail();
                                            }
                                        }
                                    }
                                }
                                Ok(None) => (),
                                Err(err) if is_transient_udp_error(&err) => {
                                    tracing::debug!(%err, "ignoring transient direct UDP recv error");
                                    flows.push(flow);
                                }
                                Err(_) => flow.fail(),
                            }
                        }
                        ReplyEvent::Transport { id, read } => {
                            match read {
                                Ok(Some(size)) => {
                                    self.sync_policy(
                                        &mut policy,
                                        &mut flows,
                                        &mut transports,
                                        &mut opening,
                                        &mut hellos,
                                    );
                                    let Some(pos) = transports.iter().position(|t| t.id == id) else {
                                        continue;
                                    };
                                    // Rotate to prevent one busy transport from starving others.
                                    let transport = transports.remove(pos);
                                    let next_idle = Instant::now() + policy.idle();
                                    match transport
                                        .respond(
                                            &socket,
                                            self.client,
                                            &reply[..size],
                                            self,
                                            &policy,
                                            &mut flows,
                                            next_idle,
                                        )
                                        .await
                                    {
                                        Ok(delivered) => {
                                            if delivered {
                                                deadline = next_idle;
                                            }
                                            transports.push(transport);
                                        }
                                        Err(error) => {
                                            tracing::debug!(%error, "UDP proxied response failed");
                                            drop_transport_flows(&mut flows, id, true);
                                        }
                                    }
                                }
                                Ok(None) => {
                                    if let Some(pos) = transports.iter().position(|t| t.id == id) {
                                        transports.remove(pos);
                                    }
                                    drop_transport_flows(&mut flows, id, false);
                                }
                                Err(err) if is_transient_udp_error(&err) => {
                                    tracing::debug!(%err, "ignoring transient proxied UDP recv error");
                                    if let Some(pos) = transports.iter().position(|t| t.id == id) {
                                        let transport = transports.remove(pos);
                                        transports.push(transport);
                                    }
                                    if transient_udp_error_needs_backoff(&err) {
                                        tokio::time::sleep(ERROR_PAUSE).await;
                                    }
                                }
                                Err(_) => {
                                    if let Some(pos) = transports.iter().position(|t| t.id == id) {
                                        transports.remove(pos);
                                    }
                                    drop_transport_flows(&mut flows, id, true);
                                }
                            }
                        }
                    }
                }
                received = socket.recv_from(&mut incoming) => {
                    let (n, src) = match received {
                        Ok(pair) => pair,
                        Err(err) if is_transient_udp_error(&err) => {
                            tracing::debug!(%err, "ignoring transient inbound UDP error");
                            if transient_udp_error_needs_backoff(&err) {
                                tokio::time::sleep(ERROR_PAUSE).await;
                            }
                            continue;
                        }
                        Err(err) => return Err(err.into()),
                    };
                    if src.ip().to_canonical() != self.client.ip() || src.port() == 0
                        || (self.client.port() != 0 && src.port() != self.client.port()) {
                        continue;
                    }
                    let raw = &incoming[..n];
                    let Some(frame) = Datagram::parse(raw) else { continue };
                    self.client.set_port(src.port());
                    let now = Instant::now();
                    let before = flows.len();
                    flows.retain(|f| f.expires > now);
                    if flows.len() != before {
                        prune_transports(&mut transports, &flows, &opening);
                    }
                    self.sync_policy(
                        &mut policy,
                        &mut flows,
                        &mut transports,
                        &mut opening,
                        &mut hellos,
                    );
                    if let Some(index) = flows.iter().position(|f| f.target == frame.target) {
                        let cached = &flows[index];
                        if let Some(reason) = policy.dns_check(self, &frame, cached.proxied()) {
                            self.log_dns_block(&frame, reason);
                            self.reply_dns_refused(&socket, &frame).await;
                            policy.block(
                                self,
                                &frame.target,
                                None,
                                policy::guard_reason(reason),
                                0,
                                &cached.action,
                            );
                            continue;
                        }
                        let mut flow = flows.swap_remove(index);
                        let limit = deadline.min(Instant::now() + IO_TIMEOUT);
                        let send_res = if let Some(tid) = flow.transport_id() {
                            if let Some(t_pos) = transports.iter().position(|t| t.id == tid) {
                                let res = timeout_at(
                                    limit,
                                    transports[t_pos].send(&flow, raw, frame.payload),
                                )
                                .await;
                                if !matches!(res, Ok(Ok(()))) {
                                    transports.remove(t_pos);
                                    drop_transport_flows(&mut flows, tid, false);
                                }
                                res
                            } else {
                                Ok(Err(anyhow::anyhow!("shared UDP transport closed")))
                            }
                        } else {
                            timeout_at(limit, flow.send_direct(frame.payload)).await
                        };
                        match send_res {
                            Ok(Ok(())) => {
                                let next_idle = Instant::now() + policy.idle();
                                flow.expires = next_idle;
                                flows.push(flow);
                                deadline = next_idle;
                            }
                            Ok(Err(error)) => {
                                flow.fail();
                                tracing::debug!(%error, "UDP destination failed");
                            }
                            Err(_) => {
                                flow.fail();
                                tracing::debug!("UDP destination timed out");
                            }
                        }
                        continue;
                    }
                    if opening.queue_if_opening(&frame.target, raw) {
                        continue;
                    }
                    let waiting = hellos.iter().position(|h| h.target == frame.target);
                    let mut announced = None;
                    let mut raws = Vec::new();
                    if waiting.is_some() || policy.wants_host(self, &frame.target) {
                        let first = waiting.map(|at| hellos.swap_remove(at));
                        let until = first
                            .as_ref()
                            .map_or_else(|| Instant::now() + sniff::QUIC_WAIT, |h| h.until);
                        raws = first.map(|h| h.raws).unwrap_or_default();
                        raws.push(raw.to_vec());
                        match quic_host(&raws) {
                            Found::More
                                if raws.len() < QUEUED_PER_TARGET
                                    && flows.len() + opening.target_count() + hellos.len()
                                        < MAX_FLOWS =>
                            {
                                let target = frame.target.clone();
                                hellos.push(Hello { target, raws, until });
                                continue;
                            }
                            found => announced = found.host(),
                        }
                    }
                    if raws.is_empty() {
                        raws.push(raw.to_vec());
                    }
                    let in_use = flows.len() + opening.target_count() + hellos.len();
                    self.open(
                        &socket,
                        &policy,
                        raws,
                        announced.as_deref(),
                        in_use,
                        &mut deadline,
                        &mut flows,
                        &mut transports,
                        &mut opening,
                    )
                    .await;
                }
            }
        }
    }
}
