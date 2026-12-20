//! L8: ProxyBridge-inspired Windows WinDivert 2.2 transparent TCP/UDP engine.
//!
//! Dynamically loads WHQL-signed `WinDivert.dll` + `WinDivert64.sys`/`WinDivert32.sys`,
//! maintains a lock-free 65536-port decision bitmap for zero-lock direct pass-through,
//! redirects intercepted TCP/UDP flows via NAT to an internal local relay with strict
//! peer verification, and cleanly unwinds via `WinDivertShutdown`/`WinDivertClose`.

#[cfg(windows)]
pub mod ffi;
pub mod nat;

use crate::os_compat::{assess_engine, probe_host, ReadinessLevel};
use crate::{EngineCapabilities, EngineContext, EngineStatus, TrafficEngine};
use anyhow::{bail, Result};
#[cfg(windows)]
use anyhow::{ensure, Context};
#[cfg(windows)]
use arc_swap::ArcSwap;
#[cfg(windows)]
use nat::{DivertedFlowTable, PortDecisionBitmap};
use parking_lot::Mutex;
use proxyfilter_core::{EngineMode, ImplementationStage};
#[cfg(windows)]
use proxyfilter_core::{MemLogCategory, MemLogLevel};
use std::net::SocketAddr;
#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
#[cfg(windows)]
use std::thread::JoinHandle;
#[cfg(windows)]
use tokio::sync::watch;

#[cfg(windows)]
struct RunningWinDivert {
    ctx_swap: Arc<ArcSwap<EngineContext>>,
    bitmap: Arc<PortDecisionBitmap>,
    handle: Arc<ffi::WinDivertHandle>,
    running: Arc<AtomicBool>,
    shutdown: watch::Sender<bool>,
    decision_tx: std::sync::mpsc::Sender<win_worker::DecisionEvent>,
    packet_thread: JoinHandle<()>,
    decision_thread: JoinHandle<()>,
    relay_thread: JoinHandle<()>,
    /// Final IPv4 relay port (never 0; the v6 relay shares it once bound).
    tcp_relay_port: u16,
    udp_relay_port: u16,
    /// Listener addresses published to LoopGuard at startup.
    registered_listeners: Vec<SocketAddr>,
}

/// Bounded per-flow packet queue that coalesces concurrent owner lookups.
///
/// Shared across platforms so unit tests verify deduplication and bounds even
/// without the Windows-only WinDivert driver.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
struct PendingOwnerQueue<P> {
    entries: std::collections::HashMap<(u8, SocketAddr, SocketAddr), std::collections::VecDeque<P>>,
    max_flows: usize,
    max_per_flow: usize,
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
impl<P> PendingOwnerQueue<P> {
    fn new(max_flows: usize, max_per_flow: usize) -> Self {
        Self {
            entries: std::collections::HashMap::new(),
            max_flows,
            max_per_flow,
        }
    }

    /// Returns `true` when this packet opened a new pending entry and the caller
    /// should launch one background owner lookup for `key`.
    fn enqueue(&mut self, key: (u8, SocketAddr, SocketAddr), pkt: P) -> bool {
        if let Some(waiting) = self.entries.get_mut(&key) {
            if waiting.len() < self.max_per_flow {
                waiting.push_back(pkt);
            }
            return false;
        }
        if self.entries.len() >= self.max_flows {
            return false;
        }
        let mut waiting = std::collections::VecDeque::with_capacity(1);
        waiting.push_back(pkt);
        self.entries.insert(key, waiting);
        true
    }

    fn take(&mut self, key: &(u8, SocketAddr, SocketAddr)) -> std::collections::VecDeque<P> {
        self.entries.remove(key).unwrap_or_default()
    }
}

/// Real ProxyBridge-style WinDivert 2.2 transparent interception engine (L8).
pub struct WinDivertEngine {
    #[cfg(windows)]
    state: Mutex<Option<RunningWinDivert>>,
    #[cfg(not(windows))]
    _state: Mutex<()>,
}

impl Default for WinDivertEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl WinDivertEngine {
    pub fn new() -> Self {
        Self {
            #[cfg(windows)]
            state: Mutex::new(None),
            #[cfg(not(windows))]
            _state: Mutex::new(()),
        }
    }

    fn verify_prerequisites() -> Result<()> {
        let env = probe_host(None);
        let readiness = assess_engine(EngineMode::WinDivert, &env);
        match readiness.level {
            ReadinessLevel::Ready => Ok(()),
            _ => {
                if let Some(hint) = readiness.search_hint {
                    bail!("WinDivert 引擎未就绪：{}（{}）", readiness.reason, hint);
                }
                bail!("WinDivert 引擎未就绪：{}", readiness.reason);
            }
        }
    }
}

impl Drop for WinDivertEngine {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

impl TrafficEngine for WinDivertEngine {
    fn mode(&self) -> EngineMode {
        EngineMode::WinDivert
    }

    fn name(&self) -> &'static str {
        "Windows WinDivert 透明包拦截引擎 (ProxyBridge 架构)"
    }

    fn stage(&self) -> ImplementationStage {
        if cfg!(all(windows, not(target_arch = "aarch64"))) {
            ImplementationStage::Real
        } else {
            ImplementationStage::PreRegisteredStub
        }
    }

    fn capabilities(&self) -> EngineCapabilities {
        let supported = cfg!(all(windows, not(target_arch = "aarch64")));
        EngineCapabilities {
            tcp: supported,
            udp: supported,
            process_attribution: supported,
            requires_admin: true,
            requires_driver: true,
        }
    }

    fn status(&self) -> EngineStatus {
        #[cfg(windows)]
        {
            match self.state.lock().as_ref() {
                Some(run)
                    if run.packet_thread.is_finished()
                        || run.decision_thread.is_finished()
                        || run.relay_thread.is_finished() =>
                {
                    EngineStatus::Degraded
                }
                Some(_) => EngineStatus::Running,
                None => EngineStatus::Stopped,
            }
        }
        #[cfg(not(windows))]
        {
            EngineStatus::Stopped
        }
    }

    fn prepare(&self, _ctx: Arc<EngineContext>) -> Result<()> {
        #[cfg(windows)]
        {
            ensure!(self.state.lock().is_none(), "WinDivert 引擎已在运行");
        }
        Self::verify_prerequisites()
    }

    fn start(&self, ctx: Arc<EngineContext>) -> Result<()> {
        #[cfg(windows)]
        {
            let mut guard = self.state.lock();
            ensure!(guard.is_none(), "WinDivert 引擎已在运行");
            Self::verify_prerequisites()?;

            // Bind ephemeral local relay sockets on BOTH families before opening the
            // WinDivert filter. std binds `[::]` with IPV6_V6ONLY on Windows, so a v4
            // socket and a v6 socket can share the same port; each family is then
            // delivered to its own listener. Both relays use one port per protocol so
            // the packet filter and the return-leg rewrite only need a single number.
            let relay = win_worker::RelaySockets::bind()?;
            let tcp_relay_port = relay.tcp_port;
            let udp_relay_port = relay.udp_port;
            // Publish relay endpoints before any upstream can be dialed so the
            // LoopGuard refuses a proxy hop aimed back at our own relay ports.
            // Both families share a port; register the v4 wildcard plus the v6
            // wildcard so loopback aliases are covered by `targets_listener`.
            let loop_guard = Arc::clone(&ctx.loop_guard);
            let tcp4_addr = relay.tcp4.local_addr()?;
            let tcp6_addr = relay.tcp6.local_addr()?;
            let udp4_addr = relay.udp4.local_addr()?;
            let udp6_addr = relay.udp6.local_addr()?;
            let registered_listeners = vec![tcp4_addr, tcp6_addr, udp4_addr, udp6_addr];
            for addr in &registered_listeners {
                loop_guard.register_listener(*addr);
            }

            let filter = nat::build_divert_filter(tcp_relay_port, udp_relay_port);
            let handle = match ffi::WinDivertHandle::open(&filter, 0) {
                Ok(handle) => Arc::new(handle),
                Err(err) => {
                    for addr in &registered_listeners {
                        loop_guard.unregister_listener(*addr);
                    }
                    return Err(err);
                }
            };

            let ctx_swap = Arc::new(ArcSwap::from(Arc::clone(&ctx)));
            let bitmap = Arc::new(PortDecisionBitmap::new());
            let flows = Arc::new(DivertedFlowTable::new());
            let running = Arc::new(AtomicBool::new(true));
            let (shutdown, rx) = watch::channel(false);
            let (udp_tx, udp_rx) =
                tokio::sync::mpsc::channel::<win_worker::DivertedUdpDatagram>(512);
            let (decision_tx, decision_rx) =
                std::sync::mpsc::channel::<win_worker::DecisionEvent>();
            let queued_pkts = Arc::new(std::sync::atomic::AtomicUsize::new(0));

            let dec_handle = Arc::clone(&handle);
            let dec_ctx = Arc::clone(&ctx_swap);
            let dec_bitmap = Arc::clone(&bitmap);
            let dec_flows = Arc::clone(&flows);
            let dec_tx = decision_tx.clone();
            let dec_queued = Arc::clone(&queued_pkts);
            let dec_udp_tx = udp_tx.clone();
            let decision_thread = match std::thread::Builder::new()
                .name("windivert-decision".into())
                .spawn(move || {
                    win_worker::decision_loop(
                        dec_handle,
                        dec_ctx,
                        dec_bitmap,
                        dec_flows,
                        tcp_relay_port,
                        dec_udp_tx,
                        dec_tx,
                        decision_rx,
                        dec_queued,
                    );
                }) {
                Ok(handle) => handle,
                Err(err) => {
                    handle.shutdown();
                    for addr in &registered_listeners {
                        loop_guard.unregister_listener(*addr);
                    }
                    return Err(err.into());
                }
            };

            let pkt_handle = Arc::clone(&handle);
            let pkt_ctx = Arc::clone(&ctx_swap);
            let pkt_bitmap = Arc::clone(&bitmap);
            let pkt_flows = Arc::clone(&flows);
            let pkt_running = Arc::clone(&running);
            let pkt_decision_tx = decision_tx.clone();
            let pkt_queued = Arc::clone(&queued_pkts);

            let packet_thread = match std::thread::Builder::new()
                .name("windivert-packet-loop".into())
                .spawn(move || {
                    win_worker::packet_loop(
                        pkt_handle,
                        pkt_ctx,
                        pkt_bitmap,
                        pkt_flows,
                        pkt_running,
                        tcp_relay_port,
                        udp_relay_port,
                        pkt_decision_tx,
                        pkt_queued,
                    );
                }) {
                Ok(handle) => handle,
                Err(err) => {
                    running.store(false, Ordering::Release);
                    handle.shutdown();
                    let _ = decision_tx.send(win_worker::DecisionEvent::Shutdown);
                    let _ = decision_thread.join();
                    for addr in &registered_listeners {
                        loop_guard.unregister_listener(*addr);
                    }
                    return Err(err.into());
                }
            };

            let relay_handle = Arc::clone(&handle);
            let relay_ctx = Arc::clone(&ctx_swap);
            let relay_flows = Arc::clone(&flows);
            let relay_thread = match std::thread::Builder::new()
                .name("windivert-relay-loop".into())
                .spawn(move || {
                    win_worker::relay_loop(relay, relay_handle, relay_ctx, relay_flows, udp_rx, rx);
                }) {
                Ok(handle) => handle,
                Err(err) => {
                    running.store(false, Ordering::Release);
                    handle.shutdown();
                    let _ = decision_tx.send(win_worker::DecisionEvent::Shutdown);
                    for addr in &registered_listeners {
                        loop_guard.unregister_listener(*addr);
                    }
                    let _ = packet_thread.join();
                    let _ = decision_thread.join();
                    return Err(err.into());
                }
            };

            ctx.telemetry.mem_logs().push(
                MemLogLevel::Info,
                MemLogCategory::Engine,
                "windivert",
                format!(
                    "Started WinDivert transparent engine (TCP relay :{tcp_relay_port}, UDP relay :{udp_relay_port})"
                ),
            );

            *guard = Some(RunningWinDivert {
                ctx_swap,
                bitmap,
                handle,
                running,
                shutdown,
                decision_tx,
                packet_thread,
                decision_thread,
                relay_thread,
                tcp_relay_port,
                udp_relay_port,
                registered_listeners,
            });
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = ctx;
            bail!("WinDivert 透明拦截引擎仅支持 Windows (x64/x86) 平台")
        }
    }

    fn replace_context(&self, ctx: Arc<EngineContext>) -> Result<()> {
        #[cfg(windows)]
        {
            let guard = self.state.lock();
            let run = guard.as_ref().context("WinDivert 引擎尚未启动")?;
            ensure!(
                !run.packet_thread.is_finished()
                    && !run.decision_thread.is_finished()
                    && !run.relay_thread.is_finished(),
                "WinDivert 工作线程已退出"
            );
            run.ctx_swap.store(ctx);
            run.bitmap.clear_direct();
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = ctx;
            bail!("WinDivert 引擎仅支持 Windows 平台")
        }
    }

    fn on_rules_reloaded(&self, _rule_version: u64) -> Result<()> {
        #[cfg(windows)]
        {
            if let Some(run) = self.state.lock().as_ref() {
                run.bitmap.clear_direct();
            }
        }
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        #[cfg(windows)]
        {
            let Some(run) = self.state.lock().take() else {
                return Ok(());
            };
            let telemetry = run.ctx_swap.load().telemetry.clone();
            let tcp_p = run.tcp_relay_port;
            let udp_p = run.udp_relay_port;
            run.running.store(false, Ordering::Release);
            run.handle.shutdown();
            let _ = run.decision_tx.send(win_worker::DecisionEvent::Shutdown);
            let _ = run.shutdown.send(true);
            let _ = run.packet_thread.join();
            let _ = run.decision_thread.join();
            let _ = run.relay_thread.join();
            let loop_guard = Arc::clone(&run.ctx_swap.load().loop_guard);
            for addr in &run.registered_listeners {
                loop_guard.unregister_listener(*addr);
            }
            drop(run.handle);
            telemetry.mem_logs().push(
                MemLogLevel::Info,
                MemLogCategory::Engine,
                "windivert",
                format!("Stopped WinDivert engine (relays :{tcp_p}/:{udp_p} closed cleanly)"),
            );
            Ok(())
        }
        #[cfg(not(windows))]
        {
            Ok(())
        }
    }
}

#[cfg(windows)]
mod win_worker {
    use super::ffi::{WinDivertAddress, WinDivertHandle};
    use super::nat::{
        action_fails_closed, build_udp_reply_packet, inspect_packet, relay_peer_matches,
        rewrite_outbound_to_relay, rewrite_relay_reply_to_client, DivertedFlow, DivertedFlowTable,
        FlowKey, PortDecisionBitmap, UdpFlowKey,
    };
    use crate::mixed::udp::wire;
    use crate::nic::{bind_tcp_interface_or_fallback, bind_udp_interface_or_fallback};
    use crate::upstream::{shadowsocks, socks5, Credentials, UpstreamStream};
    use crate::{EngineContext, OutboundFiveTuple};
    use anyhow::{bail, ensure, Context, Result};
    use arc_swap::ArcSwap;
    use parking_lot::RwLock;
    use proxyfilter_core::{
        ConnectionRecord, ConnectionState, EngineMode, FlowQuery, MatchOutcome, NicMissingPolicy,
        ProxyNode, ProxyProtocol, RuleAction, RuleSource, TransportProtocol, UpstreamRoute,
    };
    use std::collections::HashMap;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, UdpSocket};
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
    use tokio::io::AsyncReadExt;
    use tokio::net::{lookup_host, TcpSocket, TcpStream};
    use tokio::sync::{mpsc, watch};

    struct ActiveTcpGuard(Arc<AtomicUsize>);
    impl Drop for ActiveTcpGuard {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::AcqRel);
        }
    }

    pub(crate) struct DivertedUdpDatagram {
        pub(crate) flow: DivertedFlow,
        pub(crate) payload: Vec<u8>,
        pub(crate) reply_addr: WinDivertAddress,
    }

    #[derive(Clone)]
    struct UdpSessionEntry {
        id: u64,
        tx: mpsc::Sender<(Vec<u8>, WinDivertAddress)>,
    }

    fn next_udp_session_id() -> u64 {
        static NEXT_UDP_SESSION_ID: AtomicU64 = AtomicU64::new(1);
        NEXT_UDP_SESSION_ID.fetch_add(1, Ordering::Relaxed)
    }

    fn next_divert_conn_id() -> u64 {
        static NEXT_ID: AtomicU64 = AtomicU64::new(800_000);
        NEXT_ID.fetch_add(1, Ordering::Relaxed)
    }

    /// Owns one IPv4 and one IPv6 relay socket per protocol, both bound to the
    /// same port. Rust/Windows binds `[::]` with `IPV6_V6ONLY=1`, so the two
    /// binds coexist. Keeping the families separate means each socket emits
    /// packets in its native family: the packet loop's Leg 2 NAT rewrite can
    /// restore the original IPv4 or IPv6 source without header conversion.
    pub(crate) struct RelaySockets {
        pub(crate) tcp4: TcpListener,
        pub(crate) tcp6: TcpListener,
        pub(crate) udp4: UdpSocket,
        pub(crate) udp6: UdpSocket,
        pub(crate) tcp_port: u16,
        pub(crate) udp_port: u16,
    }

    impl RelaySockets {
        pub(crate) fn bind() -> Result<Self> {
            let tcp4 = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0))
                .context("无法绑定 WinDivert IPv4 TCP 中继端口")?;
            let tcp_port = tcp4.local_addr()?.port();
            let tcp6 = TcpListener::bind((Ipv6Addr::UNSPECIFIED, tcp_port))
                .context("无法绑定 WinDivert IPv6 TCP 中继端口")?;
            let udp4 = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
                .context("无法绑定 WinDivert IPv4 UDP 中继端口")?;
            let udp_port = udp4.local_addr()?.port();
            let udp6 = UdpSocket::bind((Ipv6Addr::UNSPECIFIED, udp_port))
                .context("无法绑定 WinDivert IPv6 UDP 中继端口")?;
            tcp4.set_nonblocking(true)?;
            tcp6.set_nonblocking(true)?;
            udp4.set_nonblocking(true)?;
            udp6.set_nonblocking(true)?;
            Ok(Self {
                tcp4,
                tcp6,
                udp4,
                udp6,
                tcp_port,
                udp_port,
            })
        }
    }

    const MAX_QUEUED_DECISION_PKTS: usize = 1024;
    const MAX_PENDING_OWNER_FLOWS: usize = 512;
    const MAX_PENDING_PKTS_PER_FLOW: usize = 8;

    pub(crate) struct PendingPacket {
        pub(crate) meta: super::nat::PacketMeta,
        pub(crate) bytes: Vec<u8>,
        pub(crate) addr: WinDivertAddress,
    }

    pub(crate) enum DecisionEvent {
        Packet(PendingPacket),
        Owner(
            (u8, SocketAddr, SocketAddr),
            Option<crate::process::RunningProcessInfo>,
        ),
        Shutdown,
    }

    #[allow(clippy::too_many_arguments)]
    pub fn packet_loop(
        handle: Arc<WinDivertHandle>,
        ctx_swap: Arc<ArcSwap<EngineContext>>,
        bitmap: Arc<PortDecisionBitmap>,
        flows: Arc<DivertedFlowTable>,
        running: Arc<AtomicBool>,
        tcp_relay_port: u16,
        udp_relay_port: u16,
        decision_tx: std::sync::mpsc::Sender<DecisionEvent>,
        queued_pkts: Arc<AtomicUsize>,
    ) {
        let mut buf = vec![0u8; 65_535];
        let mut addr = WinDivertAddress::default();
        let mut consecutive_errors = 0u32;

        while running.load(Ordering::Acquire) {
            let Ok(len) = handle.recv(&mut buf, &mut addr) else {
                if !running.load(Ordering::Acquire) {
                    break;
                }
                consecutive_errors = consecutive_errors.saturating_add(1);
                if consecutive_errors >= 64 {
                    tracing::warn!(
                        errors = consecutive_errors,
                        "WinDivert recv failed repeatedly; stopping packet loop"
                    );
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
                continue;
            };
            consecutive_errors = 0;
            let pkt = &mut buf[..len];
            let Some(meta) = inspect_packet(pkt) else {
                let _ = handle.send(pkt, &mut addr, false);
                continue;
            };

            // Leg 2: Return packets emitted by our own local relay back to original application.
            if (meta.proto == 6 && meta.src.port() == tcp_relay_port)
                || (meta.proto == 17 && meta.src.port() == udp_relay_port)
            {
                let key = FlowKey {
                    proto: meta.proto,
                    is_ipv6: meta.is_ipv6,
                    src_ip: meta.dst.ip().to_canonical(),
                    src_port: meta.dst.port(),
                };
                if let Some(flow) = flows.get_and_touch(&key) {
                    if rewrite_relay_reply_to_client(pkt, flow.orig_dst) {
                        addr.set_outbound(false);
                        addr.set_impostor(true);
                        addr.mark_checksums_valid();
                        let _ = handle.send(pkt, &mut addr, true);
                        continue;
                    }
                }
                let _ = handle.send(pkt, &mut addr, false);
                continue;
            }

            // Never divert loopback, multicast, unspecified, link-local, or broadcast traffic.
            let bypass_lan = ctx_swap.load().dns_cfg.load().bypass_lan_multicast;
            if meta.dst.ip().is_loopback()
                || meta.dst.ip().is_multicast()
                || meta.dst.ip().is_unspecified()
                || (bypass_lan && proxyfilter_core::is_multicast_or_link_local(meta.dst.ip()))
            {
                let _ = handle.send(pkt, &mut addr, false);
                continue;
            }

            // Fast-path: 1 atomic load for already-decided direct TCP source ports!
            if meta.proto == 6 {
                let is_syn = (meta.tcp_flags & 0x02) != 0 && (meta.tcp_flags & 0x10) == 0;
                let is_fin_rst = (meta.tcp_flags & 0x05) != 0;
                if !is_syn {
                    if let Some(is_direct) = bitmap.lookup(meta.src.port(), meta.is_ipv6) {
                        if is_direct {
                            if is_fin_rst {
                                bitmap.clear_port(meta.src.port(), meta.is_ipv6);
                            }
                            let _ = handle.send(pkt, &mut addr, false);
                            continue;
                        }
                        // Established intercepted TCP flow -> redirect to local TCP relay.
                        flows.touch(&FlowKey {
                            proto: 6,
                            is_ipv6: meta.is_ipv6,
                            src_ip: meta.src.ip().to_canonical(),
                            src_port: meta.src.port(),
                        });
                        if rewrite_outbound_to_relay(pkt, tcp_relay_port).is_some() {
                            addr.set_outbound(false);
                            addr.set_impostor(true);
                            addr.mark_checksums_valid();
                            let _ = handle.send(pkt, &mut addr, true);
                            continue;
                        }
                    }
                }
            }

            // Offload process-table lookup and rule evaluation off the packet hot path.
            if queued_pkts.load(Ordering::Acquire) >= MAX_QUEUED_DECISION_PKTS {
                continue;
            }
            queued_pkts.fetch_add(1, Ordering::AcqRel);
            if decision_tx
                .send(DecisionEvent::Packet(PendingPacket {
                    meta,
                    bytes: pkt.to_vec(),
                    addr,
                }))
                .is_err()
            {
                queued_pkts.fetch_sub(1, Ordering::AcqRel);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn decision_loop(
        handle: Arc<WinDivertHandle>,
        ctx_swap: Arc<ArcSwap<EngineContext>>,
        bitmap: Arc<PortDecisionBitmap>,
        flows: Arc<DivertedFlowTable>,
        tcp_relay_port: u16,
        udp_tx: mpsc::Sender<DivertedUdpDatagram>,
        owner_tx: std::sync::mpsc::Sender<DecisionEvent>,
        rx: std::sync::mpsc::Receiver<DecisionEvent>,
        queued_pkts: Arc<AtomicUsize>,
    ) {
        let self_pid = std::process::id();
        let mut pending = super::PendingOwnerQueue::<PendingPacket>::new(
            MAX_PENDING_OWNER_FLOWS,
            MAX_PENDING_PKTS_PER_FLOW,
        );

        while let Ok(event) = rx.recv() {
            match event {
                DecisionEvent::Shutdown => break,
                DecisionEvent::Packet(pkt) => {
                    queued_pkts.fetch_sub(1, Ordering::AcqRel);
                    let key = (pkt.meta.proto, pkt.meta.src, pkt.meta.dst);
                    let transport = if pkt.meta.proto == 6 {
                        TransportProtocol::Tcp
                    } else {
                        TransportProtocol::Udp
                    };
                    if pending.enqueue(key, pkt) {
                        let tx = owner_tx.clone();
                        crate::process::resolver::resolve_with(
                            (transport, key.1, key.2),
                            move |owner| {
                                let _ = tx.send(DecisionEvent::Owner(key, owner));
                            },
                        );
                    }
                }
                DecisionEvent::Owner(key, owner) => {
                    let mut packets = pending.take(&key);
                    let Some(first) = packets.pop_front() else {
                        continue;
                    };
                    dispatch_resolved_flow(
                        first,
                        packets,
                        owner,
                        self_pid,
                        &handle,
                        &ctx_swap,
                        &bitmap,
                        &flows,
                        tcp_relay_port,
                        &udp_tx,
                    );
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn dispatch_resolved_flow(
        mut first: PendingPacket,
        rest: std::collections::VecDeque<PendingPacket>,
        owner: Option<crate::process::RunningProcessInfo>,
        self_pid: u32,
        handle: &WinDivertHandle,
        ctx_swap: &ArcSwap<EngineContext>,
        bitmap: &PortDecisionBitmap,
        flows: &DivertedFlowTable,
        tcp_relay_port: u16,
        udp_tx: &mpsc::Sender<DivertedUdpDatagram>,
    ) {
        let meta = first.meta;
        let (pid, proc_name, proc_path) =
            owner
                .map(|p| (p.pid, p.name, p.path))
                .unwrap_or((0, String::new(), String::new()));

        // Self-process exemption: never loop ProxyFilterGUI's own outbound sockets!
        if pid == self_pid {
            if meta.proto == 6 {
                bitmap.mark_direct(meta.src.port(), meta.is_ipv6);
            }
            let _ = handle.send(&mut first.bytes, &mut first.addr, false);
            for mut pkt in rest {
                let _ = handle.send(&mut pkt.bytes, &mut pkt.addr, false);
            }
            return;
        }

        let ctx = ctx_swap.load();
        let transport = if meta.proto == 6 {
            TransportProtocol::Tcp
        } else {
            TransportProtocol::Udp
        };
        let dns = ctx.dns_cfg.load_full();
        let snapshot = ctx.rules.snapshot();
        let mut outcome = if let Some(reason) = ctx.loop_guard.auto_bypass(
            &dns,
            &snapshot,
            pid,
            &proc_name,
            &proc_path,
            meta.dst.port(),
        ) {
            let (rule_name, _) = reason.labels();
            MatchOutcome {
                rule_id: "auto-bypass".into(),
                rule_name: rule_name.into(),
                rule_source: RuleSource::LoopGuard,
                action: RuleAction::Direct,
                via_nic: None,
                nic_missing_policy: Default::default(),
                eval_ns: 0,
            }
        } else {
            let query = FlowQuery {
                process_name: &proc_name,
                process_path: &proc_path,
                dst_domain: None,
                dst_ip: Some(meta.dst.ip()),
                dst_port: meta.dst.port(),
                protocol: transport,
            };
            ctx.rules.evaluate(&query)
        };
        let protection = ctx.protection.load_full();
        // The same UDP and QUIC policy as TUN and the redirect relays.
        let udp_blocked = transport == TransportProtocol::Udp
            && outcome.rule_source != RuleSource::LoopGuard
            && crate::tun::stack::udp_policy_rejects(
                &protection,
                &dns,
                meta.dst.port(),
                matches!(outcome.action, RuleAction::Proxy(_)),
            );
        if udp_blocked {
            outcome.action = RuleAction::Block;
        }
        let ipv6_blocked = meta.is_ipv6
            && outcome.rule_source != RuleSource::LoopGuard
            && protection.dns_ip_leak_protection
            && dns.ipv6_policy == proxyfilter_core::Ipv6LeakPolicy::BlockIpv6WhenProxyIsV4
            && matches!(&outcome.action, RuleAction::Proxy(id) if snapshot
            .lookup_route(id)
            .is_some_and(|route| {
                crate::chain::bare_host(&route.entry().host)
                    .parse::<IpAddr>()
                    .is_ok_and(|ip| ip.to_canonical().is_ipv4())
            }));
        if action_fails_closed(&outcome.action) || udp_blocked || ipv6_blocked {
            if meta.proto == 6 {
                // Clear any stale `intercept` bit/entry when a reused port's SYN is blocked.
                bitmap.clear_port(meta.src.port(), meta.is_ipv6);
                flows.remove(&FlowKey {
                    proto: 6,
                    is_ipv6: meta.is_ipv6,
                    src_ip: meta.src.ip().to_canonical(),
                    src_port: meta.src.port(),
                });
            }
            // Drop packet silently without re-injecting (fail-closed for Block and unresolved AdaptiveGroup).
            let record = ConnectionRecord {
                id: next_divert_conn_id(),
                timestamp_ms: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64,
                pid,
                process_name: if proc_name.is_empty() {
                    "windivert".into()
                } else {
                    proc_name
                },
                process_path: proc_path,
                protocol: transport,
                is_ipv6: meta.is_ipv6,
                src_addr: meta.src.to_string(),
                dst_host: meta.dst.ip().to_string(),
                dst_ip: Some(meta.dst.ip()),
                dst_port: meta.dst.port(),
                rule_name: outcome.rule_name,
                rule_source: outcome.rule_source,
                action_label: outcome.action.summary(),
                engine_used: EngineMode::WinDivert,
                nic_name: "System".into(),
                up_bytes: 0,
                down_bytes: 0,
                rtt_ms: 0,
                lifetime_ms: 0,
                state: ConnectionState::Blocked,
                failure: None,
            };
            let flow = ctx.telemetry.begin_flow(
                record,
                outcome.eval_ns,
                &RuleAction::Block,
                ctx.protection.load().handle_direct_connections,
            );
            flow.block();
            return;
        }

        match outcome.action {
            RuleAction::Direct => {
                if meta.proto == 6 {
                    bitmap.mark_direct(meta.src.port(), meta.is_ipv6);
                }
                let _ = handle.send(&mut first.bytes, &mut first.addr, false);
                for mut pkt in rest {
                    let _ = handle.send(&mut pkt.bytes, &mut pkt.addr, false);
                }
            }
            RuleAction::Proxy(_) | RuleAction::DirectNic(_) => {
                let flow = DivertedFlow {
                    orig_src: meta.src,
                    orig_dst: meta.dst,
                    pid,
                    process_name: proc_name,
                    process_path: proc_path,
                    rule_name: outcome.rule_name,
                    rule_source: outcome.rule_source,
                    action: outcome.action,
                    via_nic: outcome.via_nic,
                    nic_missing_policy: outcome.nic_missing_policy,
                    created_at: Instant::now(),
                };
                if meta.proto == 6 {
                    bitmap.mark_intercept(meta.src.port(), meta.is_ipv6);
                    let key = FlowKey {
                        proto: 6,
                        is_ipv6: meta.is_ipv6,
                        src_ip: meta.src.ip().to_canonical(),
                        src_port: meta.src.port(),
                    };
                    flows.insert(key, flow);
                    for mut pkt in std::iter::once(first).chain(rest) {
                        if rewrite_outbound_to_relay(&mut pkt.bytes, tcp_relay_port).is_some() {
                            pkt.addr.set_outbound(false);
                            pkt.addr.set_impostor(true);
                            pkt.addr.mark_checksums_valid();
                            let _ = handle.send(&mut pkt.bytes, &mut pkt.addr, true);
                        }
                    }
                } else {
                    for pkt in std::iter::once(first).chain(rest) {
                        if pkt.meta.total_len >= pkt.meta.l4_offset + 8 {
                            let payload =
                                pkt.bytes[pkt.meta.l4_offset + 8..pkt.meta.total_len].to_vec();
                            let mut reply_addr = pkt.addr;
                            reply_addr.set_outbound(false);
                            reply_addr.set_impostor(true);
                            reply_addr.mark_checksums_valid();
                            let _ = udp_tx.try_send(DivertedUdpDatagram {
                                flow: flow.clone(),
                                payload,
                                reply_addr,
                            });
                        }
                    }
                }
            }
            RuleAction::Block | RuleAction::AdaptiveGroup { .. } => {}
        }
    }

    pub fn relay_loop(
        relay: RelaySockets,
        handle: Arc<WinDivertHandle>,
        ctx_swap: Arc<ArcSwap<EngineContext>>,
        flows: Arc<DivertedFlowTable>,
        mut udp_rx: mpsc::Receiver<DivertedUdpDatagram>,
        mut rx: watch::Receiver<bool>,
    ) {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .max_blocking_threads(16)
            .build()
        else {
            return;
        };
        rt.block_on(async move {
            let (Ok(tcp4), Ok(tcp6)) = (
                tokio::net::TcpListener::from_std(relay.tcp4),
                tokio::net::TcpListener::from_std(relay.tcp6),
            ) else {
                return;
            };
            // Keep the reserved UDP relay sockets alive while the WinDivert filter is active.
            let _udp_keepalive = (relay.udp4, relay.udp6);
            let udp_sessions: Arc<RwLock<HashMap<UdpFlowKey, UdpSessionEntry>>> =
                Arc::new(RwLock::new(HashMap::new()));
            let active_tcp = Arc::new(AtomicUsize::new(0));
            let mut udp_policy: Option<(std::sync::Weak<EngineContext>, u64)> = None;
            let mut prune_tick = tokio::time::interval(Duration::from_secs(30));

            // Handle one accepted TCP connection from the family-specific relay.
            macro_rules! on_tcp {
                ($accepted:expr) => {{
                    let Ok((client, peer)) = $accepted else {
                        continue;
                    };
                    let key = FlowKey::from_peer(6, peer);
                    // Validate peer identity before mutating `active`/`closed_at` so a
                    // mismatched local connect cannot close another client's active flow.
                    let Some((flow_id, flow_meta)) = flows.mark_active_if(&key, |flow| {
                        relay_peer_matches(peer.ip(), flow.orig_src.ip())
                    }) else {
                        continue;
                    };
                    let ctx = ctx_swap.load_full();
                    let limit = crate::limits::flow_limit(&ctx);
                    if active_tcp.load(Ordering::Relaxed) >= limit {
                        crate::limits::note_limit_reached(&ctx, "WinDivert", limit);
                        flows.mark_closed(&key, flow_id);
                        continue;
                    }
                    active_tcp.fetch_add(1, Ordering::AcqRel);
                    let tcp_guard = ActiveTcpGuard(Arc::clone(&active_tcp));
                    let flows_c = Arc::clone(&flows);
                    tokio::spawn(async move {
                        let _tcp_guard = tcp_guard;
                        let _ = handle_diverted_tcp(client, ctx, flow_meta).await;
                        flows_c.mark_closed(&key, flow_id);
                    });
                }};
            }

            while !*rx.borrow_and_update() {
                tokio::select! {
                    biased;
                    changed = rx.changed() => if changed.is_err() { break; },
                    _ = prune_tick.tick() => {
                        flows.prune_older_than(Duration::from_secs(300));
                    }
                    accepted = tcp4.accept() => on_tcp!(accepted),
                    accepted = tcp6.accept() => on_tcp!(accepted),
                    maybe_dgram = udp_rx.recv() => {
                        let Some(dgram) = maybe_dgram else { break; };
                        let ctx = ctx_swap.load_full();
                        let version = ctx.rules.version();
                        if udp_policy.as_ref().is_none_or(|(prior, old)| {
                            *old != version || !std::ptr::eq(prior.as_ptr(), Arc::as_ptr(&ctx))
                        }) {
                            // Mirror `UdpHub`: drop cached 4-tuple sessions on context or rule reloads.
                            udp_sessions.write().clear();
                            udp_policy = Some((Arc::downgrade(&ctx), version));
                        }
                        let session_key = UdpFlowKey::new(dgram.flow.orig_src, dgram.flow.orig_dst);
                        let item = (dgram.payload, dgram.reply_addr);
                        let item = if let Some(existing) = udp_sessions.read().get(&session_key).cloned() {
                            match existing.tx.try_send(item) {
                                // Backpressure drops the excess datagram rather than spawning duplicate tasks.
                                Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => continue,
                                Err(mpsc::error::TrySendError::Closed(returned)) => returned,
                            }
                        } else {
                            item
                        };
                        let limit = crate::limits::flow_limit(&ctx);
                        if udp_sessions.read().len() >= limit {
                            crate::limits::note_limit_reached(&ctx, "WinDivert", limit);
                            continue;
                        }
                        let (tx, rx_pkt) = mpsc::channel::<(Vec<u8>, WinDivertAddress)>(32);
                        let _ = tx.try_send(item);
                        let session_id = next_udp_session_id();
                        udp_sessions.write().insert(
                            session_key,
                            UdpSessionEntry { id: session_id, tx },
                        );
                        let sessions_c = Arc::clone(&udp_sessions);
                        let handle_c = Arc::clone(&handle);
                        tokio::spawn(async move {
                            let _ = handle_diverted_udp(handle_c, ctx, dgram.flow, rx_pkt).await;
                            let mut guard = sessions_c.write();
                            if guard.get(&session_key).is_some_and(|e| e.id == session_id) {
                                guard.remove(&session_key);
                            }
                        });
                    }
                }
            }
        });
        rt.shutdown_timeout(Duration::from_secs(1));
    }

    enum UdpPeer {
        Direct,
        Socks5(TcpStream),
        Shadowsocks(shadowsocks::UdpSession),
    }

    async fn handle_diverted_udp(
        handle: Arc<WinDivertHandle>,
        ctx: Arc<EngineContext>,
        meta: DivertedFlow,
        mut rx_from_client: mpsc::Receiver<(Vec<u8>, WinDivertAddress)>,
    ) -> Result<()> {
        let route = match &meta.action {
            RuleAction::Proxy(id) => ctx.rules.snapshot().lookup_route(id),
            _ => None,
        };
        let nic = match &meta.action {
            RuleAction::DirectNic(id) => Some(id.clone()),
            _ => meta
                .via_nic
                .clone()
                .or_else(|| route.as_ref().and_then(|n| n.entry().bind_nic_id.clone())),
        };
        let record = ConnectionRecord {
            id: next_divert_conn_id(),
            timestamp_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
            pid: meta.pid,
            process_name: if meta.process_name.is_empty() {
                "windivert".into()
            } else {
                meta.process_name.clone()
            },
            process_path: meta.process_path.clone(),
            protocol: TransportProtocol::Udp,
            is_ipv6: meta.orig_dst.is_ipv6(),
            src_addr: meta.orig_src.to_string(),
            dst_host: meta.orig_dst.ip().to_string(),
            dst_ip: Some(meta.orig_dst.ip()),
            dst_port: meta.orig_dst.port(),
            rule_name: meta.rule_name.clone(),
            rule_source: meta.rule_source,
            action_label: meta.action.summary(),
            engine_used: EngineMode::WinDivert,
            nic_name: nic.clone().unwrap_or_else(|| "System".into()),
            up_bytes: 0,
            down_bytes: 0,
            rtt_ms: 0,
            lifetime_ms: 0,
            state: ConnectionState::Active,
            failure: None,
        };
        let flow = ctx.telemetry.begin_flow(
            record,
            0,
            &meta.action,
            ctx.protection.load().handle_direct_connections,
        );
        let idle =
            Duration::from_secs(ctx.dns_cfg.load().udp_session_timeout_secs.clamp(1, 86_400));
        let start = Instant::now();
        let opened = open_diverted_udp_upstream(
            &ctx,
            meta.orig_dst,
            &meta.action,
            route.as_ref().filter(|r| !r.is_chain()).map(|r| &r.exit),
            nic.as_deref(),
            meta.nic_missing_policy,
        )
        .await;
        let (upstream, mut peer) = match opened {
            Ok(v) => v,
            Err(err) => {
                ctx.telemetry.mem_logs().push(
                    proxyfilter_core::MemLogLevel::Warn,
                    proxyfilter_core::MemLogCategory::Error,
                    "windivert",
                    format!("UDP upstream open failed -> {}: {err}", meta.orig_dst),
                );
                flow.fail_with(crate::failure::classify(
                    &err,
                    matches!(meta.action, RuleAction::Proxy(_)),
                ));
                return Err(err);
            }
        };
        flow.set_rtt_ms(start.elapsed().as_millis().min(u32::MAX as u128) as u32);
        let proxied = !matches!(peer, UdpPeer::Direct);
        let header = matches!(peer, UdpPeer::Socks5(_)).then(|| wire::header(meta.orig_dst));
        let expected_target = wire::Target {
            host: meta.orig_dst.ip().to_canonical().to_string(),
            port: meta.orig_dst.port(),
        };
        let mut resp_buf = vec![0u8; 65_535];
        let mut ctl_buf = [0u8; 16];
        let mut last_reply_addr: Option<WinDivertAddress> = None;
        let deadline = tokio::time::sleep(idle);
        tokio::pin!(deadline);

        loop {
            tokio::select! {
                biased;
                _ = &mut deadline => break,
                ctl_closed = async {
                    match &mut peer {
                        UdpPeer::Socks5(stream) => stream.read(&mut ctl_buf).await,
                        UdpPeer::Direct | UdpPeer::Shadowsocks(_) => std::future::pending().await,
                    }
                } => {
                    match ctl_closed {
                        Ok(0) | Err(_) => break,
                        Ok(_) => continue,
                    }
                }
                maybe_pkt = rx_from_client.recv() => {
                    let Some((payload, reply_addr)) = maybe_pkt else { break; };
                    last_reply_addr = Some(reply_addr);
                    deadline.as_mut().reset(tokio::time::Instant::now() + idle);
                    if meta.orig_dst.port() == 53 {
                        let protection = ctx.protection.load_full();
                        if let Some(reason) =
                            ctx.loop_guard
                                .check_dns_query(&payload, proxied, &protection)
                        {
                            ctx.telemetry.mem_logs().push(
                                proxyfilter_core::MemLogLevel::Warn,
                                proxyfilter_core::MemLogCategory::Bypass,
                                "dns-guard",
                                format!(
                                    "WinDivert blocked UDP DNS query -> {}: {reason:?}",
                                    meta.orig_dst
                                ),
                            );
                            continue;
                        }
                    }
                    let send_res = match (&peer, &header) {
                        (UdpPeer::Socks5(_), Some(hdr)) => {
                            let mut framed = Vec::with_capacity(hdr.len() + payload.len());
                            framed.extend_from_slice(hdr);
                            framed.extend_from_slice(&payload);
                            upstream.send(&framed).await
                        }
                        (UdpPeer::Shadowsocks(ss), _) => {
                            match ss.seal(&expected_target.host, expected_target.port, &payload) {
                                Ok(framed) => upstream.send(&framed).await,
                                Err(_) => break,
                            }
                        }
                        _ => upstream.send(&payload).await,
                    };
                    if send_res.is_err() {
                        break;
                    }
                    flow.add_bytes(payload.len() as u64, 0);
                }
                recv_res = upstream.recv(&mut resp_buf) => {
                    let Ok(n) = recv_res else { break; };
                    deadline.as_mut().reset(tokio::time::Instant::now() + idle);
                    let raw = &resp_buf[..n];
                    let owned_reply;
                    let reply = match &peer {
                        UdpPeer::Socks5(_) => {
                            let Some(dgram) = wire::Datagram::parse(raw) else { continue; };
                            if !expected_target.accepts_reply(&dgram.target) {
                                continue;
                            }
                            dgram.payload
                        }
                        UdpPeer::Shadowsocks(ss) => {
                            let Some(((host, port), data)) = ss.open(raw) else { continue; };
                            if !expected_target.accepts_reply(&wire::Target { host, port }) {
                                continue;
                            }
                            owned_reply = data;
                            &owned_reply
                        }
                        UdpPeer::Direct => raw,
                    };
                    let Some(mut reply_addr) = last_reply_addr else { continue; };
                    let Some(mut packet) = build_udp_reply_packet(meta.orig_dst, meta.orig_src, reply) else {
                        continue;
                    };
                    if handle.send(&mut packet, &mut reply_addr, true).is_err() {
                        break;
                    }
                    flow.add_bytes(0, reply.len() as u64);
                }
            }
        }
        flow.close();
        Ok(())
    }

    async fn open_diverted_udp_upstream(
        ctx: &Arc<EngineContext>,
        dst: SocketAddr,
        action: &RuleAction,
        node: Option<&ProxyNode>,
        nic: Option<&str>,
        nic_missing_policy: NicMissingPolicy,
    ) -> Result<(tokio::net::UdpSocket, UdpPeer)> {
        match action {
            RuleAction::Direct | RuleAction::DirectNic(_) => {
                let sock = match nic {
                    Some(id) => {
                        bind_udp_interface_or_fallback(dst, id, nic_missing_policy)
                            .await?
                            .0
                    }
                    None => {
                        let any: IpAddr = if dst.is_ipv4() {
                            Ipv4Addr::UNSPECIFIED.into()
                        } else {
                            Ipv6Addr::UNSPECIFIED.into()
                        };
                        tokio::net::UdpSocket::bind((any, 0)).await?
                    }
                };
                sock.connect(dst).await?;
                ctx.loop_guard.register_outbound_socket(OutboundFiveTuple {
                    proto: TransportProtocol::Udp,
                    local: sock.local_addr()?,
                    remote: dst,
                });
                Ok((sock, UdpPeer::Direct))
            }
            RuleAction::Proxy(_) => {
                let proxy = node.context("缺少上游代理节点")?;
                ensure!(
                    proxy.supports_udp
                        && proxy.protocol.supports_mixed_udp()
                        && proxy.auth_issue().is_none(),
                    "WinDivert UDP 仅支持已启用 UDP 的 SOCKS5 或 Shadowsocks 上游"
                );
                let host = proxy
                    .host
                    .strip_prefix('[')
                    .and_then(|h| h.strip_suffix(']'))
                    .unwrap_or(&proxy.host);
                let resolved = lookup_host((host, proxy.port))
                    .await?
                    .next()
                    .context("无法解析代理节点地址")?;
                let hop = SocketAddr::new(resolved.ip().to_canonical(), resolved.port());
                if dst.is_ipv6()
                    && hop.is_ipv4()
                    && ctx.protection.load().dns_ip_leak_protection
                    && ctx.dns_cfg.load().ipv6_policy
                        == proxyfilter_core::Ipv6LeakPolicy::BlockIpv6WhenProxyIsV4
                {
                    bail!("IPv6 UDP 流量已按防泄漏策略阻断（代理上游为 IPv4）");
                }
                ensure_upstream_not_loop(ctx, dst, hop)?;
                let eff_nic = nic.or(proxy.bind_nic_id.as_deref());
                if proxy.protocol == ProxyProtocol::Shadowsocks {
                    let ss = shadowsocks::UdpSession::from_node(proxy)?;
                    let sock = match eff_nic {
                        Some(id) => {
                            bind_udp_interface_or_fallback(hop, id, nic_missing_policy)
                                .await?
                                .0
                        }
                        None => {
                            let any: IpAddr = if hop.is_ipv4() {
                                Ipv4Addr::UNSPECIFIED.into()
                            } else {
                                Ipv6Addr::UNSPECIFIED.into()
                            };
                            tokio::net::UdpSocket::bind((any, 0)).await?
                        }
                    };
                    let local = sock.local_addr()?;
                    ensure!(local != hop, "Shadowsocks UDP 地址回环");
                    sock.connect(hop).await?;
                    ctx.loop_guard.record_server(proxy, hop.ip());
                    ctx.loop_guard.register_outbound_socket(OutboundFiveTuple {
                        proto: TransportProtocol::Udp,
                        local,
                        remote: hop,
                    });
                    return Ok((sock, UdpPeer::Shadowsocks(ss)));
                }
                let mut ctl = dial_raw(ctx, hop, eff_nic, nic_missing_policy).await?;
                let sock = match eff_nic {
                    Some(id) => {
                        bind_udp_interface_or_fallback(hop, id, nic_missing_policy)
                            .await?
                            .0
                    }
                    None => {
                        tokio::net::UdpSocket::bind((ctl.local_addr()?.ip().to_canonical(), 0))
                            .await?
                    }
                };
                let local = sock.local_addr()?;
                let (bnd_host, bnd_port) = tokio::time::timeout(
                    Duration::from_secs(15),
                    socks5::request(
                        &mut ctl,
                        Credentials::of(proxy),
                        socks5::UDP_ASSOCIATE,
                        &local.ip().to_string(),
                        local.port(),
                    ),
                )
                .await??;
                ensure!(bnd_port != 0, "SOCKS5 UDP 中继端口无效");
                let relay_ip = if bnd_host.eq_ignore_ascii_case(host) {
                    hop.ip().to_canonical()
                } else {
                    let parsed = bnd_host
                        .parse::<IpAddr>()
                        .context("SOCKS5 UDP 中继主机无效")?
                        .to_canonical();
                    ensure!(
                        parsed.is_unspecified() || parsed == hop.ip().to_canonical(),
                        "SOCKS5 UDP 中继地址不匹配"
                    );
                    hop.ip().to_canonical()
                };
                let relay = SocketAddr::new(relay_ip, bnd_port);
                ensure!(local != relay, "SOCKS5 UDP 中继地址回环");
                ensure_upstream_not_loop(ctx, dst, relay)?;
                sock.connect(relay).await?;
                ctx.loop_guard.record_server(proxy, hop.ip());
                ctx.loop_guard.register_outbound_socket(OutboundFiveTuple {
                    proto: TransportProtocol::Udp,
                    local,
                    remote: relay,
                });
                Ok((sock, UdpPeer::Socks5(ctl)))
            }
            _ => bail!("不支持的 WinDivert UDP 路由动作"),
        }
    }

    async fn handle_diverted_tcp(
        mut client: TcpStream,
        ctx: Arc<EngineContext>,
        meta: DivertedFlow,
    ) -> Result<()> {
        let node = match &meta.action {
            RuleAction::Proxy(id) => ctx.rules.snapshot().lookup_route(id),
            _ => None,
        };
        let nic = match &meta.action {
            RuleAction::DirectNic(id) => Some(id.clone()),
            _ => meta
                .via_nic
                .clone()
                .or_else(|| node.as_ref().and_then(|n| n.entry().bind_nic_id.clone())),
        };
        let record = ConnectionRecord {
            id: next_divert_conn_id(),
            timestamp_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
            pid: meta.pid,
            process_name: if meta.process_name.is_empty() {
                "windivert".into()
            } else {
                meta.process_name.clone()
            },
            process_path: meta.process_path.clone(),
            protocol: TransportProtocol::Tcp,
            is_ipv6: meta.orig_dst.is_ipv6(),
            src_addr: meta.orig_src.to_string(),
            dst_host: meta.orig_dst.ip().to_string(),
            dst_ip: Some(meta.orig_dst.ip()),
            dst_port: meta.orig_dst.port(),
            rule_name: meta.rule_name.clone(),
            rule_source: meta.rule_source,
            action_label: meta.action.summary(),
            engine_used: EngineMode::WinDivert,
            nic_name: nic.clone().unwrap_or_else(|| "System".into()),
            up_bytes: 0,
            down_bytes: 0,
            rtt_ms: 0,
            lifetime_ms: 0,
            state: ConnectionState::Active,
            failure: None,
        };
        let flow = ctx.telemetry.begin_flow(
            record,
            0,
            &meta.action,
            ctx.protection.load().handle_direct_connections,
        );

        let start = Instant::now();
        let mut upstream = match dial_upstream(
            &ctx,
            meta.orig_dst,
            &meta.action,
            node.as_ref(),
            nic.as_deref(),
            meta.nic_missing_policy,
        )
        .await
        {
            Ok(s) => s,
            Err(err) => {
                ctx.telemetry.mem_logs().push(
                    proxyfilter_core::MemLogLevel::Warn,
                    proxyfilter_core::MemLogCategory::Error,
                    "windivert",
                    format!("TCP dial failed -> {}: {err}", meta.orig_dst),
                );
                flow.fail_with(crate::failure::classify(
                    &err,
                    matches!(meta.action, RuleAction::Proxy(_)),
                ));
                return Err(err);
            }
        };
        flow.set_rtt_ms(start.elapsed().as_millis().min(u32::MAX as u128) as u32);

        if meta.orig_dst.port() == 53 {
            use tokio::io::AsyncWriteExt;
            let (mut cr, mut cw) = tokio::io::split(client);
            let (mut ur, mut uw) = tokio::io::split(upstream);
            let protection = ctx.protection.load_full();
            let proxied = matches!(meta.action, RuleAction::Proxy(_));
            let mut dns_frames = crate::loop_guard::DnsFrames::default();
            let mut blocked_dns = false;
            let up = async {
                let mut buf = vec![0u8; 4096];
                while let Ok(n) = cr.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    match dns_frames.push(&buf[..n], &ctx.loop_guard, &protection, proxied) {
                        Ok(ready) => {
                            if uw.write_all(&ready).await.is_err() {
                                break;
                            }
                            flow.add_bytes(ready.len() as u64, 0);
                        }
                        Err(reason) => {
                            blocked_dns = true;
                            ctx.telemetry.mem_logs().push(
                                proxyfilter_core::MemLogLevel::Warn,
                                proxyfilter_core::MemLogCategory::Bypass,
                                "dns-guard",
                                format!(
                                    "WinDivert blocked TCP DNS query -> {}: {reason:?}",
                                    meta.orig_dst
                                ),
                            );
                            break;
                        }
                    }
                }
                let _ = uw.shutdown().await;
            };
            let down = async {
                let mut buf = vec![0u8; 16_384];
                while let Ok(n) = ur.read(&mut buf).await {
                    if n == 0 || cw.write_all(&buf[..n]).await.is_err() {
                        break;
                    }
                    flow.add_bytes(0, n as u64);
                    if n == buf.len() && buf.len() < 65_536 {
                        buf.resize((buf.len() * 2).min(65_536), 0);
                    }
                }
                let _ = cw.shutdown().await;
            };
            tokio::join!(up, down);
            if blocked_dns {
                flow.block();
            } else {
                flow.close();
            }
            return Ok(());
        }

        let _ = client.set_nodelay(true);
        match tokio::io::copy_bidirectional_with_sizes(&mut client, &mut upstream, 65_536, 65_536)
            .await
        {
            Ok((up, down)) => {
                flow.add_bytes(up, down);
                flow.close();
                Ok(())
            }
            Err(err) => {
                flow.end_relay(crate::failure::io_reason(err.kind()));
                Err(err.into())
            }
        }
    }

    async fn dial_upstream(
        ctx: &Arc<EngineContext>,
        dst: SocketAddr,
        action: &RuleAction,
        route: Option<&UpstreamRoute>,
        nic: Option<&str>,
        nic_missing_policy: NicMissingPolicy,
    ) -> Result<UpstreamStream> {
        match action {
            RuleAction::Direct | RuleAction::DirectNic(_) => Ok(UpstreamStream::new(
                dial_raw(ctx, dst, nic, nic_missing_policy).await?,
            )?),
            RuleAction::Proxy(_) => {
                let route = route.context("缺少上游代理节点")?;
                crate::chain::check_route(route)?;
                let entry = route.entry();
                let resolved = lookup_host((crate::chain::bare_host(&entry.host), entry.port))
                    .await?
                    .next()
                    .context("无法解析代理节点地址")?;
                let hop = SocketAddr::new(resolved.ip().to_canonical(), resolved.port());
                if dst.is_ipv6()
                    && hop.is_ipv4()
                    && ctx.protection.load().dns_ip_leak_protection
                    && ctx.dns_cfg.load().ipv6_policy
                        == proxyfilter_core::Ipv6LeakPolicy::BlockIpv6WhenProxyIsV4
                {
                    bail!("IPv6 流量已按防泄漏策略阻断（代理上游为 IPv4）");
                }
                ensure_upstream_not_loop(ctx, dst, hop)?;
                // Later hops are resolved by the hop in front of them; a literal
                // address can still be checked here before anything is dialed.
                for later in route.onward() {
                    if let Ok(ip) = crate::chain::bare_host(&later.host).parse::<IpAddr>() {
                        ensure_upstream_not_loop(ctx, dst, SocketAddr::new(ip, later.port))?;
                    }
                }
                let stream = dial_raw(
                    ctx,
                    hop,
                    nic.or(entry.bind_nic_id.as_deref()),
                    nic_missing_policy,
                )
                .await?;
                // Every hop (TLS, SOCKS, HTTP, Shadowsocks) uses the byte-by-byte bounded
                // handshake (with HOP_TIMEOUT), so server-first payload bytes are kept.
                let stream = crate::chain::connect_route(
                    UpstreamStream::new(stream)?,
                    route,
                    &dst.ip().to_canonical().to_string(),
                    dst.port(),
                )
                .await?;
                // Only the entry hop is dialed from this machine.
                ctx.loop_guard.record_server(entry, hop.ip());
                Ok(stream)
            }
            _ => bail!("不支持的 WinDivert 路由动作"),
        }
    }

    /// Reject an upstream hop that resolves to a local listener (our own Mixed
    /// proxy or a relay port) or that would ask the proxy to dial itself. Must
    /// run before any socket is dialed; a rejected route never falls back to
    /// direct, the caller returns an error and the flow is marked failed.
    fn ensure_upstream_not_loop(
        ctx: &Arc<EngineContext>,
        dst: SocketAddr,
        hop: SocketAddr,
    ) -> Result<()> {
        let hop_ip = hop.ip().to_canonical();
        ensure!(
            !ctx.loop_guard
                .targets_listener(&hop_ip.to_string(), hop.port()),
            "WinDivert 上游指向本地代理端口"
        );
        ensure!(
            ctx.loop_guard
                .check_upstream_loop(
                    &dst.ip().to_canonical().to_string(),
                    dst.port(),
                    &hop_ip.to_string(),
                    hop.port(),
                )
                .is_none(),
            "WinDivert 上游代理地址回环"
        );
        Ok(())
    }

    async fn dial_raw(
        ctx: &Arc<EngineContext>,
        target: SocketAddr,
        nic: Option<&str>,
        nic_missing_policy: NicMissingPolicy,
    ) -> Result<TcpStream> {
        let sock = if target.is_ipv4() {
            TcpSocket::new_v4()?
        } else {
            TcpSocket::new_v6()?
        };
        if let Some(id) = nic {
            let _ = bind_tcp_interface_or_fallback(&sock, target, id, nic_missing_policy).await?;
        }
        let stream = tokio::time::timeout(Duration::from_secs(15), sock.connect(target)).await??;
        ctx.loop_guard.register_outbound_socket(OutboundFiveTuple {
            proto: TransportProtocol::Tcp,
            local: stream.local_addr()?,
            remote: stream.peer_addr()?,
        });
        Ok(stream)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn relay_sockets_bind_both_families_on_one_port_each() {
            let relay = RelaySockets::bind().expect("loopback relay must bind");
            assert_eq!(relay.tcp4.local_addr().unwrap().port(), relay.tcp_port);
            assert_eq!(relay.tcp6.local_addr().unwrap().port(), relay.tcp_port);
            assert_eq!(relay.udp4.local_addr().unwrap().port(), relay.udp_port);
            assert_eq!(relay.udp6.local_addr().unwrap().port(), relay.udp_port);
            assert!(relay.tcp4.local_addr().unwrap().ip().is_ipv4());
            assert!(relay.tcp6.local_addr().unwrap().ip().is_ipv6());
            assert_ne!(relay.tcp_port, 0);
            assert_ne!(relay.udp_port, 0);
        }

        #[test]
        fn upstream_loop_check_rejects_listener_port_without_direct_fallback() {
            // A LoopGuard with a registered local listener must reject an
            // upstream hop aimed at it; the caller returns Err and never dials.
            let ctx =
                crate::transparent::tests::ctx(proxyfilter_core::RuleAction::Proxy("x".into()));
            let listener: SocketAddr = "127.0.0.1:41888".parse().unwrap();
            ctx.loop_guard.register_listener(listener);
            let dst: SocketAddr = "203.0.113.5:443".parse().unwrap();
            assert!(ensure_upstream_not_loop(&ctx, dst, listener).is_err());
            // A different port is allowed through this check.
            let other: SocketAddr = "127.0.0.1:41889".parse().unwrap();
            assert!(ensure_upstream_not_loop(&ctx, dst, other).is_ok());
        }
    }
}

#[cfg(test)]
mod queue_tests {
    use super::PendingOwnerQueue;

    #[test]
    fn pending_owner_queue_deduplicates_and_bounds_flows_and_packets() {
        let mut queue = PendingOwnerQueue::<u32>::new(2, 3);
        let f1 = (
            6,
            "127.0.0.1:50001".parse().unwrap(),
            "1.1.1.1:443".parse().unwrap(),
        );
        let f2 = (
            17,
            "127.0.0.1:50002".parse().unwrap(),
            "8.8.8.8:53".parse().unwrap(),
        );
        let f3 = (
            6,
            "127.0.0.1:50003".parse().unwrap(),
            "9.9.9.9:443".parse().unwrap(),
        );
        assert!(queue.enqueue(f1, 1));
        assert!(!queue.enqueue(f1, 2));
        assert!(!queue.enqueue(f1, 3));
        assert!(!queue.enqueue(f1, 4));
        assert!(queue.enqueue(f2, 10));
        // Third distinct flow is dropped once `max_flows` is reached.
        assert!(!queue.enqueue(f3, 99));

        assert_eq!(
            queue.take(&f1).into_iter().collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert!(queue.take(&f3).is_empty());
        // After draining `f1`, a new flow may be queued again.
        assert!(queue.enqueue(f3, 100));
        assert_eq!(queue.take(&f3).into_iter().collect::<Vec<_>>(), vec![100]);
    }
}
