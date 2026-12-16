//! User-space IPv4/IPv6 TCP+UDP packet stack powered by `smoltcp 0.14`.
//!
//! Operates over any `TunDevice` (`WintunDevice`, `UnixTunDevice`, or
//! `MockTunDevice`), enforces `RuleEngine`, `LoopGuard`, `DnsAndLeakConfig`,
//! and `AdvancedProtectionConfig`, relays allowed flows to direct sockets,
//! pinned NICs, or HTTP/SOCKS5 upstreams, and accounts telemetry live.

use super::device::{OutboundGuard, TunConfig, TunDevice};
use crate::nic::{bind_tcp_interface, bind_udp_interface};
use crate::{EngineContext, OutboundFiveTuple};
use anyhow::{bail, ensure, Context, Result};
use arc_swap::ArcSwap;
use proxyfilter_core::{
    AutoBypassReason, ConnectionRecord, ConnectionState, EngineMode, FakeIpPool, FlowQuery,
    MatchOutcome, MemLogCategory, MemLogLevel, ProxyNode, ProxyProtocol, QuicFallbackPolicy,
    RuleAction, RuleSource, TransportProtocol,
};
use smoltcp::iface::{Config as IfaceConfig, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::tcp::{
    Socket as SmolTcpSocket, SocketBuffer as SmolTcpBuffer, State as TcpState,
};
use smoltcp::time::Instant as SmolInstant;
use smoltcp::wire::{HardwareAddress, IpAddress, IpCidr, IpEndpoint};
use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{lookup_host, TcpSocket, TcpStream, UdpSocket};
use tokio::sync::mpsc;

const MAX_TCP_SESSIONS: usize = 512;
const MAX_UDP_SESSIONS: usize = 512;
const TCP_BUF_SIZE: usize = 65_536;
const UDP_IDLE_TIMEOUT: Duration = Duration::from_secs(60);

fn next_tun_conn_id() -> u64 {
    static NEXT_ID: AtomicU64 = AtomicU64::new(500_000);
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

/// Parsed L3/L4 header metadata extracted from a raw IP packet.
#[derive(Debug, Clone)]
pub struct ParsedIpPacket<'a> {
    pub src: SocketAddr,
    pub dst: SocketAddr,
    pub proto: u8, // 6 = TCP, 17 = UDP
    pub tcp_flags: u8,
    pub payload: &'a [u8],
}

/// Parse an IPv4 or IPv6 packet's TCP/UDP header cleanly without panicking on truncated input.
pub fn parse_ip_packet(pkt: &[u8]) -> Option<ParsedIpPacket<'_>> {
    let version = (*pkt.first()?) >> 4;
    match version {
        4 => {
            if pkt.len() < 20 {
                return None;
            }
            let ihl = ((pkt[0] & 0x0F) as usize) * 4;
            let total_len = u16::from_be_bytes([pkt[2], pkt[3]]) as usize;
            if ihl < 20 || total_len < ihl || total_len > pkt.len() {
                return None;
            }
            let proto = pkt[9];
            let src_ip = IpAddr::V4(Ipv4Addr::new(pkt[12], pkt[13], pkt[14], pkt[15]));
            let dst_ip = IpAddr::V4(Ipv4Addr::new(pkt[16], pkt[17], pkt[18], pkt[19]));
            parse_l4(src_ip, dst_ip, proto, &pkt[ihl..total_len])
        }
        6 => {
            if pkt.len() < 40 {
                return None;
            }
            let payload_len = u16::from_be_bytes([pkt[4], pkt[5]]) as usize;
            if 40 + payload_len > pkt.len() {
                return None;
            }
            let proto = pkt[6];
            let mut src_bytes = [0u8; 16];
            let mut dst_bytes = [0u8; 16];
            src_bytes.copy_from_slice(&pkt[8..24]);
            dst_bytes.copy_from_slice(&pkt[24..40]);
            parse_l4(
                IpAddr::V6(Ipv6Addr::from(src_bytes)),
                IpAddr::V6(Ipv6Addr::from(dst_bytes)),
                proto,
                &pkt[40..40 + payload_len],
            )
        }
        _ => None,
    }
}

fn parse_l4(src_ip: IpAddr, dst_ip: IpAddr, proto: u8, l4: &[u8]) -> Option<ParsedIpPacket<'_>> {
    match proto {
        6 => {
            if l4.len() < 20 {
                return None;
            }
            let src_port = u16::from_be_bytes([l4[0], l4[1]]);
            let dst_port = u16::from_be_bytes([l4[2], l4[3]]);
            let data_offset = ((l4[12] >> 4) as usize) * 4;
            if data_offset < 20 || data_offset > l4.len() {
                return None;
            }
            Some(ParsedIpPacket {
                src: SocketAddr::new(src_ip, src_port),
                dst: SocketAddr::new(dst_ip, dst_port),
                proto,
                tcp_flags: l4[13],
                payload: &l4[data_offset..],
            })
        }
        17 => {
            if l4.len() < 8 {
                return None;
            }
            let src_port = u16::from_be_bytes([l4[0], l4[1]]);
            let dst_port = u16::from_be_bytes([l4[2], l4[3]]);
            let udp_len = u16::from_be_bytes([l4[4], l4[5]]) as usize;
            if udp_len < 8 || udp_len > l4.len() {
                return None;
            }
            Some(ParsedIpPacket {
                src: SocketAddr::new(src_ip, src_port),
                dst: SocketAddr::new(dst_ip, dst_port),
                proto,
                tcp_flags: 0,
                payload: &l4[8..udp_len],
            })
        }
        _ => None,
    }
}

fn internet_checksum(mut sum: u32, data: &[u8]) -> u16 {
    let (chunks, rem) = data.as_chunks::<2>();
    for c in chunks {
        sum += u32::from(u16::from_be_bytes(*c));
    }
    if let Some(&b) = rem.first() {
        sum += u32::from(b) << 8;
    }
    while (sum >> 16) != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

/// Build a valid checksummed IPv4 or IPv6 UDP datagram to inject back into the TUN device.
pub fn build_udp_packet(src: SocketAddr, dst: SocketAddr, payload: &[u8]) -> Option<Vec<u8>> {
    match (src, dst) {
        (SocketAddr::V4(s), SocketAddr::V4(d)) => {
            let udp_len = 8usize.checked_add(payload.len())?;
            let total_len = 20usize.checked_add(udp_len)?;
            if total_len > u16::MAX as usize {
                return None;
            }
            let mut pkt = vec![0u8; total_len];
            pkt[0] = 0x45; // IPv4, IHL=5
            pkt[2..4].copy_from_slice(&(total_len as u16).to_be_bytes());
            pkt[8] = 64; // TTL
            pkt[9] = 17; // UDP
            pkt[12..16].copy_from_slice(&s.ip().octets());
            pkt[16..20].copy_from_slice(&d.ip().octets());
            let ip_csum = internet_checksum(0, &pkt[..20]);
            pkt[10..12].copy_from_slice(&ip_csum.to_be_bytes());

            pkt[20..22].copy_from_slice(&s.port().to_be_bytes());
            pkt[22..24].copy_from_slice(&d.port().to_be_bytes());
            pkt[24..26].copy_from_slice(&(udp_len as u16).to_be_bytes());
            pkt[28..].copy_from_slice(payload);

            let mut pseudo = 0u32;
            for c in s.ip().octets().as_chunks::<2>().0 {
                pseudo += u32::from(u16::from_be_bytes(*c));
            }
            for c in d.ip().octets().as_chunks::<2>().0 {
                pseudo += u32::from(u16::from_be_bytes(*c));
            }
            pseudo += 17u32 + udp_len as u32;
            let mut udp_csum = internet_checksum(pseudo, &pkt[20..]);
            if udp_csum == 0 {
                udp_csum = 0xFFFF;
            }
            pkt[26..28].copy_from_slice(&udp_csum.to_be_bytes());
            Some(pkt)
        }
        (SocketAddr::V6(s), SocketAddr::V6(d)) => {
            let udp_len = 8usize.checked_add(payload.len())?;
            if udp_len > u16::MAX as usize {
                return None;
            }
            let mut pkt = vec![0u8; 40 + udp_len];
            pkt[0] = 0x60;
            pkt[4..6].copy_from_slice(&(udp_len as u16).to_be_bytes());
            pkt[6] = 17; // Next Header = UDP
            pkt[7] = 64; // Hop Limit
            pkt[8..24].copy_from_slice(&s.ip().octets());
            pkt[24..40].copy_from_slice(&d.ip().octets());

            pkt[40..42].copy_from_slice(&s.port().to_be_bytes());
            pkt[42..44].copy_from_slice(&d.port().to_be_bytes());
            pkt[44..46].copy_from_slice(&(udp_len as u16).to_be_bytes());
            pkt[48..].copy_from_slice(payload);

            let mut pseudo = 0u32;
            for c in s.ip().octets().as_chunks::<2>().0 {
                pseudo += u32::from(u16::from_be_bytes(*c));
            }
            for c in d.ip().octets().as_chunks::<2>().0 {
                pseudo += u32::from(u16::from_be_bytes(*c));
            }
            pseudo += 17u32 + udp_len as u32;
            let mut udp_csum = internet_checksum(pseudo, &pkt[40..]);
            if udp_csum == 0 {
                udp_csum = 0xFFFF;
            }
            pkt[46..48].copy_from_slice(&udp_csum.to_be_bytes());
            Some(pkt)
        }
        _ => None,
    }
}

/// Virtual `smoltcp::phy::Device` buffering packets between `TunDevice` and `smoltcp::iface::Interface`.
struct QueuePhy {
    mtu: usize,
    rx_queue: VecDeque<Vec<u8>>,
    tx_queue: VecDeque<Vec<u8>>,
}

impl QueuePhy {
    fn new(mtu: usize) -> Self {
        Self {
            mtu,
            rx_queue: VecDeque::with_capacity(64),
            tx_queue: VecDeque::with_capacity(64),
        }
    }
}

struct QueueRxToken(Vec<u8>);
impl RxToken for QueueRxToken {
    fn consume<R, F>(self, f: F) -> R
    where
        F: FnOnce(&[u8]) -> R,
    {
        f(&self.0)
    }
}

struct QueueTxToken<'a>(&'a mut VecDeque<Vec<u8>>);
impl TxToken for QueueTxToken<'_> {
    fn consume<R, F>(self, len: usize, f: F) -> R
    where
        F: FnOnce(&mut [u8]) -> R,
    {
        let mut buf = vec![0u8; len];
        let res = f(&mut buf);
        self.0.push_back(buf);
        res
    }
}

impl Device for QueuePhy {
    type RxToken<'a>
        = QueueRxToken
    where
        Self: 'a;
    type TxToken<'a>
        = QueueTxToken<'a>
    where
        Self: 'a;

    fn receive(
        &mut self,
        _timestamp: SmolInstant,
    ) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        let pkt = self.rx_queue.pop_front()?;
        Some((QueueRxToken(pkt), QueueTxToken(&mut self.tx_queue)))
    }

    fn transmit(&mut self, _timestamp: SmolInstant) -> Option<Self::TxToken<'_>> {
        Some(QueueTxToken(&mut self.tx_queue))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ip;
        caps.max_transmission_unit = self.mtu;
        caps
    }
}

struct TcpBridge {
    handle: SocketHandle,
    to_upstream: mpsc::Sender<Vec<u8>>,
    from_upstream: mpsc::Receiver<Vec<u8>>,
    pending_tx: VecDeque<u8>,
    upstream_closed: bool,
}

struct UdpSessionEntry {
    tx: mpsc::Sender<Vec<u8>>,
    last_active: Instant,
}

/// Complete user-space TCP/UDP TUN packet processor backed by `smoltcp 0.14`.
pub struct TunStack {
    started: Instant,
    phy: QueuePhy,
    iface: Interface,
    sockets: SocketSet<'static>,
    tcp_sessions: HashMap<(SocketAddr, SocketAddr), TcpBridge>,
    udp_sessions: HashMap<(SocketAddr, SocketAddr), UdpSessionEntry>,
    udp_reply_tx: mpsc::Sender<Vec<u8>>,
    udp_reply_rx: mpsc::Receiver<Vec<u8>>,
    guard: OutboundGuard,
}

impl TunStack {
    pub fn new(cfg: &TunConfig) -> Self {
        let started = Instant::now();
        let mut phy = QueuePhy::new(usize::from(cfg.mtu));
        let mut iface_cfg = IfaceConfig::new(HardwareAddress::Ip);
        iface_cfg.random_seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x5a5a_1981_8001);
        let now = SmolInstant::from_millis(0);
        let mut iface = Interface::new(iface_cfg, &mut phy, now);
        iface.set_any_ip(true);
        iface.update_ip_addrs(|addrs| {
            let _ = addrs.push(IpCidr::new(IpAddress::Ipv4(cfg.ipv4_addr), cfg.ipv4_prefix));
            let _ = addrs.push(IpCidr::new(IpAddress::Ipv6(cfg.ipv6_addr), cfg.ipv6_prefix));
        });
        let _ = iface.routes_mut().add_default_ipv4_route(cfg.ipv4_addr);
        let _ = iface.routes_mut().add_default_ipv6_route(cfg.ipv6_addr);

        let (udp_reply_tx, udp_reply_rx) = mpsc::channel(256);
        Self {
            started,
            phy,
            iface,
            sockets: SocketSet::new(vec![]),
            tcp_sessions: HashMap::new(),
            udp_sessions: HashMap::new(),
            udp_reply_tx,
            udp_reply_rx,
            guard: cfg.outbound_guard,
        }
    }

    fn smol_now(&self) -> SmolInstant {
        SmolInstant::from_millis(self.started.elapsed().as_millis().min(i64::MAX as u128) as i64)
    }

    /// Process one batch of inbound packets from `device`, drive `smoltcp`, pump TCP/UDP bridges,
    /// and flush outbound packets back to `device`.
    pub fn step(
        &mut self,
        device: &dyn TunDevice,
        ctx: &Arc<EngineContext>,
        rt: &tokio::runtime::Handle,
    ) -> usize {
        let mut processed = 0usize;
        // 1. Pull up to 64 inbound IP packets from the TUN device.
        for _ in 0..64 {
            match device.try_recv() {
                Ok(Some(pkt)) => {
                    self.handle_inbound(pkt, ctx, rt);
                    processed += 1;
                }
                _ => break,
            }
        }

        // 2. Poll smoltcp so SYN -> SYN-ACK, ACKs, and segments advance.
        let now = self.smol_now();
        self.iface.poll(now, &mut self.phy, &mut self.sockets);

        // 3. Pump bidirectional bytes between active smoltcp TCP sockets and Tokio upstream tasks.
        self.pump_tcp_bridges();

        // 4. Poll again if writing from upstream queued fresh outbound TCP segments.
        let now = self.smol_now();
        self.iface.poll(now, &mut self.phy, &mut self.sockets);

        // 5. Flush smoltcp TX packets + UDP reply packets back into the TUN device.
        while let Some(pkt) = self.phy.tx_queue.pop_front() {
            let _ = device.send(&pkt);
        }
        while let Ok(pkt) = self.udp_reply_rx.try_recv() {
            let _ = device.send(&pkt);
        }

        // 6. Reap idle UDP sessions periodically.
        self.udp_sessions
            .retain(|_, s| s.last_active.elapsed() < UDP_IDLE_TIMEOUT);

        processed
    }

    fn handle_inbound(
        &mut self,
        pkt: Vec<u8>,
        ctx: &Arc<EngineContext>,
        rt: &tokio::runtime::Handle,
    ) {
        let Some(parsed) = parse_ip_packet(&pkt) else {
            return;
        };
        // Never intercept multicast/broadcast/unspecified noise.
        if parsed.dst.ip().is_multicast() || parsed.dst.ip().is_unspecified() {
            return;
        }
        match parsed.proto {
            6 => self.handle_tcp_packet(parsed.src, parsed.dst, parsed.tcp_flags, pkt, ctx, rt),
            17 => {
                let payload = parsed.payload.to_vec();
                self.handle_udp_packet(parsed.src, parsed.dst, payload, ctx, rt);
            }
            _ => {}
        }
    }

    fn handle_tcp_packet(
        &mut self,
        src: SocketAddr,
        dst: SocketAddr,
        flags: u8,
        pkt: Vec<u8>,
        ctx: &Arc<EngineContext>,
        rt: &tokio::runtime::Handle,
    ) {
        let key = (src, dst);
        let is_syn = (flags & 0x02) != 0 && (flags & 0x10) == 0;
        if is_syn && !self.tcp_sessions.contains_key(&key) {
            if self.tcp_sessions.len() >= MAX_TCP_SESSIONS {
                return;
            }
            let (proc_pid, proc_name, proc_path) = lookup_process_best_effort(src, dst);
            let outcome = evaluate_flow(ctx, &proc_name, &proc_path, dst, TransportProtocol::Tcp);
            let node = match &outcome.action {
                RuleAction::Proxy(id) => ctx.rules.snapshot().lookup_proxy(id),
                _ => None,
            };
            let nic = match &outcome.action {
                RuleAction::DirectNic(id) => Some(id.clone()),
                _ => outcome
                    .via_nic
                    .clone()
                    .or_else(|| node.as_ref().and_then(|n| n.bind_nic_id.clone())),
            };

            let record = build_record(
                proc_pid,
                &proc_name,
                &proc_path,
                TransportProtocol::Tcp,
                src,
                dst,
                &outcome,
                nic.as_deref(),
            );
            let protection = ctx.protection.load_full();
            let flow = ctx.telemetry.begin_flow(
                record,
                outcome.eval_ns,
                &outcome.action,
                protection.handle_direct_connections,
            );

            if matches!(outcome.action, RuleAction::Block) {
                flow.block();
                ctx.telemetry.mem_logs().push(
                    MemLogLevel::Warn,
                    MemLogCategory::Bypass,
                    if proc_name.is_empty() {
                        "tun"
                    } else {
                        &proc_name
                    },
                    format!("TUN TCP blocked -> {dst} [{}]", outcome.rule_name),
                );
                return;
            }

            // Open a dedicated smoltcp TCP listener for this intercepted destination endpoint.
            let mut sock = SmolTcpSocket::new(
                SmolTcpBuffer::new(vec![0u8; TCP_BUF_SIZE]),
                SmolTcpBuffer::new(vec![0u8; TCP_BUF_SIZE]),
            );
            let endpoint = IpEndpoint::new(dst.ip().into(), dst.port());
            if sock.listen(endpoint).is_err() {
                flow.fail();
                return;
            }
            let handle = self.sockets.add(sock);
            let (to_up_tx, to_up_rx) = mpsc::channel::<Vec<u8>>(64);
            let (from_up_tx, from_up_rx) = mpsc::channel::<Vec<u8>>(64);

            self.tcp_sessions.insert(
                key,
                TcpBridge {
                    handle,
                    to_upstream: to_up_tx,
                    from_upstream: from_up_rx,
                    pending_tx: VecDeque::new(),
                    upstream_closed: false,
                },
            );

            let ctx_clone = Arc::clone(ctx);
            let action = outcome.action.clone();
            let guard = self.guard;
            rt.spawn(async move {
                run_tcp_upstream(
                    ctx_clone, dst, action, node, nic, guard, flow, to_up_rx, from_up_tx,
                )
                .await;
            });
        }

        if self.tcp_sessions.contains_key(&key) {
            self.phy.rx_queue.push_back(pkt);
        }
    }

    fn pump_tcp_bridges(&mut self) {
        let mut dead = Vec::new();
        for (&key, bridge) in &mut self.tcp_sessions {
            let sock = self.sockets.get_mut::<SmolTcpSocket>(bridge.handle);

            // smoltcp RX -> upstream channel
            if sock.can_recv() {
                let mut buf = vec![0u8; 16_384];
                if let Ok(n) = sock.recv_slice(&mut buf) {
                    if n > 0 {
                        buf.truncate(n);
                        if bridge.to_upstream.try_send(buf).is_err() {
                            // Backpressure or closed upstream
                        }
                    }
                }
            }

            // upstream channel -> smoltcp TX
            while bridge.pending_tx.len() < TCP_BUF_SIZE {
                match bridge.from_upstream.try_recv() {
                    Ok(chunk) => bridge.pending_tx.extend(chunk),
                    Err(mpsc::error::TryRecvError::Empty) => break,
                    Err(mpsc::error::TryRecvError::Disconnected) => {
                        bridge.upstream_closed = true;
                        break;
                    }
                }
            }
            if sock.can_send() && !bridge.pending_tx.is_empty() {
                let (head, _) = bridge.pending_tx.as_slices();
                if let Ok(sent) = sock.send_slice(head) {
                    bridge.pending_tx.drain(..sent);
                }
            }
            if bridge.upstream_closed && bridge.pending_tx.is_empty() && sock.is_open() {
                sock.close();
            }

            if sock.state() == TcpState::Closed || (bridge.upstream_closed && !sock.is_active()) {
                dead.push(key);
            }
        }

        for key in dead {
            if let Some(bridge) = self.tcp_sessions.remove(&key) {
                self.sockets.remove(bridge.handle);
            }
        }
    }

    fn handle_udp_packet(
        &mut self,
        src: SocketAddr,
        dst: SocketAddr,
        payload: Vec<u8>,
        ctx: &Arc<EngineContext>,
        rt: &tokio::runtime::Handle,
    ) {
        let key = (src, dst);
        if let Some(existing) = self.udp_sessions.get_mut(&key) {
            existing.last_active = Instant::now();
            let _ = existing.tx.try_send(payload);
            return;
        }
        if self.udp_sessions.len() >= MAX_UDP_SESSIONS {
            return;
        }

        let dns = ctx.dns_cfg.load_full();
        if dst.port() == 443 && dns.quic_policy == QuicFallbackPolicy::DropUdp443ToForceTcp {
            return;
        }
        if dns.bypass_lan_multicast && FakeIpPool::is_multicast_or_link_local(dst.ip()) {
            return;
        }

        let (proc_pid, proc_name, proc_path) = lookup_udp_process_best_effort(src, dst);
        let outcome = evaluate_flow(ctx, &proc_name, &proc_path, dst, TransportProtocol::Udp);
        let protection = ctx.protection.load_full();
        let nic = match &outcome.action {
            RuleAction::DirectNic(id) => Some(id.clone()),
            _ => outcome.via_nic.clone(),
        };
        let record = build_record(
            proc_pid,
            &proc_name,
            &proc_path,
            TransportProtocol::Udp,
            src,
            dst,
            &outcome,
            nic.as_deref(),
        );
        let flow = ctx.telemetry.begin_flow(
            record,
            outcome.eval_ns,
            &outcome.action,
            protection.handle_direct_connections,
        );

        if matches!(outcome.action, RuleAction::Block) {
            flow.block();
            return;
        }

        let (tx, mut rx) = mpsc::channel::<Vec<u8>>(32);
        let _ = tx.try_send(payload);
        self.udp_sessions.insert(
            key,
            UdpSessionEntry {
                tx,
                last_active: Instant::now(),
            },
        );

        let reply_tx = self.udp_reply_tx.clone();
        let action = outcome.action.clone();
        let guard = self.guard;
        rt.spawn(async move {
            let bind_res = match &action {
                RuleAction::DirectNic(id) => bind_udp_interface(dst, id).await,
                _ => {
                    let any = if dst.is_ipv4() {
                        SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0))
                    } else {
                        SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0))
                    };
                    UdpSocket::bind(any).await.map_err(Into::into)
                }
            };
            let Ok(sock) = bind_res else {
                flow.fail();
                return;
            };
            if guard.protect(&sock, dst.is_ipv6()).is_err() {
                flow.fail();
                return;
            }
            if sock.connect(dst).await.is_err() {
                flow.fail();
                return;
            }
            let mut rbuf = vec![0u8; 65_535];
            loop {
                tokio::select! {
                    maybe_data = rx.recv() => {
                        let Some(data) = maybe_data else { break; };
                        if let Ok(n) = sock.send(&data).await {
                            flow.add_bytes(n as u64, 0);
                        } else {
                            break;
                        }
                    }
                    recv = tokio::time::timeout(UDP_IDLE_TIMEOUT, sock.recv(&mut rbuf)) => {
                        match recv {
                            Ok(Ok(n)) if n > 0 => {
                                flow.add_bytes(0, n as u64);
                                if let Some(pkt) = build_udp_packet(dst, src, &rbuf[..n]) {
                                    if reply_tx.send(pkt).await.is_err() {
                                        break;
                                    }
                                }
                            }
                            _ => break,
                        }
                    }
                }
            }
            flow.close();
        });
    }
}

/// The captured flow's source is the application's own socket, so its local
/// endpoint is `src` and its peer is `dst`. Windows reports the row while it
/// is still `SYN_SENT`, Linux reads `/proc`, macOS reads `libproc`.
fn lookup_process_best_effort(src: SocketAddr, dst: SocketAddr) -> (u32, String, String) {
    split(crate::process::lookup_tcp_owner(src, dst))
}

/// Same for a UDP datagram leaving the application at `src` for `dst`.
fn lookup_udp_process_best_effort(src: SocketAddr, dst: SocketAddr) -> (u32, String, String) {
    split(crate::process::lookup_udp_owner(src, dst))
}

fn split(found: Option<crate::process::RunningProcessInfo>) -> (u32, String, String) {
    match found {
        Some(p) => (p.pid, p.name, p.path),
        None => (0, String::new(), String::new()),
    }
}

fn evaluate_flow(
    ctx: &Arc<EngineContext>,
    proc_name: &str,
    proc_path: &str,
    dst: SocketAddr,
    proto: TransportProtocol,
) -> MatchOutcome {
    let dns = ctx.dns_cfg.load_full();
    if let Some(reason) = dns.check_auto_bypass(proc_name, proc_path, dst.port()) {
        let rule_name = match reason {
            AutoBypassReason::ProxyCore => "ProxyCore Auto-Bypass",
            AutoBypassReason::DnsCacheLoop => "Dnscache Loop Guard",
        };
        return MatchOutcome {
            rule_id: "auto-bypass".into(),
            rule_name: rule_name.into(),
            rule_source: RuleSource::LoopGuard,
            action: RuleAction::Direct,
            via_nic: None,
            preferred_engine: None,
            eval_ns: 0,
        };
    }
    let query = FlowQuery {
        process_name: proc_name,
        process_path: proc_path,
        dst_domain: None,
        dst_ip: Some(dst.ip()),
        dst_port: dst.port(),
        protocol: proto,
    };
    ctx.rules.evaluate(&query)
}

#[allow(clippy::too_many_arguments)]
fn build_record(
    pid: u32,
    proc_name: &str,
    proc_path: &str,
    protocol: TransportProtocol,
    src: SocketAddr,
    dst: SocketAddr,
    outcome: &MatchOutcome,
    nic: Option<&str>,
) -> ConnectionRecord {
    ConnectionRecord {
        id: next_tun_conn_id(),
        timestamp_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64,
        pid,
        process_name: if proc_name.is_empty() {
            "tun-client".into()
        } else {
            proc_name.to_owned()
        },
        process_path: proc_path.to_owned(),
        protocol,
        is_ipv6: dst.is_ipv6(),
        src_addr: src.to_string(),
        dst_host: dst.ip().to_string(),
        dst_ip: Some(dst.ip()),
        dst_port: dst.port(),
        rule_name: outcome.rule_name.clone(),
        rule_source: outcome.rule_source,
        action_label: outcome.action.summary(),
        engine_used: EngineMode::Tun,
        nic_name: nic.unwrap_or("System").to_owned(),
        up_bytes: 0,
        down_bytes: 0,
        rtt_ms: 0,
        lifetime_ms: 0,
        state: ConnectionState::Active,
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_tcp_upstream(
    ctx: Arc<EngineContext>,
    dst: SocketAddr,
    action: RuleAction,
    node: Option<ProxyNode>,
    nic: Option<String>,
    guard: OutboundGuard,
    flow: proxyfilter_core::telemetry::FlowGuard,
    mut to_upstream: mpsc::Receiver<Vec<u8>>,
    from_upstream: mpsc::Sender<Vec<u8>>,
) {
    let start = Instant::now();
    let stream_res =
        connect_upstream(&ctx, dst, &action, node.as_ref(), nic.as_deref(), guard).await;
    let Ok(upstream) = stream_res else {
        flow.fail();
        return;
    };
    flow.set_rtt_ms(start.elapsed().as_millis().min(u32::MAX as u128) as u32);

    let (mut reader, mut writer) = tokio::io::split(upstream);
    let flow_up = &flow;
    let up = async {
        while let Some(chunk) = to_upstream.recv().await {
            if writer.write_all(&chunk).await.is_err() {
                break;
            }
            flow_up.add_bytes(chunk.len() as u64, 0);
        }
        let _ = writer.shutdown().await;
    };
    let down = async {
        let mut buf = vec![0u8; 16_384];
        loop {
            match reader.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    flow_up.add_bytes(0, n as u64);
                    if from_upstream.send(buf[..n].to_vec()).await.is_err() {
                        break;
                    }
                }
            }
        }
    };
    let _ = tokio::join!(up, down);
    flow.close();
}

async fn connect_upstream(
    ctx: &Arc<EngineContext>,
    dst: SocketAddr,
    action: &RuleAction,
    node: Option<&ProxyNode>,
    nic: Option<&str>,
    guard: OutboundGuard,
) -> Result<TcpStream> {
    match action {
        RuleAction::Direct | RuleAction::DirectNic(_) => dial_raw(ctx, dst, nic, guard).await,
        RuleAction::Proxy(_) => {
            let proxy = node.context("缺少代理节点")?;
            ensure!(
                proxy.username.is_none() && proxy.password.is_none(),
                "上游节点暂不支持认证"
            );
            let host = proxy
                .host
                .strip_prefix('[')
                .and_then(|h| h.strip_suffix(']'))
                .unwrap_or(&proxy.host);
            let hop_addr = lookup_host((host, proxy.port))
                .await?
                .next()
                .context("无法解析代理节点地址")?;
            let nic = nic.or(proxy.bind_nic_id.as_deref());
            let mut stream = dial_raw(ctx, hop_addr, nic, guard).await?;
            match proxy.protocol {
                ProxyProtocol::Http => {
                    let target_auth = if dst.is_ipv6() {
                        format!("[{}]:{}", dst.ip(), dst.port())
                    } else {
                        dst.to_string()
                    };
                    let req =
                        format!("CONNECT {target_auth} HTTP/1.1\r\nHost: {target_auth}\r\n\r\n");
                    stream.write_all(req.as_bytes()).await?;
                    let mut reader = BufReader::new(stream);
                    let mut line = String::new();
                    reader.read_line(&mut line).await?;
                    ensure!(
                        line.starts_with("HTTP/1.1 200") || line.starts_with("HTTP/1.0 200"),
                        "HTTP 上游拒绝 TUN CONNECT: {}",
                        line.trim()
                    );
                    loop {
                        line.clear();
                        let n = reader.read_line(&mut line).await?;
                        if n == 0 || line == "\r\n" {
                            break;
                        }
                    }
                    Ok(reader.into_inner())
                }
                ProxyProtocol::Socks5 => {
                    socks5_handshake(&mut stream, dst).await?;
                    Ok(stream)
                }
                _ => bail!("TUN 引擎暂不支持该上游代理协议"),
            }
        }
        _ => bail!("不支持的 TUN 路由动作"),
    }
}

async fn dial_raw(
    ctx: &Arc<EngineContext>,
    target: SocketAddr,
    nic: Option<&str>,
    guard: OutboundGuard,
) -> Result<TcpStream> {
    let sock = if target.is_ipv4() {
        TcpSocket::new_v4()?
    } else {
        TcpSocket::new_v6()?
    };
    // Without the guard this socket would be routed back into the TUN adapter.
    guard
        .protect(&sock, target.is_ipv6())
        .context("无法为 TUN 出站连接设置防回环标记")?;
    if let Some(id) = nic {
        bind_tcp_interface(&sock, target, id).await?;
    }
    let stream = tokio::time::timeout(Duration::from_secs(15), sock.connect(target)).await??;
    ctx.loop_guard.register_outbound_socket(OutboundFiveTuple {
        proto: TransportProtocol::Tcp,
        local: stream.local_addr()?,
        remote: stream.peer_addr()?,
    });
    Ok(stream)
}

async fn socks5_handshake(stream: &mut TcpStream, dst: SocketAddr) -> Result<()> {
    stream.write_all(&[5, 1, 0]).await?;
    let mut method = [0u8; 2];
    stream.read_exact(&mut method).await?;
    ensure!(method == [5, 0], "SOCKS5 上游拒绝无认证握手");

    let mut req = vec![5, 1, 0];
    match dst {
        SocketAddr::V4(v4) => {
            req.push(1);
            req.extend_from_slice(&v4.ip().octets());
        }
        SocketAddr::V6(v6) => {
            req.push(4);
            req.extend_from_slice(&v6.ip().octets());
        }
    }
    req.extend_from_slice(&dst.port().to_be_bytes());
    stream.write_all(&req).await?;

    let mut head = [0u8; 4];
    stream.read_exact(&mut head).await?;
    ensure!(
        head[0] == 5 && head[1] == 0,
        "SOCKS5 上游连接失败 ({})",
        head[1]
    );
    let skip = match head[3] {
        1 => 4 + 2,
        4 => 16 + 2,
        3 => (stream.read_u8().await? as usize) + 2,
        _ => bail!("无效的 SOCKS5 响应地址类型"),
    };
    let mut discard = vec![0u8; skip];
    stream.read_exact(&mut discard).await?;
    Ok(())
}

/// Drive `TunStack` in a dedicated loop until `shutdown` becomes `true`.
pub fn run_stack_loop(
    device: Arc<dyn TunDevice>,
    cfg: TunConfig,
    ctx_swap: Arc<ArcSwap<EngineContext>>,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
    rt: tokio::runtime::Handle,
) {
    let mut stack = TunStack::new(&cfg);
    while !*shutdown.borrow_and_update() {
        let ctx = ctx_swap.load_full();
        let count = stack.step(device.as_ref(), &ctx, &rt);
        if count == 0 {
            device.wait_readable(Duration::from_millis(5));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tun::device::MockTunDevice;
    use crate::LoopGuard;
    use arc_swap::ArcSwap;
    use proxyfilter_core::{
        AdvancedProtectionConfig, DnsAndLeakConfig, RuleEngine, TelemetryStore,
    };

    fn make_ctx(default_action: RuleAction, dns_cfg: DnsAndLeakConfig) -> Arc<EngineContext> {
        Arc::new(EngineContext {
            rules: Arc::new(RuleEngine::new(vec![], vec![], default_action)),
            telemetry: Arc::new(TelemetryStore::new()),
            loop_guard: Arc::new(LoopGuard::new()),
            dns_cfg: Arc::new(ArcSwap::from_pointee(dns_cfg)),
            protection: Arc::new(ArcSwap::from_pointee(AdvancedProtectionConfig::default())),
            mixed_listen_addr: "127.0.0.1:0".into(),
            tun_name: "mock-tun0".into(),
            tun_mtu: 1500,
        })
    }

    fn craft_ipv4_tcp_syn(src: Ipv4Addr, sport: u16, dst: Ipv4Addr, dport: u16) -> Vec<u8> {
        let mut pkt = vec![0u8; 40];
        pkt[0] = 0x45;
        pkt[2..4].copy_from_slice(&40u16.to_be_bytes());
        pkt[8] = 64;
        pkt[9] = 6; // TCP
        pkt[12..16].copy_from_slice(&src.octets());
        pkt[16..20].copy_from_slice(&dst.octets());
        let ip_csum = internet_checksum(0, &pkt[..20]);
        pkt[10..12].copy_from_slice(&ip_csum.to_be_bytes());

        pkt[20..22].copy_from_slice(&sport.to_be_bytes());
        pkt[22..24].copy_from_slice(&dport.to_be_bytes());
        pkt[24..28].copy_from_slice(&1000u32.to_be_bytes()); // seq
        pkt[32] = 0x50; // data offset = 5 (20 bytes)
        pkt[33] = 0x02; // SYN
        pkt[34..36].copy_from_slice(&65535u16.to_be_bytes()); // window

        let mut pseudo = 0u32;
        for c in src.octets().as_chunks::<2>().0 {
            pseudo += u32::from(u16::from_be_bytes(*c));
        }
        for c in dst.octets().as_chunks::<2>().0 {
            pseudo += u32::from(u16::from_be_bytes(*c));
        }
        pseudo += 6u32 + 20u32;
        let tcp_csum = internet_checksum(pseudo, &pkt[20..40]);
        pkt[36..38].copy_from_slice(&tcp_csum.to_be_bytes());
        pkt
    }

    #[tokio::test]
    async fn smoltcp_responds_syn_ack_for_allowed_tcp_flow() {
        let cfg = TunConfig::default();
        let mock = MockTunDevice::new(1500);
        let ctx = make_ctx(RuleAction::Direct, DnsAndLeakConfig::default());
        let mut stack = TunStack::new(&cfg);

        let syn = craft_ipv4_tcp_syn(
            Ipv4Addr::new(198, 18, 0, 2),
            51234,
            Ipv4Addr::new(198, 18, 0, 99),
            443,
        );
        mock.inject_from_host(syn);
        stack.step(&mock, &ctx, &tokio::runtime::Handle::current());

        let reply = mock.take_to_host().expect("smoltcp must emit SYN-ACK");
        let parsed = parse_ip_packet(&reply).unwrap();
        assert_eq!(parsed.proto, 6);
        assert_eq!(parsed.src, SocketAddr::from(([198, 18, 0, 99], 443)));
        assert_eq!(parsed.dst, SocketAddr::from(([198, 18, 0, 2], 51234)));
        assert_eq!(parsed.tcp_flags & 0x12, 0x12, "SYN+ACK flags must be set");
    }

    #[tokio::test]
    async fn blocked_rule_drops_syn_and_records_tun_telemetry() {
        let cfg = TunConfig::default();
        let mock = MockTunDevice::new(1500);
        let ctx = make_ctx(RuleAction::Block, DnsAndLeakConfig::default());
        let mut stack = TunStack::new(&cfg);

        let syn = craft_ipv4_tcp_syn(
            Ipv4Addr::new(198, 18, 0, 2),
            51235,
            Ipv4Addr::new(203, 0, 113, 10),
            80,
        );
        mock.inject_from_host(syn);
        stack.step(&mock, &ctx, &tokio::runtime::Handle::current());

        assert!(
            mock.take_to_host().is_none(),
            "blocked SYN must not get SYN-ACK"
        );
        let snap = ctx.telemetry.snapshot(5);
        assert_eq!(snap.blocked_connections, 1);
        assert_eq!(snap.recent_connections[0].engine_used, EngineMode::Tun);
    }

    #[tokio::test]
    async fn udp_packet_relays_to_real_loopback_echo_server_and_returns_valid_packet() {
        let echo = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let echo_addr = echo.local_addr().unwrap();
        let echo_task = tokio::spawn(async move {
            let mut buf = [0u8; 64];
            let (n, peer) = echo.recv_from(&mut buf).await.unwrap();
            echo.send_to(&buf[..n], peer).await.unwrap();
        });

        let cfg = TunConfig::default();
        let mock = MockTunDevice::new(1500);
        let ctx = make_ctx(RuleAction::Direct, DnsAndLeakConfig::default());
        let mut stack = TunStack::new(&cfg);

        let src = SocketAddr::from(([198, 18, 0, 2], 40000));
        let req = build_udp_packet(src, echo_addr, b"tun-udp-ok").unwrap();
        mock.inject_from_host(req);

        let handle = tokio::runtime::Handle::current();
        let mut reply = None;
        for _ in 0..40 {
            stack.step(&mock, &ctx, &handle);
            if let Some(pkt) = mock.take_to_host() {
                reply = Some(pkt);
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        echo_task.await.unwrap();

        let reply_pkt = reply.expect("expected echoed UDP packet from TUN stack");
        let parsed = parse_ip_packet(&reply_pkt).unwrap();
        assert_eq!(parsed.proto, 17);
        assert_eq!(parsed.src, echo_addr);
        assert_eq!(parsed.dst, src);
        assert_eq!(parsed.payload, b"tun-udp-ok");
    }

    #[tokio::test]
    async fn quic_drop_policy_drops_udp_443_in_tun_stack() {
        let cfg = TunConfig::default();
        let mock = MockTunDevice::new(1500);
        let dns = DnsAndLeakConfig {
            quic_policy: QuicFallbackPolicy::DropUdp443ToForceTcp,
            ..Default::default()
        };
        let ctx = make_ctx(RuleAction::Direct, dns);
        let mut stack = TunStack::new(&cfg);

        let pkt = build_udp_packet(
            SocketAddr::from(([198, 18, 0, 2], 40001)),
            SocketAddr::from(([1, 1, 1, 1], 443)),
            b"quic-init",
        )
        .unwrap();
        mock.inject_from_host(pkt);
        stack.step(&mock, &ctx, &tokio::runtime::Handle::current());
        assert_eq!(ctx.telemetry.snapshot(5).total_connections, 0);
    }
}
