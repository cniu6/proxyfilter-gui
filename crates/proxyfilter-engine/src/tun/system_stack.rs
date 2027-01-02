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
use super::eim::{EimTransportHandle, EimTransportKey};
use super::fragments::{self, Reassembler};
use super::nat_table::{
    peer_ipv4, peer_ipv6, rewrite_tcp_leg1_with_meta, rewrite_tcp_leg2_with_meta, NatSlot,
    SharedNatMap, SystemNatTable,
};
use super::polling::{PollAction, Polling};
use super::stack::{
    build_frag_needed, build_port_unreachable, build_tcp_reset, decide_tcp, hello_cut_short,
    is_valid_tcp_syn, known_only_by_address, parse_ip_packet, reap_udp_sessions,
    refresh_udp_policy, start_udp_flow, FlowKey, InboundUdpDatagram, OwnerAnswer, TcpRoute,
    UdpOutcome, UdpSessionEntry, PENDING_PACKETS, UDP_REFUSED_FOR,
};
use super::upstream;
use crate::transparent;
use crate::wfp::windows_wfp::WfpSession;
use crate::windivert_engine::nat::{inspect_packet, PacketMeta};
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
const MAX_PACKETS_PER_TURN: usize = 512;
const UDP_REAP_INTERVAL: Duration = Duration::from_millis(250);
const POLICY_REFRESH_INTERVAL: Duration = Duration::from_millis(50);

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
                crate::widen_relay_window(&listener);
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
    eim_transports: HashMap<EimTransportKey, EimTransportHandle>,
    pending: HashMap<FlowKey, Vec<InboundUdpDatagram>>,
    half_hello: HashMap<FlowKey, (Option<crate::process::RunningProcessInfo>, Instant)>,
    refused: HashMap<FlowKey, (Instant, bool)>,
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
        let (reply_tx, reply_rx) = mpsc::channel(1024);
        let (owners_tx, owners_rx) = std::sync::mpsc::channel();
        Self {
            sessions: HashMap::new(),
            eim_transports: HashMap::new(),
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
        refresh_udp_policy(
            ctx,
            &mut self.policy,
            &mut self.sessions,
            &mut self.eim_transports,
            &mut self.refused,
        )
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
            if let Some(datagrams) = self.pending.remove(&key) {
                if hello_cut_short(ctx, key.1, owner.as_ref(), &datagrams) {
                    self.pending.insert(key, datagrams);
                    self.half_hello
                        .insert(key, (owner, Instant::now() + crate::sniff::QUIC_WAIT));
                } else {
                    self.open(key, owner, datagrams, ctx, rt, guard, wake, device);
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
                    || self.pending.get(*key).is_none_or(|dgrams| {
                        let payloads: Vec<Vec<u8>> =
                            dgrams.iter().map(|d| d.payload.clone()).collect();
                        crate::sniff::quic_host(&payloads) != crate::sniff::Found::More
                    })
            })
            .map(|(key, _)| *key)
            .collect();
        for key in ready {
            let owner = self.half_hello.remove(&key).and_then(|(owner, _)| owner);
            if let Some(datagrams) = self.pending.remove(&key) {
                self.open(key, owner, datagrams, ctx, rt, guard, wake, device);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_datagram(
        &mut self,
        src: SocketAddr,
        dst: SocketAddr,
        dgram: InboundUdpDatagram,
        dns_cfg: &DnsAndLeakConfig,
        ctx: &Arc<EngineContext>,
        wake: &Waker,
        device: &dyn TunDevice,
    ) {
        let key = (src, dst);
        let dgram = if let Some(existing) = self.sessions.get_mut(&key) {
            if !existing.is_dns_hijack
                && dgram.df_set
                && dgram.orig_len > usize::from(existing.effective_mtu)
            {
                if let Some(quote) = dgram.quote_for_icmp(src, dst) {
                    if let Some(icmp) = build_frag_needed(src, dst, &quote, existing.effective_mtu)
                    {
                        let _ = device.send(&icmp);
                    }
                }
                return;
            }
            let df_set = dgram.df_set;
            let orig_len = dgram.orig_len;
            let orig_prefix = dgram.orig_prefix;
            match existing.try_send(dst, dgram.payload) {
                Ok(()) => return,
                Err(payload) => {
                    self.sessions.remove(&key);
                    InboundUdpDatagram {
                        payload,
                        df_set,
                        orig_len,
                        orig_prefix,
                    }
                }
            }
        } else {
            dgram
        };
        if let Some(waiting) = self.pending.get_mut(&key) {
            if waiting.len() < PENDING_PACKETS {
                waiting.push(dgram);
            }
            return;
        }
        if let Some(&(at, send_unreachable)) = self.refused.get(&key) {
            if at.elapsed() < UDP_REFUSED_FOR {
                if send_unreachable {
                    if let Some(reply) = build_port_unreachable(src, dst, &dgram.payload) {
                        let _ = device.send(&reply);
                    }
                }
                return;
            }
        }
        let limit = crate::limits::tun_udp_limit(ctx);
        if self.sessions.len() + self.pending.len() >= limit {
            crate::limits::note_limit_reached(ctx, "TUN", limit);
            return;
        }
        if dns_cfg.bypass_lan_multicast
            && (is_multicast_or_link_local(dst.ip())
                || super::broadcast::is_local_broadcast(dst.ip()))
        {
            return;
        }
        self.pending.insert(key, vec![dgram]);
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
        datagrams: Vec<InboundUdpDatagram>,
        ctx: &Arc<EngineContext>,
        rt: &tokio::runtime::Handle,
        guard: OutboundGuard,
        wake: &Waker,
        device: &dyn TunDevice,
    ) {
        let first_payload = datagrams.first().map(|d| d.payload.clone());
        match start_udp_flow(
            key,
            owner,
            datagrams,
            ctx,
            rt,
            guard,
            &self.reply_tx,
            wake,
            &mut self.eim_transports,
        ) {
            UdpOutcome::Started {
                entry,
                icmp_packets,
            } => {
                self.sessions.insert(key, *entry);
                for icmp in icmp_packets {
                    let _ = device.send(&icmp);
                }
            }
            UdpOutcome::PmtudOnly { icmp_packets } => {
                for icmp in icmp_packets {
                    let _ = device.send(&icmp);
                }
            }
            UdpOutcome::Refused { send_unreachable } => {
                self.refused.insert(key, (Instant::now(), send_unreachable));
                if send_unreachable {
                    if let Some(first) = first_payload.as_deref() {
                        if let Some(reply) = build_port_unreachable(key.0, key.1, first) {
                            let _ = device.send(&reply);
                        }
                    }
                }
            }
        }
    }

    fn flush_replies(&mut self, device: &dyn TunDevice) {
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
    }

    fn reap(&mut self) {
        reap_udp_sessions(
            &mut self.sessions,
            &mut self.eim_transports,
            &mut self.refused,
        );
    }
}

#[inline]
pub(super) fn is_ip_fragment(pkt: &[u8]) -> bool {
    match pkt.first().map(|b| b >> 4) {
        Some(4) => pkt.len() >= 20 && (u16::from_be_bytes([pkt[6], pkt[7]]) & 0x3FFF) != 0,
        Some(6) if pkt.len() >= 48 => {
            let payload_len = u16::from_be_bytes([pkt[4], pkt[5]]) as usize;
            let end = 40usize.saturating_add(payload_len).min(pkt.len());
            super::stack::skip_ipv6_ext_headers(pkt[6], &pkt[40..end])
                .is_some_and(|(nh, rest)| nh == 44 && rest.len() >= 8)
        }
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn send_rewritten_leg1(
    device: &dyn TunDevice,
    pkt: &[u8],
    meta: &PacketMeta,
    peer_ip: IpAddr,
    tun_ip: IpAddr,
    nat_port: u16,
    relay_port: u16,
) {
    let _ = device.send_with(pkt.len(), &mut |dst| {
        dst.copy_from_slice(pkt);
        let _ = rewrite_tcp_leg1_with_meta(dst, meta, peer_ip, tun_ip, nat_port, relay_port);
    });
}

fn send_rewritten_leg2(
    device: &dyn TunDevice,
    pkt: &[u8],
    meta: &PacketMeta,
    orig_dst: SocketAddr,
    orig_src: SocketAddr,
) {
    let _ = device.send_with(pkt.len(), &mut |dst| {
        dst.copy_from_slice(pkt);
        let _ = rewrite_tcp_leg2_with_meta(dst, meta, orig_dst, orig_src.ip(), orig_src.port());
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
    if dst_ip.is_multicast()
        || dst_ip.is_unspecified()
        || super::broadcast::is_tun_broadcast(dst_ip, cfg.ipv4_addr, cfg.ipv4_prefix)
    {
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
                    send_rewritten_leg2(device, pkt, &meta, orig_dst, orig_src);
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
                if dns_cfg.bypass_lan_multicast
                    && (is_multicast_or_link_local(meta.dst.ip())
                        || super::broadcast::is_local_broadcast(meta.dst.ip()))
                {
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
                let limit = crate::limits::system_tcp_limit(ctx);
                let Some((port, is_new)) =
                    nat.lookup_or_allocate_syn_with_status(meta.is_ipv6, meta.src, meta.dst, limit)
                else {
                    crate::limits::note_limit_reached(ctx, "TUN", limit);
                    if let Some(rst) = build_tcp_reset(pkt) {
                        let _ = device.send(&rst);
                    }
                    return;
                };
                // Speculatively look up the owning process while the local 3-way
                // handshake completes so accept reuses the result immediately.
                if is_new {
                    if let Some(slot) = nat.lookup_rev(meta.is_ipv6, port) {
                        let (tx, rx) = tokio::sync::oneshot::channel();
                        slot.set_prefetched_owner(rx);
                        let src = meta.src;
                        let dst = meta.dst;
                        crate::process::resolver::resolve_with(
                            (TransportProtocol::Tcp, src, dst),
                            move |owner| {
                                let _ = tx.send(owner);
                            },
                        );
                    }
                }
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
            send_rewritten_leg1(device, pkt, &meta, peer_ip, tun_ip, nat_port, relay_port);
        }
        17 => {
            if let Some(parsed) = parse_ip_packet(pkt) {
                let fresh_dns = udp.refresh_policy(ctx);
                let dgram = InboundUdpDatagram::from_packet(pkt, parsed.payload);
                udp.handle_datagram(parsed.src, parsed.dst, dgram, &fresh_dns, ctx, wake, device);
            }
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn dispatch_raw(
    raw: &[u8],
    fragments: &mut Reassembler,
    pinger: &super::icmp::Pinger,
    cfg: &TunConfig,
    relay_port_v4: u16,
    relay_port_v6: Option<u16>,
    peer_v4: Ipv4Addr,
    peer_v6: Option<Ipv6Addr>,
    nat: &mut SystemNatTable,
    udp: &mut SystemUdpState,
    dns_cfg: &DnsAndLeakConfig,
    ctx: &Arc<EngineContext>,
    rt: &tokio::runtime::Handle,
    wake: &Waker,
    device: &dyn TunDevice,
) {
    let full;
    let pkt = if is_ip_fragment(raw) {
        match fragments.accept(raw.to_vec()) {
            Some(whole) => {
                full = whole;
                &full[..]
            }
            None => return,
        }
    } else {
        raw
    };
    if pinger.take(pkt, ctx, rt, &udp.reply_tx, wake) {
        return;
    }
    handle_packet(
        pkt,
        cfg,
        relay_port_v4,
        relay_port_v6,
        peer_v4,
        peer_v6,
        nat,
        udp,
        dns_cfg,
        ctx,
        wake,
        device,
    );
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
            let prefetched_owner = slot.take_prefetched_owner();
            let _ = client.set_nodelay(true);
            crate::udp_socket::configure_tcp_keepalive(&client);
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
                let relay =
                    relay_tcp_connection(ctx, client, orig_src, orig_dst, guard, prefetched_owner);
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
    prefetched_owner: Option<
        tokio::sync::oneshot::Receiver<Option<crate::process::RunningProcessInfo>>,
    >,
) {
    let owner = match prefetched_owner {
        Some(rx) => match rx.await {
            Ok(Some(info)) => Some(info),
            _ => {
                crate::process::resolver::resolve((TransportProtocol::Tcp, orig_src, orig_dst))
                    .await
            }
        },
        None => {
            crate::process::resolver::resolve((TransportProtocol::Tcp, orig_src, orig_dst)).await
        }
    };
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
            // The user can disconnect the flow while it is still dialing.
            let upstream = tokio::select! {
                biased;
                _ = req.flow.aborted() => {
                    req.flow.close();
                    transparent::reset(&client);
                    return;
                }
                res = upstream::connect_tcp(&req, target_dst) => match res {
                    Ok(stream) => stream,
                    Err(err) => {
                        let mut first = vec![0u8; 16 * 1024];
                        if let Ok(n) = client.try_read(&mut first) {
                            crate::sniff::NameProbe::new(&req.flow).stream(&req.flow, &first[..n]);
                        }
                        let proxied = matches!(req.action, RuleAction::Proxy(_));
                        let route = crate::failure::route_tag(&req.action);
                        let reason = crate::failure::classify(&err, proxied);
                        req.flow.fail_with(reason);
                        let label = if req.process_name.is_empty() {
                            "tun"
                        } else {
                            &req.process_name
                        };
                        crate::failure::log_dial_failure_with(
                            ctx.telemetry.mem_logs(),
                            label,
                            req.dst,
                            route,
                            proxied,
                            reason,
                            format!("TUN TCP dial failed -> {} [{route}]: {err}", req.dst),
                        );
                        transparent::reset(&client);
                        return;
                    }
                }
            };
            req.flow
                .set_rtt_ms(start.elapsed().as_millis().min(u32::MAX as u128) as u32);
            let dns = (req.dst.port() == 53).then(|| {
                let proxied = matches!(req.action, RuleAction::Proxy(_));
                (&*ctx.loop_guard, &*ctx.protection, proxied)
            });
            transparent::splice(&mut client, upstream, req.flow, dns).await;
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
    let pinger = super::icmp::Pinger::new(&cfg);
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

    // Keep the virtual NIC packet thread responsive when user apps saturate CPU.
    unsafe {
        let _ = windows::Win32::System::Threading::SetThreadPriority(
            windows::Win32::System::Threading::GetCurrentThread(),
            windows::Win32::System::Threading::THREAD_PRIORITY_HIGHEST,
        );
    }

    let mut last_prune = Instant::now();
    let mut last_udp_reap = last_prune;
    let mut last_policy_check = last_prune;
    let mut cached_ctx = ctx_swap.load_full();
    let mut dns_cfg = udp.refresh_policy(&cached_ctx);
    let mut polling = Polling::new(last_prune);
    let mut fault = None;
    while !*shutdown.borrow_and_update() {
        let ctx_guard = ctx_swap.load();
        let ctx_changed = !Arc::ptr_eq(&cached_ctx, &ctx_guard);
        if ctx_changed {
            cached_ctx = Arc::clone(&ctx_guard);
        }
        drop(ctx_guard);
        if device.displaced() {
            cached_ctx.telemetry.mem_logs().push(
                MemLogLevel::Error,
                MemLogCategory::Error,
                "tun",
                Issue::TunRival.to_string(),
            );
            fault = Some(Issue::TunRival);
            break;
        }
        if let Some(notice) = device.take_egress_notice() {
            cached_ctx.telemetry.mem_logs().push(
                MemLogLevel::Info,
                MemLogCategory::Engine,
                "tun",
                notice,
            );
        }
        if ctx_changed || last_policy_check.elapsed() >= POLICY_REFRESH_INTERVAL {
            dns_cfg = udp.refresh_policy(&cached_ctx);
            last_policy_check = Instant::now();
        }
        let mut processed =
            udp.take_owners(&cached_ctx, &rt, cfg.outbound_guard, &wake, device.as_ref());
        for _ in 0..MAX_PACKETS_PER_TURN {
            let mut got = false;
            let res = device.try_recv_with(&mut |raw| {
                got = true;
                dispatch_raw(
                    raw,
                    &mut fragments,
                    &pinger,
                    &cfg,
                    relay_port_v4,
                    relay_port_v6,
                    peer_v4,
                    peer_v6,
                    &mut nat,
                    &mut udp,
                    &dns_cfg,
                    &cached_ctx,
                    &rt,
                    &wake,
                    device.as_ref(),
                );
            });
            if !got || res.is_err() {
                break;
            }
            processed += 1;
        }

        if !udp.half_hello.is_empty() {
            udp.take_hellos(&cached_ctx, &rt, cfg.outbound_guard, &wake, device.as_ref());
        }
        udp.flush_replies(device.as_ref());

        let now = Instant::now();
        if now.saturating_duration_since(last_udp_reap) >= UDP_REAP_INTERVAL {
            udp.reap();
            last_udp_reap = now;
        }
        if now.saturating_duration_since(last_prune) >= NAT_PRUNE_INTERVAL {
            nat.prune_closed(NAT_CLOSE_GRACE, NAT_ACCEPT_LIMIT);
            last_prune = now;
        }

        polling.saw(processed, now);
        if processed == 0 {
            match polling.action(now) {
                PollAction::Spin => {
                    let mut got_packet = false;
                    while polling.action(Instant::now()) == PollAction::Spin {
                        if shutdown.has_changed().unwrap_or(true)
                            || udp.has_pending()
                            || !udp.reply_rx.is_empty()
                        {
                            break;
                        }
                        for _ in 0..16 {
                            std::hint::spin_loop();
                        }
                        let mut got = false;
                        let res = device.try_recv_with(&mut |raw| {
                            got = true;
                            dispatch_raw(
                                raw,
                                &mut fragments,
                                &pinger,
                                &cfg,
                                relay_port_v4,
                                relay_port_v6,
                                peer_v4,
                                peer_v6,
                                &mut nat,
                                &mut udp,
                                &dns_cfg,
                                &cached_ctx,
                                &rt,
                                &wake,
                                device.as_ref(),
                            );
                        });
                        if got {
                            polling.saw(1, Instant::now());
                            got_packet = true;
                            break;
                        }
                        if res.is_err() {
                            break;
                        }
                    }
                    if got_packet {
                        continue;
                    }
                    match polling.action(Instant::now()) {
                        PollAction::Yield => std::thread::yield_now(),
                        PollAction::Sleep => {
                            let wait = if udp.has_pending() { 1 } else { 5 };
                            device.wait_readable(Duration::from_millis(wait));
                        }
                        PollAction::Spin => {}
                    }
                }
                PollAction::Yield => {
                    std::thread::yield_now();
                }
                PollAction::Sleep => {
                    let wait = if udp.has_pending() { 1 } else { 5 };
                    device.wait_readable(Duration::from_millis(wait));
                }
            }
        }
    }

    let _ = accept_stop_tx.send(true);
    drop(_listeners);
    drop(_admit);
    fault
}
