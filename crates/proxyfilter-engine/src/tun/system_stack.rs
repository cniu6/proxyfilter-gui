//! Windows System Stack TCP data plane over Wintun.
//!
//! Instead of terminating TCP inside user-space `smoltcp`, Leg 1 rewrites each
//! outbound TCP packet directly inside Wintun's TX/RX buffers to a local
//! `TcpListener` bound on `tun_ip:relay_port`, using a synthetic peer address
//! inside the TUN subnet so the Windows kernel routes replies straight back
//! into Wintun with full auto-tuned RWIN, CUBIC, and SACK.
//!
//! UDP datagrams continue to reuse the shared policy/DNS/QUIC helpers in
//! [`super::stack`].

use super::device::{OutboundGuard, TunConfig, TunDevice, Waker};
use super::fragments::{self, Reassembler};
use super::nat_table::{
    peer_ipv4, peer_ipv6, rewrite_tcp_leg1, rewrite_tcp_leg2, NatSlot, SharedNatMap, SystemNatTable,
};
use super::stack::{
    build_port_unreachable, build_tcp_reset, decide_tcp, hello_cut_short, is_valid_tcp_syn,
    known_only_by_address, parse_ip_packet, start_udp_flow, FlowKey, OwnerAnswer, TcpRoute,
    UdpOutcome, UdpSessionEntry, PENDING_PACKETS, UDP_REFUSED_FOR,
};
use super::upstream;
use crate::transparent;
use crate::wfp::windows_wfp::WfpSession;
use crate::windivert_engine::nat::inspect_packet;
use crate::{EngineContext, LoopGuard};
use anyhow::{Context, Result};
use arc_swap::ArcSwap;
use proxyfilter_core::issue::Issue;
use proxyfilter_core::{
    is_multicast_or_link_local, AdvancedProtectionConfig, CompiledRuleSnapshot, DnsAndLeakConfig,
    MemLogCategory, MemLogLevel, RuleAction, TransportProtocol,
};
use std::collections::HashMap;
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener as StdTcpListener};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};

const BIND_RETRIES: usize = 10;
const BIND_RETRY_DELAY: Duration = Duration::from_millis(50);
const NAT_PRUNE_INTERVAL: Duration = Duration::from_secs(2);
const NAT_CLOSE_GRACE: Duration = Duration::from_secs(10);
/// Time for a rewritten handshake to reach the local listener.
const NAT_ACCEPT_LIMIT: Duration = Duration::from_secs(60);
const MAX_PACKETS_PER_TURN: usize = 256;

struct ListenerGuard {
    registered: Vec<SocketAddr>,
    loop_guard: Arc<LoopGuard>,
}

impl Drop for ListenerGuard {
    fn drop(&mut self) {
        for addr in self.registered.drain(..) {
            self.loop_guard.unregister_listener(addr);
        }
    }
}

/// Local kernel TCP relay sockets and WFP permit backing the System Stack.
pub(super) struct SystemTcpRelay {
    tcp4: StdTcpListener,
    tcp6: Option<StdTcpListener>,
    peer_v4: Ipv4Addr,
    peer_v6: Option<Ipv6Addr>,
    _listeners: ListenerGuard,
    _admit: WfpSession,
}

fn bind_with_retry(addr: SocketAddr) -> Result<StdTcpListener> {
    let mut last_err = None;
    for attempt in 0..BIND_RETRIES {
        match StdTcpListener::bind(addr) {
            Ok(listener) => {
                listener.set_nonblocking(true)?;
                return Ok(listener);
            }
            Err(err) if err.kind() == ErrorKind::AddrNotAvailable && attempt + 1 < BIND_RETRIES => {
                last_err = Some(err);
                std::thread::sleep(BIND_RETRY_DELAY);
            }
            Err(err) => return Err(err).with_context(|| format!("绑定系统协议栈监听 {addr} 失败")),
        }
    }
    Err(last_err.unwrap_or_else(|| ErrorKind::AddrNotAvailable.into()))
        .with_context(|| format!("绑定系统协议栈监听 {addr} 超时"))
}

impl SystemTcpRelay {
    /// Bind the loopback-free relay listeners on the Wintun adapter addresses
    /// and permit inbound delivery through a dedicated dynamic WFP sublayer.
    pub(super) fn bind(cfg: &TunConfig, loop_guard: Arc<LoopGuard>) -> Result<Self> {
        let tcp4 = bind_with_retry(SocketAddr::from((cfg.ipv4_addr, 0)))?;
        let addr4 = tcp4.local_addr()?;
        let mut ports = vec![addr4.port()];
        let mut registered = vec![addr4];

        let (tcp6, peer_v6) = if cfg.ipv6_enabled {
            let listener = bind_with_retry(SocketAddr::from((cfg.ipv6_addr, 0)))?;
            let addr6 = listener.local_addr()?;
            ports.push(addr6.port());
            registered.push(addr6);
            (Some(listener), Some(peer_ipv6(cfg.ipv6_addr)))
        } else {
            (None, None)
        };

        // Admit relay ports before Windows Firewall drops rewritten inbound packets.
        let admit =
            WfpSession::admit_relay_ports(&ports).context("为系统协议栈安装 WFP 放行规则失败")?;

        for &addr in &registered {
            loop_guard.register_listener(addr);
        }

        Ok(Self {
            tcp4,
            tcp6,
            peer_v4: peer_ipv4(cfg.ipv4_addr),
            peer_v6,
            _listeners: ListenerGuard {
                registered,
                loop_guard,
            },
            _admit: admit,
        })
    }
}

struct SlotCloser {
    slot: Arc<NatSlot>,
    epoch: Instant,
}

impl Drop for SlotCloser {
    fn drop(&mut self) {
        self.slot.mark_closed(self.epoch);
    }
}

struct SystemUdpState {
    sessions: HashMap<FlowKey, UdpSessionEntry>,
    pending: HashMap<FlowKey, Vec<Vec<u8>>>,
    half_hello: HashMap<FlowKey, (Option<crate::process::RunningProcessInfo>, Instant)>,
    refused: HashMap<FlowKey, Instant>,
    policy: Option<(
        Arc<CompiledRuleSnapshot>,
        Arc<AdvancedProtectionConfig>,
        Arc<DnsAndLeakConfig>,
    )>,
    reply_tx: mpsc::Sender<Vec<u8>>,
    reply_rx: mpsc::Receiver<Vec<u8>>,
    owners_tx: std::sync::mpsc::Sender<OwnerAnswer>,
    owners_rx: std::sync::mpsc::Receiver<OwnerAnswer>,
    next_fragment_id: u32,
}

impl SystemUdpState {
    fn new() -> Self {
        let (reply_tx, reply_rx) = mpsc::channel(256);
        let (owners_tx, owners_rx) = std::sync::mpsc::channel();
        Self {
            sessions: HashMap::new(),
            pending: HashMap::new(),
            half_hello: HashMap::new(),
            refused: HashMap::new(),
            policy: None,
            reply_tx,
            reply_rx,
            owners_tx,
            owners_rx,
            next_fragment_id: 0,
        }
    }

    fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    fn refresh_policy(&mut self, ctx: &EngineContext) -> Arc<DnsAndLeakConfig> {
        let rules = ctx.rules.snapshot();
        let protection = ctx.protection.load_full();
        let dns_cfg = ctx.dns_cfg.load_full();
        let current = self.policy.as_ref().is_some_and(|(r, p, d)| {
            Arc::ptr_eq(r, &rules) && Arc::ptr_eq(p, &protection) && Arc::ptr_eq(d, &dns_cfg)
        });
        if !current {
            self.sessions.clear();
            self.refused.clear();
            self.policy = Some((rules, protection, Arc::clone(&dns_cfg)));
        }
        dns_cfg
    }

    fn take_owners(
        &mut self,
        ctx: &Arc<EngineContext>,
        rt: &tokio::runtime::Handle,
        guard: OutboundGuard,
        wake: &Waker,
        device: &dyn TunDevice,
    ) -> usize {
        let mut done = 0;
        while let Ok((_proto, key, owner)) = self.owners_rx.try_recv() {
            done += 1;
            if let Some(payloads) = self.pending.remove(&key) {
                if hello_cut_short(ctx, key.1, owner.as_ref(), &payloads) {
                    self.pending.insert(key, payloads);
                    self.half_hello
                        .insert(key, (owner, Instant::now() + crate::sniff::QUIC_WAIT));
                } else {
                    self.open(key, owner, payloads, ctx, rt, guard, wake, device);
                }
            }
        }
        done
    }

    fn take_hellos(
        &mut self,
        ctx: &Arc<EngineContext>,
        rt: &tokio::runtime::Handle,
        guard: OutboundGuard,
        wake: &Waker,
        device: &dyn TunDevice,
    ) {
        let now = Instant::now();
        let ready: Vec<FlowKey> = self
            .half_hello
            .iter()
            .filter(|(key, (_, until))| {
                now >= *until
                    || self
                        .pending
                        .get(*key)
                        .is_none_or(|p| crate::sniff::quic_host(p) != crate::sniff::Found::More)
            })
            .map(|(key, _)| *key)
            .collect();
        for key in ready {
            let owner = self.half_hello.remove(&key).and_then(|(owner, _)| owner);
            if let Some(payloads) = self.pending.remove(&key) {
                self.open(key, owner, payloads, ctx, rt, guard, wake, device);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_datagram(
        &mut self,
        src: SocketAddr,
        dst: SocketAddr,
        payload: Vec<u8>,
        dns_cfg: &DnsAndLeakConfig,
        ctx: &Arc<EngineContext>,
        wake: &Waker,
        device: &dyn TunDevice,
    ) {
        let key = (src, dst);
        let payload = if let Some(existing) = self.sessions.get_mut(&key) {
            existing.last_active = Instant::now();
            match existing.tx.try_send(payload) {
                Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => return,
                Err(mpsc::error::TrySendError::Closed(pkt)) => {
                    self.sessions.remove(&key);
                    pkt
                }
            }
        } else {
            payload
        };
        if let Some(waiting) = self.pending.get_mut(&key) {
            if waiting.len() < PENDING_PACKETS {
                waiting.push(payload);
            }
            return;
        }
        if self
            .refused
            .get(&key)
            .is_some_and(|at| at.elapsed() < UDP_REFUSED_FOR)
        {
            if let Some(reply) = build_port_unreachable(src, dst, &payload) {
                let _ = device.send(&reply);
            }
            return;
        }
        let limit = crate::limits::tun_udp_limit(ctx);
        if self.sessions.len() + self.pending.len() >= limit {
            crate::limits::note_limit_reached(ctx, "TUN", limit);
            return;
        }
        if dns_cfg.bypass_lan_multicast && is_multicast_or_link_local(dst.ip()) {
            return;
        }
        self.pending.insert(key, vec![payload]);
        let tx = self.owners_tx.clone();
        let wake = Arc::clone(wake);
        crate::process::resolver::resolve_with((TransportProtocol::Udp, src, dst), move |owner| {
            let _ = tx.send((TransportProtocol::Udp, key, owner));
            wake();
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn open(
        &mut self,
        key: FlowKey,
        owner: Option<crate::process::RunningProcessInfo>,
        payloads: Vec<Vec<u8>>,
        ctx: &Arc<EngineContext>,
        rt: &tokio::runtime::Handle,
        guard: OutboundGuard,
        wake: &Waker,
        device: &dyn TunDevice,
    ) {
        match start_udp_flow(
            key,
            owner,
            payloads.clone(),
            ctx,
            rt,
            guard,
            &self.reply_tx,
            wake,
        ) {
            UdpOutcome::Started(entry) => {
                self.sessions.insert(key, entry);
            }
            UdpOutcome::Refused { send_unreachable } => {
                self.refused.insert(key, Instant::now());
                if send_unreachable {
                    if let Some(first) = payloads.first() {
                        if let Some(reply) = build_port_unreachable(key.0, key.1, first) {
                            let _ = device.send(&reply);
                        }
                    }
                }
            }
        }
    }

    fn flush_and_reap(&mut self, device: &dyn TunDevice) {
        let mtu = device.mtu();
        while let Ok(pkt) = self.reply_rx.try_recv() {
            if let Some(reply) = parse_ip_packet(&pkt) {
                if let Some(session) = self.sessions.get_mut(&(reply.dst, reply.src)) {
                    session.last_active = Instant::now();
                }
            }
            self.next_fragment_id = self.next_fragment_id.wrapping_add(1);
            for part in fragments::split(pkt, mtu, self.next_fragment_id) {
                let _ = device.send(&part);
            }
        }
        self.sessions
            .retain(|_, s| !s.tx.is_closed() && s.last_active.elapsed() < s.idle_timeout);
        self.refused.retain(|_, at| at.elapsed() < UDP_REFUSED_FOR);
    }
}

#[inline]
fn is_ipv4_fragment(pkt: &[u8]) -> bool {
    pkt.len() >= 20 && (pkt[0] >> 4) == 4 && (u16::from_be_bytes([pkt[6], pkt[7]]) & 0x3FFF) != 0
}

fn send_rewritten_leg1(
    device: &dyn TunDevice,
    pkt: &[u8],
    peer_ip: IpAddr,
    tun_ip: IpAddr,
    nat_port: u16,
    relay_port: u16,
) {
    let _ = device.send_with(pkt.len(), &mut |dst| {
        dst.copy_from_slice(pkt);
        let _ = rewrite_tcp_leg1(dst, peer_ip, tun_ip, nat_port, relay_port);
    });
}

fn send_rewritten_leg2(
    device: &dyn TunDevice,
    pkt: &[u8],
    orig_dst: SocketAddr,
    orig_src: SocketAddr,
) {
    let _ = device.send_with(pkt.len(), &mut |dst| {
        dst.copy_from_slice(pkt);
        let _ = rewrite_tcp_leg2(dst, orig_dst, orig_src.ip(), orig_src.port());
    });
}

#[allow(clippy::too_many_arguments)]
fn handle_packet(
    pkt: &[u8],
    cfg: &TunConfig,
    relay_port_v4: u16,
    relay_port_v6: Option<u16>,
    peer_v4: Ipv4Addr,
    peer_v6: Option<Ipv6Addr>,
    nat: &mut SystemNatTable,
    udp: &mut SystemUdpState,
    dns_cfg: &DnsAndLeakConfig,
    ctx: &Arc<EngineContext>,
    wake: &Waker,
    device: &dyn TunDevice,
) {
    let Some(meta) = inspect_packet(pkt) else {
        return;
    };
    if meta.is_ipv6 && !cfg.ipv6_enabled {
        return;
    }
    let dst_ip = meta.dst.ip().to_canonical();
    if dst_ip.is_multicast() || dst_ip.is_unspecified() {
        return;
    }

    match meta.proto {
        6 => {
            let (tun_ip, peer_ip, relay_port) = if meta.is_ipv6 {
                let (Some(peer), Some(port)) = (peer_v6, relay_port_v6) else {
                    return;
                };
                (IpAddr::V6(cfg.ipv6_addr), IpAddr::V6(peer), port)
            } else {
                (
                    IpAddr::V4(cfg.ipv4_addr),
                    IpAddr::V4(peer_v4),
                    relay_port_v4,
                )
            };

            // Leg 2: reply emitted by our local TCP relay listener back toward peer_ip.
            if meta.src.ip() == tun_ip && meta.src.port() == relay_port && meta.dst.ip() == peer_ip
            {
                if let Some(slot) = nat.lookup_rev(meta.is_ipv6, meta.dst.port()) {
                    let orig_dst = slot.orig_dst;
                    let orig_src = slot.orig_src;
                    send_rewritten_leg2(device, pkt, orig_dst, orig_src);
                }
                return;
            }

            // Ignore self-directed traffic aimed directly at the internal relay socket.
            if (meta.dst.ip() == tun_ip && meta.dst.port() == relay_port)
                || meta.src.ip() == peer_ip
            {
                return;
            }

            // Leg 1: outbound packet from an app entering Wintun.
            let is_syn = is_valid_tcp_syn(meta.tcp_flags, pkt);
            let nat_port = if is_syn {
                if dns_cfg.bypass_lan_multicast && is_multicast_or_link_local(meta.dst.ip()) {
                    return;
                }
                let dns_svc = crate::dns::current();
                let is_dns_gateway = meta.dst.port() == 53
                    && dns_svc
                        .as_ref()
                        .is_some_and(|s| s.is_gateway(meta.dst.ip()));
                if !is_dns_gateway
                    && matches!(
                        crate::dns::restore(dns_svc.as_deref(), meta.dst.ip()),
                        crate::dns::FakeLookup::Unmapped
                    )
                {
                    if let Some(rst) = build_tcp_reset(pkt) {
                        let _ = device.send(&rst);
                    }
                    return;
                }
                let limit = crate::limits::tun_tcp_limit(ctx);
                let Some(port) =
                    nat.lookup_or_allocate_syn(meta.is_ipv6, meta.src, meta.dst, limit)
                else {
                    crate::limits::note_limit_reached(ctx, "TUN", limit);
                    if let Some(rst) = build_tcp_reset(pkt) {
                        let _ = device.send(&rst);
                    }
                    return;
                };
                port
            } else {
                match nat.lookup_fwd(meta.is_ipv6, meta.src.port(), meta.dst) {
                    Some(port) => port,
                    None => {
                        if (meta.tcp_flags & 0x04) == 0 {
                            if let Some(rst) = build_tcp_reset(pkt) {
                                let _ = device.send(&rst);
                            }
                        }
                        return;
                    }
                }
            };
            send_rewritten_leg1(device, pkt, peer_ip, tun_ip, nat_port, relay_port);
        }
        17 => {
            if let Some(parsed) = parse_ip_packet(pkt) {
                udp.handle_datagram(
                    parsed.src,
                    parsed.dst,
                    parsed.payload.to_vec(),
                    dns_cfg,
                    ctx,
                    wake,
                    device,
                );
            }
        }
        _ => {}
    }
}

struct AcceptContext {
    guard: OutboundGuard,
    shared: SharedNatMap,
    epoch: Instant,
    ctx_swap: Arc<ArcSwap<EngineContext>>,
    shutdown_rx: watch::Receiver<bool>,
}

fn spawn_accept_loop(
    rt: &tokio::runtime::Handle,
    std_listener: StdTcpListener,
    is_ipv6: bool,
    peer_ip: IpAddr,
    mut accept: AcceptContext,
) {
    let handle = rt.clone();
    rt.spawn(async move {
        let Ok(listener) = TcpListener::from_std(std_listener) else {
            return;
        };
        loop {
            let accepted = tokio::select! {
                biased;
                _ = accept.shutdown_rx.changed() => break,
                res = listener.accept() => res,
            };
            let Ok((client, peer)) = accepted else {
                if *accept.shutdown_rx.borrow() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
                continue;
            };
            if peer.ip().to_canonical() != peer_ip.to_canonical() {
                continue;
            }
            let Some(slot) = accept.shared.read().get(&(is_ipv6, peer.port())).cloned() else {
                transparent::reset(&client);
                continue;
            };
            slot.mark_accepted();
            pf_mix(
                "sys_accept",
                Duration::from_millis(
                    (accept.epoch.elapsed().as_millis() as u64).saturating_sub(slot.pf_born_ms()),
                ),
            );
            let _ = client.set_nodelay(true);
            let ctx = accept.ctx_swap.load_full();
            let guard = accept.guard;
            let epoch = accept.epoch;
            let mut conn_shutdown = accept.shutdown_rx.clone();
            handle.spawn(async move {
                let _closer = SlotCloser {
                    slot: Arc::clone(&slot),
                    epoch,
                };
                if *conn_shutdown.borrow() {
                    transparent::reset(&client);
                    return;
                }
                let orig_src = slot.orig_src;
                let orig_dst = slot.orig_dst;
                let relay = relay_tcp_connection(ctx, client, orig_src, orig_dst, guard);
                tokio::select! {
                    biased;
                    _ = conn_shutdown.changed() => {}
                    _ = relay => {}
                }
            });
        }
    });
}

async fn relay_tcp_connection(
    ctx: Arc<EngineContext>,
    mut client: TcpStream,
    orig_src: SocketAddr,
    orig_dst: SocketAddr,
    guard: OutboundGuard,
) {
    let pf_start = Instant::now();
    let owner =
        crate::process::resolver::resolve((TransportProtocol::Tcp, orig_src, orig_dst)).await;
    pf_mix("sys_owner", pf_start.elapsed());
    let announced = if known_only_by_address(orig_dst)
        && crate::sniff::wants_host(
            &ctx,
            &ctx.rules.snapshot(),
            crate::sniff::app_of(owner.as_ref()),
            orig_dst,
            TransportProtocol::Tcp,
        ) {
        crate::sniff::peek_host(&client, orig_dst.port()).await
    } else {
        None
    };
    let Some(route) = decide_tcp(
        &ctx,
        (orig_src, orig_dst),
        owner,
        announced.as_deref(),
        guard,
    ) else {
        transparent::reset(&client);
        return;
    };
    match route {
        TcpRoute::Dns(service, flow) => {
            crate::dns::serve_stream(client, service).await;
            flow.close();
        }
        TcpRoute::Relay(req) => {
            let start = Instant::now();
            let target_dst = SocketAddr::new(req.dst.ip().to_canonical(), req.dst.port());
            let upstream = match upstream::connect_tcp(&req, target_dst).await {
                Ok(stream) => stream,
                Err(err) => {
                    let mut first = vec![0u8; 16 * 1024];
                    if let Ok(n) = client.try_read(&mut first) {
                        crate::sniff::NameProbe::new(&req.flow).stream(&req.flow, &first[..n]);
                    }
                    let proxied = matches!(req.action, RuleAction::Proxy(_));
                    req.flow.fail_with(crate::failure::classify(&err, proxied));
                    let label = if req.process_name.is_empty() {
                        "tun"
                    } else {
                        &req.process_name
                    };
                    ctx.telemetry.mem_logs().push(
                        MemLogLevel::Error,
                        MemLogCategory::Error,
                        label,
                        format!("TUN TCP dial failed -> {}: {err}", req.dst),
                    );
                    transparent::reset(&client);
                    return;
                }
            };
            pf_mix("sys_dial", start.elapsed());
            pf_mix("sys_total", pf_start.elapsed());
            req.flow
                .set_rtt_ms(start.elapsed().as_millis().min(u32::MAX as u128) as u32);
            let (client_in, client_out) = client.split();
            let (up_in, up_out) = upstream.into_split();
            let dns = (req.dst.port() == 53).then(|| {
                let proxied = matches!(req.action, RuleAction::Proxy(_));
                (&*ctx.loop_guard, &*ctx.protection, proxied)
            });
            let result = tokio::try_join!(
                transparent::pump(client_in, up_out, &req.flow, true, dns),
                transparent::pump(up_in, client_out, &req.flow, false, None),
            );
            match result {
                Ok(_) => req.flow.close(),
                Err(err) => {
                    if transparent::cut_off(err.kind()) {
                        transparent::reset(&client);
                    }
                    req.flow.end_relay(crate::failure::io_reason(err.kind()));
                }
            }
        }
    }
}

/// Drive the Windows System Stack TCP NAT loop + shared UDP forwarder until
/// `shutdown` becomes `true`.
pub(super) fn run_system_loop(
    device: Arc<dyn TunDevice>,
    cfg: TunConfig,
    ctx_swap: Arc<ArcSwap<EngineContext>>,
    mut shutdown: watch::Receiver<bool>,
    rt: tokio::runtime::Handle,
    relay: SystemTcpRelay,
) -> Option<Issue> {
    let SystemTcpRelay {
        tcp4,
        tcp6,
        peer_v4,
        peer_v6,
        _listeners,
        _admit,
    } = relay;
    let Ok(addr4) = tcp4.local_addr() else {
        return None;
    };
    let relay_port_v4 = addr4.port();
    let relay_port_v6 = tcp6
        .as_ref()
        .and_then(|l| l.local_addr().ok())
        .map(|a| a.port());

    let mut nat = SystemNatTable::new();
    let shared = nat.shared();
    let epoch = nat.epoch();
    let mut udp = SystemUdpState::new();
    let mut fragments = Reassembler::default();
    let wake = device.waker();

    let (accept_stop_tx, accept_stop_rx) = watch::channel(false);
    spawn_accept_loop(
        &rt,
        tcp4,
        false,
        IpAddr::V4(peer_v4),
        AcceptContext {
            guard: cfg.outbound_guard,
            shared: Arc::clone(&shared),
            epoch,
            ctx_swap: Arc::clone(&ctx_swap),
            shutdown_rx: accept_stop_rx.clone(),
        },
    );
    if let (Some(listener6), Some(peer6)) = (tcp6, peer_v6) {
        spawn_accept_loop(
            &rt,
            listener6,
            true,
            IpAddr::V6(peer6),
            AcceptContext {
                guard: cfg.outbound_guard,
                shared: Arc::clone(&shared),
                epoch,
                ctx_swap: Arc::clone(&ctx_swap),
                shutdown_rx: accept_stop_rx,
            },
        );
    }

    let mut last_prune = Instant::now();
    let mut fault = None;
    while !*shutdown.borrow_and_update() {
        let ctx = ctx_swap.load_full();
        if device.displaced() {
            ctx.telemetry.mem_logs().push(
                MemLogLevel::Error,
                MemLogCategory::Error,
                "tun",
                Issue::TunRival.to_string(),
            );
            fault = Some(Issue::TunRival);
            break;
        }
        let dns_cfg = udp.refresh_policy(&ctx);
        let mut processed = udp.take_owners(&ctx, &rt, cfg.outbound_guard, &wake, device.as_ref());
        for _ in 0..MAX_PACKETS_PER_TURN {
            let mut got = false;
            let res = device.try_recv_with(&mut |raw| {
                got = true;
                if is_ipv4_fragment(raw) {
                    if let Some(full) = fragments.accept(raw.to_vec()) {
                        handle_packet(
                            &full,
                            &cfg,
                            relay_port_v4,
                            relay_port_v6,
                            peer_v4,
                            peer_v6,
                            &mut nat,
                            &mut udp,
                            &dns_cfg,
                            &ctx,
                            &wake,
                            device.as_ref(),
                        );
                    }
                } else {
                    handle_packet(
                        raw,
                        &cfg,
                        relay_port_v4,
                        relay_port_v6,
                        peer_v4,
                        peer_v6,
                        &mut nat,
                        &mut udp,
                        &dns_cfg,
                        &ctx,
                        &wake,
                        device.as_ref(),
                    );
                }
            });
            if !got || res.is_err() {
                break;
            }
            processed += 1;
        }

        if !udp.half_hello.is_empty() {
            udp.take_hellos(&ctx, &rt, cfg.outbound_guard, &wake, device.as_ref());
        }
        udp.flush_and_reap(device.as_ref());

        if last_prune.elapsed() >= NAT_PRUNE_INTERVAL {
            nat.prune_closed(NAT_CLOSE_GRACE, NAT_ACCEPT_LIMIT);
            last_prune = Instant::now();
        }

        if processed == 0 {
            let wait = if udp.has_pending() { 1 } else { 5 };
            device.wait_readable(Duration::from_millis(wait));
        }
    }

    let _ = accept_stop_tx.send(true);
    drop(_listeners);
    drop(_admit);
    fault
}

/// Temporary: stage timings for the benchmark.
fn pf_mix(stage: &str, took: Duration) {
    static SEEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if SEEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 41 < 4 {
        eprintln!("PFMIX {stage}_us={}", took.as_micros());
    }
}
