//! Local TCP/UDP port-forwarding workers reusing the TUN upstream dialer,
//! transparent stream pump, flow accounting, and cooperative abort signal.

use crate::transparent;
use crate::tun::upstream::{self, UdpReply, UpstreamTarget};
use crate::EngineContext;
use anyhow::{ensure, Context, Result};
use arc_swap::ArcSwap;
use ipnet::IpNet;
use parking_lot::Mutex;
use proxyfilter_core::issue::Issue;
use proxyfilter_core::telemetry::PortMeter;
use proxyfilter_core::{
    ConnectionRecord, ConnectionState, EngineMode, FlowQuery, MemLogCategory, MemLogLevel,
    NicMissingPolicy, PortForward, RuleAction, RuleSource, TransportProtocol, UpstreamRoute,
};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::{mpsc, watch, Notify};
use tokio::task::JoinSet;

const MAX_UDP_CLIENTS: usize = 4096;
/// How long a refused client stays refused before the rules are asked again, so
/// a blocked stream is not listed and logged once per datagram.
const REFUSED_FOR: Duration = Duration::from_secs(10);
const UDP_CHANNEL_CAPACITY: usize = 256;
/// Wait after a socket error that is not the peer's fault, so it cannot spin.
const ERROR_PAUSE: Duration = Duration::from_millis(50);

struct Gate {
    live: watch::Sender<bool>,
}

impl Gate {
    fn staged() -> Self {
        let (live, _) = watch::channel(false);
        Self { live }
    }

    fn activate(&self) {
        let _ = self.live.send_replace(true);
    }

    fn is_live(&self) -> bool {
        *self.live.borrow()
    }

    async fn wait(&self) {
        let mut rx = self.live.subscribe();
        let _ = rx.wait_for(|&live| live).await;
    }
}

struct ForwardState {
    config: PortForward,
    context: Arc<EngineContext>,
}

struct ListenerGuard {
    guard: Arc<crate::LoopGuard>,
    listen: SocketAddr,
}

impl ListenerGuard {
    fn register(guard: Arc<crate::LoopGuard>, listen: SocketAddr) -> Self {
        guard.register_listener(listen);
        Self { guard, listen }
    }
}

impl Drop for ListenerGuard {
    fn drop(&mut self) {
        self.guard.unregister_listener(self.listen);
    }
}

struct Shared {
    listen: SocketAddr,
    clients: Arc<Vec<IpNet>>,
    state: ArcSwap<ForwardState>,
    meter: Arc<PortMeter>,
    gate: Gate,
    reload: Notify,
    registration: Mutex<Option<ListenerGuard>>,
}

/// Runtime handle for one active `PortForward` entry.
pub struct PortForwardWorker {
    shared: Arc<Shared>,
    running: Arc<AtomicBool>,
    shutdown: watch::Sender<bool>,
    thread: Mutex<Option<JoinHandle<()>>>,
    listen: SocketAddr,
    /// Second handles of the listening sockets, for a successor on the same
    /// address: it cannot bind them again while this worker holds them.
    sockets: Mutex<Sockets>,
}

#[derive(Default)]
struct Sockets {
    tcp: Option<std::net::TcpListener>,
    udp: Option<std::net::UdpSocket>,
}

impl PortForwardWorker {
    /// Reserves the requested TCP and/or UDP sockets synchronously, then runs
    /// forwarding on a dedicated background runtime thread and opens admission
    /// immediately.
    pub fn start(
        forward: PortForward,
        ctx: Arc<EngineContext>,
        meter: Arc<PortMeter>,
    ) -> Result<Self> {
        let worker = Self::start_after(forward, ctx, meter, None)?;
        worker.activate();
        Ok(worker)
    }

    /// Like [`Self::start`], taking over the sockets `previous` already holds on
    /// the same address. The returned worker stays staged behind an admission
    /// gate until [`Self::activate`] is called, so it does not steal connections
    /// or datagrams from `previous` before the transaction commits.
    pub fn start_after(
        forward: PortForward,
        ctx: Arc<EngineContext>,
        meter: Arc<PortMeter>,
        previous: Option<&Self>,
    ) -> Result<Self> {
        let (listen, clients) = forward.binding()?;
        if let Some(nic_id) = &forward.listen_nic_id {
            verify_listen_interface(nic_id, listen.ip())?;
        }
        let clients = Arc::new(clients);
        let held = previous
            .filter(|old| old.listen == listen)
            .map(|old| old.sockets.lock());
        let tcp = if forward.protocol.accepts_tcp() {
            let sock = match held.as_ref().and_then(|s| s.tcp.as_ref()) {
                Some(open) => open.try_clone(),
                None => std::net::TcpListener::bind(listen),
            }
            .with_context(|| format!("无法监听 TCP 转发地址 {listen}"))?;
            sock.set_nonblocking(true)?;
            Some(sock)
        } else {
            None
        };
        let udp = if forward.protocol.accepts_udp() {
            let sock = match held.as_ref().and_then(|s| s.udp.as_ref()) {
                Some(open) => open.try_clone(),
                None => std::net::UdpSocket::bind(listen),
            }
            .with_context(|| format!("无法监听 UDP 转发地址 {listen}"))?;
            crate::udp_socket::configure_std_udp_socket(&sock);
            sock.set_nonblocking(true)?;
            Some(sock)
        } else {
            None
        };
        drop(held);
        let sockets = Sockets {
            tcp: tcp.as_ref().map(|s| s.try_clone()).transpose()?,
            udp: udp.as_ref().map(|s| s.try_clone()).transpose()?,
        };
        let running = Arc::new(AtomicBool::new(true));
        let (shutdown, rx) = watch::channel(false);
        let shared = Arc::new(Shared {
            listen,
            clients,
            state: ArcSwap::from_pointee(ForwardState {
                config: forward,
                context: ctx,
            }),
            meter,
            gate: Gate::staged(),
            reload: Notify::new(),
            registration: Mutex::new(None),
        });
        let shared_t = Arc::clone(&shared);
        let running_t = Arc::clone(&running);
        let thread = std::thread::Builder::new()
            .name(format!("pf-fwd-{}", listen.port()))
            .spawn(move || {
                let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    let mut reg = shared_t.registration.lock();
                    running_t.store(false, Ordering::Release);
                    reg.take();
                    return;
                };
                rt.block_on(serve(Arc::clone(&shared_t), tcp, udp, rx));
                {
                    let mut reg = shared_t.registration.lock();
                    running_t.store(false, Ordering::Release);
                    reg.take();
                }
                rt.shutdown_timeout(Duration::from_secs(1));
            })?;
        Ok(Self {
            shared,
            running,
            shutdown,
            thread: Mutex::new(Some(thread)),
            listen,
            sockets: Mutex::new(sockets),
        })
    }

    /// Opens admission and registers the listener address with `LoopGuard`
    /// after transaction commit and predecessor teardown. Idempotent.
    pub fn activate(&self) {
        let mut reg = self.shared.registration.lock();
        if *self.shutdown.borrow() || !self.running.load(Ordering::Acquire) {
            return;
        }
        if !self.shared.gate.is_live() {
            let guard = Arc::clone(&self.shared.state.load().context.loop_guard);
            *reg = Some(ListenerGuard::register(guard, self.listen));
            self.shared.gate.activate();
        }
    }

    pub fn running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    pub fn meter(&self) -> &Arc<PortMeter> {
        &self.shared.meter
    }

    /// Hot-replaces rule/proxy/NIC configuration and context atomically without
    /// rebinding the socket. If the underlying `LoopGuard` instance changed,
    /// registers on the new guard before releasing the old registration.
    pub fn replace(&self, forward: PortForward, ctx: Arc<EngineContext>) {
        let next_guard = Arc::clone(&ctx.loop_guard);
        let mut reg = self.shared.registration.lock();
        self.shared.state.store(Arc::new(ForwardState {
            config: forward,
            context: ctx,
        }));
        if let Some(current) = reg.as_ref() {
            if !Arc::ptr_eq(&current.guard, &next_guard) {
                let next = ListenerGuard::register(next_guard, self.listen);
                *reg = Some(next);
            }
        }
        drop(reg);
        self.shared.reload.notify_one();
    }

    /// Stops accepting new flows and joins the worker thread.
    pub fn stop(&self) {
        let _ = self.shutdown.send(true);
        if let Some(handle) = self.thread.lock().take() {
            let _ = handle.join();
        }
        self.shared.registration.lock().take();
        // Frees the address unless a successor holds its own handles.
        *self.sockets.lock() = Sockets::default();
    }
}

impl Drop for PortForwardWorker {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Verifies the requested listen adapter is up and owns `expected_ip`.
fn verify_listen_interface(nic_id: &str, expected_ip: IpAddr) -> Result<()> {
    let expected_ip = expected_ip.to_canonical();
    let interfaces = crate::try_list_system_interfaces().context(Issue::PortAdapter)?;
    ensure!(
        interfaces.iter().any(|nic| nic.is_up
            && nic.id == nic_id
            && nic
                .ipv4
                .iter()
                .chain(&nic.ipv6)
                .filter_map(|raw| raw.split('/').next()?.trim().parse::<IpAddr>().ok())
                .any(|ip| ip.to_canonical() == expected_ip)),
        Issue::PortAdapter
    );
    Ok(())
}

/// Returns `true` when `peer` is permitted for `listen` under `clients`.
pub(crate) fn client_allowed(listen: SocketAddr, clients: &[IpNet], peer: IpAddr) -> bool {
    let peer = peer.to_canonical();
    if listen.ip().to_canonical().is_loopback() {
        return peer.is_loopback();
    }
    clients.iter().any(|network| {
        network.contains(&peer)
            || match (network, peer) {
                (IpNet::V6(net6), IpAddr::V4(v4)) => {
                    net6.prefix_len() >= 96
                        && net6.addr().to_ipv4_mapped().is_some()
                        && net6.contains(&v4.to_ipv6_mapped())
                }
                _ => false,
            }
    })
}

async fn serve(
    shared: Arc<Shared>,
    tcp: Option<std::net::TcpListener>,
    udp: Option<std::net::UdpSocket>,
    mut stop: watch::Receiver<bool>,
) {
    if *stop.borrow_and_update() {
        return;
    }
    if !shared.gate.is_live() {
        tokio::select! {
            biased;
            _ = stop.changed() => return,
            _ = shared.gate.wait() => {}
        }
    }
    if *stop.borrow_and_update() {
        return;
    }
    let tcp_task = tcp
        .and_then(|std_l| TcpListener::from_std(std_l).ok())
        .map(|listener| {
            let shared = Arc::clone(&shared);
            let mut stop = stop.clone();
            tokio::spawn(async move {
                // Dropped with this task, which closes every relay on stop.
                let mut sessions = JoinSet::new();
                while !*stop.borrow_and_update() {
                    tokio::select! {
                        biased;
                        changed = stop.changed() => {
                            if changed.is_err() || *stop.borrow_and_update() {
                                break;
                            }
                        }
                        Some(_) = sessions.join_next(), if !sessions.is_empty() => {}
                        accepted = listener.accept() => {
                            let Ok((client, peer)) = accepted else {
                                // A reset connection or a full descriptor table
                                // passes; the listener must outlive it.
                                tokio::time::sleep(ERROR_PAUSE).await;
                                continue;
                            };
                            if !client_allowed(shared.listen, &shared.clients, peer.ip()) {
                                shared.meter.record_rejected();
                                transparent::reset(&client);
                                continue;
                            }
                            let _ = client.set_nodelay(true);
                            let state = shared.state.load_full();
                            let limit = crate::limits::flow_limit(&state.context);
                            if sessions.len() >= limit {
                                crate::limits::note_limit_reached(&state.context, "port-forward", limit);
                                transparent::reset(&client);
                                continue;
                            }
                            let m = Arc::clone(&shared.meter);
                            sessions.spawn(handle_tcp(client, peer, state, m));
                        }
                    }
                }
                sessions.shutdown().await;
            })
        });
    let udp_task = udp
        .and_then(|std_u| UdpSocket::from_std(std_u).ok())
        .map(|socket| {
            let shared = Arc::clone(&shared);
            let mut stop = stop.clone();
            tokio::spawn(async move {
                serve_udp(shared, Arc::new(socket), &mut stop).await;
            })
        });
    while !*stop.borrow_and_update() {
        if stop.changed().await.is_err() {
            break;
        }
    }
    if let Some(t) = tcp_task {
        let _ = t.await;
    }
    if let Some(u) = udp_task {
        let _ = u.await;
    }
}

fn target_placeholder(host: &str, port: u16) -> SocketAddr {
    let bare = proxyfilter_core::bare_ip_host(host);
    match bare.parse::<IpAddr>() {
        Ok(ip) => SocketAddr::new(ip.to_canonical(), port),
        Err(_) => SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port),
    }
}

fn decide_target(
    fwd: &PortForward,
    ctx: &Arc<EngineContext>,
    peer: SocketAddr,
    protocol: TransportProtocol,
    meter: &Arc<PortMeter>,
) -> Option<UpstreamTarget> {
    let bare_host = proxyfilter_core::bare_ip_host(&fwd.target_host).to_owned();
    let dst = target_placeholder(&bare_host, fwd.target_port);
    let dst_ip = (!dst.ip().is_unspecified()).then_some(dst.ip());
    let domain = dst_ip.is_none().then_some(bare_host.clone());
    let snapshot = ctx.rules.snapshot();
    let (action, rule_name, rule_source, eval_ns, mut via_nic, nic_missing_policy) =
        if fwd.follow_rules {
            let out = snapshot.evaluate(&FlowQuery {
                process_name: "port-forward",
                process_path: "",
                dst_domain: domain.as_deref(),
                dst_ip,
                dst_port: fwd.target_port,
                protocol,
            });
            (
                out.action,
                out.rule_name,
                out.rule_source,
                out.eval_ns,
                out.via_nic,
                out.nic_missing_policy,
            )
        } else if let Some(id) = &fwd.proxy_id {
            // A group or chain is resolved to what this flow dials.
            let (action, via_nic) = snapshot.pinned_target(id, protocol, true);
            (
                action,
                format!("forward:{}", fwd.name),
                RuleSource::User,
                0,
                via_nic,
                NicMissingPolicy::default(),
            )
        } else {
            (
                RuleAction::Direct,
                format!("forward:{}", fwd.name),
                RuleSource::User,
                0,
                None,
                NicMissingPolicy::default(),
            )
        };
    if let Some(nic) = &fwd.outbound_nic_id {
        via_nic = Some(nic.clone());
    }
    let node = match &action {
        RuleAction::Proxy(id) => snapshot.lookup_route_for(id, protocol),
        _ => None,
    };
    let nic = match &action {
        RuleAction::DirectNic(id) => Some(id.clone()),
        _ => via_nic.or_else(|| node.as_ref().and_then(|n| n.entry().bind_nic_id.clone())),
    };
    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let is_ipv6 = dst.ip().is_ipv6() || peer.is_ipv6();
    let record = ConnectionRecord {
        id: crate::mixed::next_connection_id(),
        timestamp_ms,
        pid: 0,
        process_name: format!("forward:{}", fwd.name),
        process_path: String::new(),
        protocol,
        is_ipv6,
        src_addr: peer.to_string(),
        dst_host: bare_host,
        dst_ip,
        dst_port: fwd.target_port,
        rule_name,
        rule_source,
        action_label: action.summary(),
        engine_used: EngineMode::MixedInbound,
        nic_name: nic.clone().unwrap_or_default(),
        up_bytes: 0,
        down_bytes: 0,
        rtt_ms: 0,
        lifetime_ms: 0,
        state: ConnectionState::Active,
        failure: None,
    };
    let flow = ctx
        .telemetry
        .begin_flow(
            record,
            eval_ns,
            &action,
            ctx.protection.load().handle_direct_connections,
        )
        .on_port(Some(meter));
    let missing_proxy = matches!(action, RuleAction::Proxy(_)) && node.is_none();
    if missing_proxy || matches!(action, RuleAction::Block | RuleAction::AdaptiveGroup { .. }) {
        if !flow.block() {
            return None;
        }
        ctx.telemetry.mem_logs().push(
            MemLogLevel::Warn,
            MemLogCategory::Bypass,
            "port-forward",
            format!(
                "Forward {} blocked -> {}:{}",
                fwd.name, fwd.target_host, fwd.target_port
            ),
        );
        return None;
    }
    let named = domain.is_some();
    Some(UpstreamTarget {
        ctx: Arc::clone(ctx),
        dst,
        domain,
        named,
        pid: 0,
        process_name: format!("forward:{}", fwd.name),
        process_path: String::new(),
        action,
        node,
        nic,
        nic_missing_policy,
        guard: ctx.loop_guard.socket_guard(false),
        flow,
    })
}

async fn handle_tcp(
    mut client: TcpStream,
    peer: SocketAddr,
    state: Arc<ForwardState>,
    meter: Arc<PortMeter>,
) {
    let fwd = &state.config;
    let ctx = &state.context;
    let Some(req) = decide_target(fwd, ctx, peer, TransportProtocol::Tcp, &meter) else {
        transparent::reset(&client);
        return;
    };
    let start = Instant::now();
    let upstream = tokio::select! {
        biased;
        _ = req.flow.aborted() => {
            req.flow.close();
            transparent::reset(&client);
            return;
        }
        res = upstream::connect_tcp(&req, req.dst) => match res {
            Ok(stream) => stream,
            Err(err) => {
                let proxied = matches!(req.action, RuleAction::Proxy(_));
                req.flow.fail_with(crate::failure::classify(&err, proxied));
                ctx.telemetry.mem_logs().push(
                    MemLogLevel::Error,
                    MemLogCategory::Error,
                    "port-forward",
                    format!("Forward {} TCP failed -> {}:{}: {err}", fwd.name, fwd.target_host, fwd.target_port),
                );
                transparent::reset(&client);
                return;
            }
        }
    };
    req.flow
        .set_rtt_ms(start.elapsed().as_millis().min(u32::MAX as u128) as u32);
    transparent::splice(&mut client, upstream, req.flow, None).await;
}

/// What the open and refused UDP sessions were decided under.
type Policy = (Arc<ForwardState>, u64);

async fn serve_udp(shared: Arc<Shared>, socket: Arc<UdpSocket>, stop: &mut watch::Receiver<bool>) {
    let mut sessions: HashMap<SocketAddr, (u64, mpsc::Sender<Vec<u8>>)> = HashMap::new();
    let mut tasks: JoinSet<(u64, SocketAddr)> = JoinSet::new();
    let mut next_session_id: u64 = 0;
    let mut refused: HashMap<SocketAddr, Instant> = HashMap::new();
    let mut policy: Option<Policy> = None;
    let mut buf = vec![0u8; 65_535];
    while !*stop.borrow_and_update() {
        let (n, peer) = tokio::select! {
            biased;
            changed = stop.changed() => {
                if changed.is_err() || *stop.borrow_and_update() {
                    break;
                }
                continue;
            }
            _ = shared.reload.notified() => {
                let state = shared.state.load_full();
                let version = state.context.rules.version();
                if !policy
                    .as_ref()
                    .is_some_and(|(s, v)| Arc::ptr_eq(s, &state) && *v == version)
                {
                    sessions.clear();
                    refused.clear();
                    tasks.shutdown().await;
                    policy = Some((state, version));
                }
                continue;
            }
            Some(joined) = tasks.join_next(), if !tasks.is_empty() => {
                if let Ok((done_id, done_peer)) = joined {
                    if sessions
                        .get(&done_peer)
                        .is_some_and(|(id, _)| *id == done_id)
                    {
                        sessions.remove(&done_peer);
                    }
                }
                continue;
            }
            recv = socket.recv_from(&mut buf) => match recv {
                Ok(pair) => pair,
                Err(err) if crate::udp_socket::is_transient_udp_error(&err) => {
                    let state = shared.state.load();
                    state.context.telemetry.mem_logs().push_sampled(
                        MemLogLevel::Warn,
                        MemLogCategory::Error,
                        "port-forward",
                        format!("UDP recv transient error on {}: {err}", shared.listen),
                    );
                    if crate::udp_socket::transient_udp_error_needs_backoff(&err) {
                        tokio::time::sleep(ERROR_PAUSE).await;
                    }
                    continue;
                }
                Err(err) => {
                    let state = shared.state.load();
                    state.context.telemetry.mem_logs().push_sampled(
                        MemLogLevel::Error,
                        MemLogCategory::Error,
                        "port-forward",
                        format!("UDP recv error on {}: {err}", shared.listen),
                    );
                    tokio::time::sleep(ERROR_PAUSE).await;
                    continue;
                }
            }
        };
        if !client_allowed(shared.listen, &shared.clients, peer.ip()) {
            shared.meter.record_rejected();
            continue;
        }
        let state = shared.state.load_full();
        let ctx = &state.context;
        let version = ctx.rules.version();
        // A client that never pauses would otherwise keep the old target and
        // the old rule for as long as it sends.
        if !policy
            .as_ref()
            .is_some_and(|(s, v)| Arc::ptr_eq(s, &state) && *v == version)
        {
            sessions.clear();
            refused.clear();
            tasks.shutdown().await;
            policy = Some((Arc::clone(&state), version));
        }
        let mut payload = buf[..n].to_vec();
        if let Some((_, tx)) = sessions.get(&peer) {
            match tx.try_send(payload) {
                Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => continue,
                Err(mpsc::error::TrySendError::Closed(returned)) => {
                    sessions.remove(&peer);
                    payload = returned;
                }
            }
        }
        if refused
            .get(&peer)
            .is_some_and(|at| at.elapsed() < REFUSED_FOR)
        {
            continue;
        }
        let limit = MAX_UDP_CLIENTS.min(crate::limits::flow_limit(ctx).max(1));
        if sessions.len().max(tasks.len()) >= limit {
            while let Some(joined) = tasks.try_join_next() {
                if let Ok((done_id, done_peer)) = joined {
                    if sessions
                        .get(&done_peer)
                        .is_some_and(|(id, _)| *id == done_id)
                    {
                        sessions.remove(&done_peer);
                    }
                }
            }
            sessions.retain(|_, (_, tx)| !tx.is_closed());
            if sessions.len().max(tasks.len()) >= limit {
                crate::limits::note_limit_reached(ctx, "port-forward", limit);
                continue;
            }
        }
        next_session_id = next_session_id.wrapping_add(1);
        match spawn_udp(
            &mut tasks,
            (next_session_id, peer),
            &socket,
            payload,
            &state,
            &shared.meter,
        ) {
            Some(tx) => {
                refused.remove(&peer);
                sessions.insert(peer, (next_session_id, tx));
            }
            None => {
                record_refused(&mut refused, peer, Instant::now());
            }
        }
    }
    sessions.clear();
    tasks.shutdown().await;
}

fn record_refused(refused: &mut HashMap<SocketAddr, Instant>, peer: SocketAddr, now: Instant) {
    if refused.len() >= MAX_UDP_CLIENTS && !refused.contains_key(&peer) {
        refused.retain(|_, at| now.saturating_duration_since(*at) < REFUSED_FOR);
        if refused.len() >= MAX_UDP_CLIENTS {
            if let Some(oldest) = refused.iter().min_by_key(|(_, at)| **at).map(|(k, _)| *k) {
                refused.remove(&oldest);
            }
        }
    }
    refused.insert(peer, now);
}

fn spawn_udp(
    tasks: &mut JoinSet<(u64, SocketAddr)>,
    (session_id, peer): (u64, SocketAddr),
    socket: &Arc<UdpSocket>,
    first: Vec<u8>,
    state: &ForwardState,
    meter: &Arc<PortMeter>,
) -> Option<mpsc::Sender<Vec<u8>>> {
    let fwd = &state.config;
    let ctx = &state.context;
    let req = decide_target(fwd, ctx, peer, TransportProtocol::Udp, meter)?;
    let proxied = matches!(req.action, RuleAction::Proxy(_));
    if proxied && !req.node.as_ref().is_some_and(UpstreamRoute::carries_udp) {
        if !req.flow.block() {
            return None;
        }
        ctx.telemetry.mem_logs().push(
            MemLogLevel::Warn,
            MemLogCategory::Bypass,
            "port-forward",
            format!(
                "Forward {} UDP rejected (requires SOCKS5/Shadowsocks UDP)",
                fwd.name
            ),
        );
        return None;
    }
    let idle = Duration::from_secs(ctx.dns_cfg.load().udp_session_timeout_secs.clamp(1, 86_400));
    let (tx, rx) = mpsc::channel::<Vec<u8>>(UDP_CHANNEL_CAPACITY);
    let (reply_tx, mut reply_rx) = mpsc::channel::<Vec<u8>>(UDP_CHANNEL_CAPACITY);
    let _ = tx.try_send(first);
    let sock = Arc::clone(socket);
    let log_ctx = Arc::clone(ctx);
    let fwd_name = fwd.name.clone();
    tasks.spawn(async move {
        let reply_pump = async move {
            while let Some(datagram) = reply_rx.recv().await {
                if let Err(err) = sock.send_to(&datagram, peer).await {
                    if crate::udp_socket::is_transient_udp_error(&err) {
                        log_ctx.telemetry.mem_logs().push_sampled(
                            MemLogLevel::Warn,
                            MemLogCategory::Error,
                            "port-forward",
                            format!(
                                "Forward {fwd_name} UDP reply transient error -> {peer}: {err}"
                            ),
                        );
                        continue;
                    }
                    log_ctx.telemetry.mem_logs().push_sampled(
                        MemLogLevel::Error,
                        MemLogCategory::Error,
                        "port-forward",
                        format!("Forward {fwd_name} UDP reply closed -> {peer}: {err}"),
                    );
                    break;
                }
            }
        };
        tokio::join!(
            upstream::run_udp(req, peer, idle, rx, UdpReply::Payload(reply_tx)),
            reply_pump,
        );
        (session_id, peer)
    });
    Some(tx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxyfilter_core::{PortForwardProtocol, TelemetryStore};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn test_ctx() -> Arc<EngineContext> {
        let rules = Arc::new(proxyfilter_core::RuleEngine::new(
            Vec::new(),
            Vec::new(),
            RuleAction::Direct,
        ));
        Arc::new(EngineContext {
            mixed_listen_addr: "127.0.0.1:0".into(),
            rules,
            telemetry: Arc::new(TelemetryStore::new()),
            loop_guard: Arc::new(crate::LoopGuard::default()),
            dns_cfg: Arc::new(ArcSwap::from_pointee(
                proxyfilter_core::DnsAndLeakConfig::default(),
            )),
            protection: Arc::new(ArcSwap::from_pointee(
                proxyfilter_core::AdvancedProtectionConfig::default(),
            )),
            port: None,
            tun_name: "test".into(),
            tun_mtu: 1500,
            tun_ipv6: false,
            stack: Default::default(),
        })
    }

    #[tokio::test]
    async fn forwards_tcp_and_udp_loopback_and_counts_bytes() {
        let echo_tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target_tcp = echo_tcp.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut s, _)) = echo_tcp.accept().await {
                let mut buf = [0u8; 64];
                if let Ok(n) = s.read(&mut buf).await {
                    let _ = s.write_all(&buf[..n]).await;
                }
            }
        });
        let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let fwd = PortForward {
            id: "f-tcp".into(),
            name: "tcp".into(),
            enabled: true,
            listen_addr: format!("127.0.0.1:{port}"),
            protocol: PortForwardProtocol::Tcp,
            target_host: target_tcp.ip().to_string(),
            target_port: target_tcp.port(),
            ..Default::default()
        };
        let ctx = test_ctx();
        let meter = Arc::new(PortMeter::default());
        let worker = PortForwardWorker::start(fwd, Arc::clone(&ctx), Arc::clone(&meter)).unwrap();
        let mut client = TcpStream::connect(format!("127.0.0.1:{port}"))
            .await
            .unwrap();
        client.write_all(b"ping").await.unwrap();
        let mut reply = [0u8; 4];
        client.read_exact(&mut reply).await.unwrap();
        assert_eq!(&reply, b"ping");
        worker.stop();
        assert_eq!(meter.totals().up_bytes, 4);
        assert_eq!(meter.totals().down_bytes, 4);
        assert_eq!(meter.totals().total_tcp, 1);
        assert_eq!(meter.totals().total_udp, 0);

        let echo_udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let target_udp = echo_udp.local_addr().unwrap();
        tokio::spawn(async move {
            let mut buf = [0u8; 64];
            if let Ok((n, from)) = echo_udp.recv_from(&mut buf).await {
                let _ = echo_udp.send_to(&buf[..n], from).await;
            }
        });
        let uprobe = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let uport = uprobe.local_addr().unwrap().port();
        drop(uprobe);
        let ufwd = PortForward {
            id: "f-udp".into(),
            name: "udp".into(),
            enabled: true,
            listen_addr: format!("127.0.0.1:{uport}"),
            protocol: PortForwardProtocol::Udp,
            target_host: target_udp.ip().to_string(),
            target_port: target_udp.port(),
            ..Default::default()
        };
        let umeter = Arc::new(PortMeter::default());
        let uworker = PortForwardWorker::start(ufwd, ctx, Arc::clone(&umeter)).unwrap();
        let uclient = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        uclient
            .send_to(b"hello", format!("127.0.0.1:{uport}"))
            .await
            .unwrap();
        let mut ubuf = [0u8; 16];
        let (n, _) = tokio::time::timeout(Duration::from_secs(2), uclient.recv_from(&mut ubuf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&ubuf[..n], b"hello");
        uworker.stop();
        assert_eq!(umeter.totals().total_udp, 1);
        assert_eq!(umeter.totals().total_tcp, 0);
        assert_eq!(umeter.totals().up_bytes, 5);
        assert_eq!(umeter.totals().down_bytes, 5);
    }

    /// A loopback UDP server that answers every datagram with `tag`.
    async fn udp_answering(tag: &'static [u8]) -> SocketAddr {
        let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let at = server.local_addr().unwrap();
        tokio::spawn(async move {
            let mut buf = [0u8; 64];
            while let Ok((_, from)) = server.recv_from(&mut buf).await {
                let _ = server.send_to(tag, from).await;
            }
        });
        at
    }

    async fn answer_to(client: &UdpSocket, port: u16) -> Vec<u8> {
        client
            .send_to(b"ask", format!("127.0.0.1:{port}"))
            .await
            .unwrap();
        let mut buf = [0u8; 16];
        let (n, _) = tokio::time::timeout(Duration::from_secs(2), client.recv_from(&mut buf))
            .await
            .expect("an answer")
            .unwrap();
        buf[..n].to_vec()
    }

    /// A loopback port that was free a moment ago for both protocols.
    fn free_port() -> u16 {
        loop {
            let tcp = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = tcp.local_addr().unwrap().port();
            if std::net::UdpSocket::bind(("127.0.0.1", port)).is_ok() {
                return port;
            }
        }
    }

    fn udp_forward(port: u16, target: SocketAddr) -> PortForward {
        PortForward {
            id: "f".into(),
            name: "f".into(),
            enabled: true,
            listen_addr: format!("127.0.0.1:{port}"),
            protocol: PortForwardProtocol::Udp,
            target_host: target.ip().to_string(),
            target_port: target.port(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn a_client_that_keeps_sending_moves_to_the_new_target() {
        let (one, two) = (udp_answering(b"one").await, udp_answering(b"two").await);
        let port = free_port();
        let ctx = test_ctx();
        let worker =
            PortForwardWorker::start(udp_forward(port, one), Arc::clone(&ctx), Arc::default())
                .unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        assert_eq!(answer_to(&client, port).await, b"one");
        worker.replace(udp_forward(port, two), ctx);
        assert_eq!(answer_to(&client, port).await, b"two");
        worker.stop();
    }

    #[tokio::test]
    async fn a_blocked_udp_client_is_listed_once_not_per_datagram() {
        let port = free_port();
        let mut fwd = udp_forward(port, "127.0.0.1:9".parse().unwrap());
        fwd.follow_rules = true;
        let base = test_ctx();
        let ctx = Arc::new(EngineContext {
            rules: Arc::new(proxyfilter_core::RuleEngine::new(
                Vec::new(),
                Vec::new(),
                RuleAction::Block,
            )),
            ..(*base).clone()
        });
        let meter = Arc::new(PortMeter::default());
        let worker = PortForwardWorker::start(fwd, ctx, Arc::clone(&meter)).unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        for _ in 0..5 {
            client
                .send_to(b"x", format!("127.0.0.1:{port}"))
                .await
                .unwrap();
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        worker.stop();
        assert_eq!(meter.totals().total_udp, 1);
    }

    #[tokio::test]
    async fn a_successor_takes_over_an_address_that_is_still_open() {
        // The target needs a TCP side too: without one the relay resets the
        // client, and on a busy machine that reset beats connect() back.
        // Windows keeps some ranges from TCP alone, so such a port is passed over.
        let mut target = None;
        for _ in 0..16 {
            let server = udp_answering(b"udp").await;
            if let Ok(tcp) = std::net::TcpListener::bind(server) {
                target = Some((server, tcp));
                break;
            }
        }
        let (server, _tcp_target) = target.expect("a port free for both UDP and TCP");
        let port = free_port();
        let ctx = test_ctx();
        let mut tcp_only = udp_forward(port, server);
        tcp_only.protocol = PortForwardProtocol::Tcp;
        let mut both = tcp_only.clone();
        both.protocol = PortForwardProtocol::Both;
        let first = PortForwardWorker::start(tcp_only, Arc::clone(&ctx), Arc::default()).unwrap();
        let second =
            PortForwardWorker::start_after(both, Arc::clone(&ctx), Arc::default(), Some(&first))
                .unwrap();
        first.stop();
        second.activate();
        assert!(ctx.loop_guard.targets_listener("127.0.0.1", port));
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        assert_eq!(answer_to(&client, port).await, b"udp");
        assert!(TcpStream::connect(("127.0.0.1", port)).await.is_ok());
        second.stop();
        assert!(!ctx.loop_guard.targets_listener("127.0.0.1", port));
        assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_ok());
    }

    #[test]
    fn client_allowlist_enforces_loopback_and_cidr_strictly() {
        let lb: SocketAddr = "127.0.0.1:9000".parse().unwrap();
        assert!(client_allowed(lb, &[], "127.0.0.1".parse().unwrap()));
        assert!(!client_allowed(lb, &[], "192.168.1.5".parse().unwrap()));
        let lan: SocketAddr = "192.168.1.10:9000".parse().unwrap();
        let list = vec!["192.168.1.0/24".parse::<IpNet>().unwrap()];
        assert!(client_allowed(lan, &list, "192.168.1.42".parse().unwrap()));
        assert!(client_allowed(
            lan,
            &list,
            "::ffff:192.168.1.42".parse().unwrap()
        ));
        assert!(!client_allowed(lan, &list, "192.168.2.1".parse().unwrap()));
        assert!(!client_allowed(lan, &list, "127.0.0.1".parse().unwrap()));
    }

    #[test]
    fn decide_target_propagates_active_loop_guard() {
        use crate::tun::device::OutboundGuard;
        let ctx = test_ctx();
        let active_guard = OutboundGuard::FwMark(0x4242);
        let _capture = ctx.loop_guard.capture(active_guard);
        let fwd = PortForward {
            id: "f-guard".into(),
            name: "guard".into(),
            enabled: true,
            listen_addr: "127.0.0.1:19000".into(),
            protocol: PortForwardProtocol::Udp,
            target_host: "203.0.113.10".into(),
            target_port: 19132,
            ..Default::default()
        };
        let meter = Arc::new(PortMeter::default());
        let peer: SocketAddr = "127.0.0.1:50000".parse().unwrap();
        let target = decide_target(&fwd, &ctx, peer, TransportProtocol::Udp, &meter).unwrap();
        assert_eq!(target.guard, active_guard);
        const {
            assert!(UDP_CHANNEL_CAPACITY >= 256);
        }
    }

    #[tokio::test]
    async fn udp_reply_channel_accepts_large_burst_without_dropping() {
        let echo_udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let target_udp = echo_udp.local_addr().unwrap();
        tokio::spawn(async move {
            let mut buf = [0u8; 64];
            while let Ok((n, from)) = echo_udp.recv_from(&mut buf).await {
                let _ = echo_udp.send_to(&buf[..n], from).await;
            }
        });
        let uprobe = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let uport = uprobe.local_addr().unwrap().port();
        drop(uprobe);
        let ufwd = PortForward {
            id: "f-burst".into(),
            name: "burst".into(),
            enabled: true,
            listen_addr: format!("127.0.0.1:{uport}"),
            protocol: PortForwardProtocol::Udp,
            target_host: target_udp.ip().to_string(),
            target_port: target_udp.port(),
            ..Default::default()
        };
        let ctx = test_ctx();
        let meter = Arc::new(PortMeter::default());
        let worker = PortForwardWorker::start(ufwd, ctx, meter).unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        crate::udp_socket::configure_udp_socket(&client);
        let dest = format!("127.0.0.1:{uport}");
        const COUNT: usize = 64;
        for i in 0..COUNT {
            client
                .send_to(&(i as u32).to_be_bytes(), &dest)
                .await
                .unwrap();
        }
        let mut seen = 0usize;
        let mut buf = [0u8; 16];
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while seen < COUNT && tokio::time::Instant::now() < deadline {
            if let Ok(Ok((n, _))) =
                tokio::time::timeout(Duration::from_millis(500), client.recv_from(&mut buf)).await
            {
                if n == 4 {
                    seen += 1;
                }
            }
        }
        worker.stop();
        assert_eq!(seen, COUNT);
    }

    #[test]
    fn record_refused_retains_unexpired_and_evicts_oldest_when_full() {
        let now = Instant::now();
        let fresh = now - Duration::from_secs(1);
        let oldest_time = now - Duration::from_secs(2);
        let mut refused = HashMap::new();
        for i in 0..MAX_UDP_CLIENTS {
            let ip = Ipv4Addr::from(0x0a00_0000 + i as u32);
            let at = if i == 0 { oldest_time } else { fresh };
            refused.insert(SocketAddr::new(IpAddr::V4(ip), 5000), at);
        }
        let oldest_peer: SocketAddr = "10.0.0.0:5000".parse().unwrap();
        let newcomer: SocketAddr = "10.9.9.9:5000".parse().unwrap();
        record_refused(&mut refused, newcomer, now);
        assert_eq!(refused.len(), MAX_UDP_CLIENTS);
        assert!(!refused.contains_key(&oldest_peer));
        assert!(refused.contains_key(&newcomer));

        // When an expired entry exists, retain clears it instead of evicting fresh entries.
        let expired_peer: SocketAddr = "10.0.0.1:5000".parse().unwrap();
        refused.insert(expired_peer, now - REFUSED_FOR - Duration::from_secs(1));
        let another: SocketAddr = "10.9.9.10:5000".parse().unwrap();
        record_refused(&mut refused, another, now);
        assert!(!refused.contains_key(&expired_peer));
        assert!(refused.contains_key(&another));
        assert!(refused.contains_key(&newcomer));
    }

    #[tokio::test]
    async fn direct_domain_udp_forward_sets_named_and_resolves_target() {
        let target = udp_answering(b"domain-ok").await;
        let port = free_port();
        let ctx = test_ctx();
        let fwd = PortForward {
            id: "f-dom".into(),
            name: "dom".into(),
            enabled: true,
            listen_addr: format!("127.0.0.1:{port}"),
            protocol: PortForwardProtocol::Udp,
            target_host: "localhost".into(),
            target_port: target.port(),
            ..Default::default()
        };
        let meter = Arc::new(PortMeter::default());
        let peer: SocketAddr = "127.0.0.1:50001".parse().unwrap();
        let decided = decide_target(&fwd, &ctx, peer, TransportProtocol::Udp, &meter).unwrap();
        assert!(decided.named);
        assert_eq!(decided.domain.as_deref(), Some("localhost"));
        assert!(decided.dst.ip().is_unspecified());
        drop(decided);

        let ip_fwd = udp_forward(port, target);
        let ip_decided =
            decide_target(&ip_fwd, &ctx, peer, TransportProtocol::Udp, &meter).unwrap();
        assert!(!ip_decided.named);
        assert!(ip_decided.domain.is_none());
        drop(ip_decided);

        let worker = PortForwardWorker::start(fwd, ctx, meter).unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        assert_eq!(answer_to(&client, port).await, b"domain-ok");
        worker.stop();
    }

    #[tokio::test]
    async fn staged_successor_waits_for_activate_and_migrates_loop_guard_on_replace() {
        let (one, two) = (udp_answering(b"one").await, udp_answering(b"two").await);
        let port = free_port();
        let ctx1 = test_ctx();
        let first =
            PortForwardWorker::start(udp_forward(port, one), Arc::clone(&ctx1), Arc::default())
                .unwrap();
        assert!(ctx1.loop_guard.targets_listener("127.0.0.1", port));

        // Staged successor must not steal UDP datagrams while predecessor is live.
        let staged = PortForwardWorker::start_after(
            udp_forward(port, two),
            Arc::clone(&ctx1),
            Arc::default(),
            Some(&first),
        )
        .unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        for _ in 0..8 {
            assert_eq!(answer_to(&client, port).await, b"one");
        }
        // Rolling back a staged successor keeps the predecessor's LoopGuard entry intact.
        staged.stop();
        assert!(ctx1.loop_guard.targets_listener("127.0.0.1", port));
        assert_eq!(answer_to(&client, port).await, b"one");

        // Migrating EngineContext to a new LoopGuard registers on the new guard and
        // unregisters from the old one.
        let ctx2 = test_ctx();
        assert!(!ctx2.loop_guard.targets_listener("127.0.0.1", port));
        first.replace(udp_forward(port, two), Arc::clone(&ctx2));
        assert!(ctx2.loop_guard.targets_listener("127.0.0.1", port));
        assert!(!ctx1.loop_guard.targets_listener("127.0.0.1", port));
        assert_eq!(answer_to(&client, port).await, b"two");

        first.stop();
        assert!(!ctx2.loop_guard.targets_listener("127.0.0.1", port));
    }
}
