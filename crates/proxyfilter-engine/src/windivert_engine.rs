//! L8: ProxyBridge-inspired Windows WinDivert 2.2 transparent TCP/UDP engine.
//!
//! Dynamically loads WHQL-signed `WinDivert.dll` + `WinDivert64.sys`/`WinDivert32.sys`,
//! maintains a lock-free 65536-port decision bitmap for zero-lock direct pass-through,
//! redirects intercepted TCP/UDP flows via NAT to an internal local relay with strict
//! peer verification, and cleanly unwinds via `WinDivertShutdown`/`WinDivertClose`.

#[cfg(windows)]
pub mod ffi;
#[cfg(windows)]
pub(crate) mod io;
pub mod nat;
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
mod udp_flow;
#[cfg_attr(not(windows), allow(dead_code))]
mod verdict;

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
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
#[cfg(windows)]
use std::thread::JoinHandle;
#[cfg(windows)]
use tokio::sync::watch;

#[cfg(windows)]
struct RunningWinDivert {
    ctx_swap: Arc<ArcSwap<EngineContext>>,
    policy_epoch: Arc<AtomicU64>,
    bitmap: Arc<PortDecisionBitmap>,
    handle: Arc<dyn io::PacketStop>,
    running: Arc<AtomicBool>,
    shutdown: watch::Sender<bool>,
    /// Tell the decision thread to finish.
    stop_decisions: Box<dyn Fn() + Send>,
    packet_thread: JoinHandle<()>,
    decision_thread: JoinHandle<()>,
    relay_thread: JoinHandle<()>,
    /// Final IPv4 relay port (never 0; the v6 relay shares it once bound).
    tcp_relay_port: u16,
    udp_relay_port: u16,
    /// Listener addresses published to LoopGuard at startup.
    registered_listeners: Vec<SocketAddr>,
    /// Lets diverted connections through Windows Firewall while we run.
    _admit: Option<crate::wfp::windows_wfp::WfpSession>,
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

    fn waiting(
        &self,
        key: &(u8, SocketAddr, SocketAddr),
    ) -> Option<&std::collections::VecDeque<P>> {
        self.entries.get(key)
    }

    fn take(&mut self, key: &(u8, SocketAddr, SocketAddr)) -> std::collections::VecDeque<P> {
        self.entries.remove(key).unwrap_or_default()
    }
}

/// Which driver hands the packets over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Capture {
    WinDivert,
    Ndis,
}

impl Capture {
    fn mode(self) -> EngineMode {
        match self {
            Self::WinDivert => EngineMode::WinDivert,
            Self::Ndis => EngineMode::NdisFilter,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::WinDivert => "WinDivert",
            Self::Ndis => "WinpkFilter",
        }
    }

    fn supported(self) -> bool {
        match self {
            Self::WinDivert => cfg!(all(windows, not(target_arch = "aarch64"))),
            Self::Ndis => cfg!(windows),
        }
    }
}

/// Real ProxyBridge-style transparent packet NAT engine (L8), on WinDivert 2.2
/// or on the user's own WinpkFilter install.
pub struct WinDivertEngine {
    capture: Capture,
    #[cfg(windows)]
    state: Mutex<Option<RunningWinDivert>>,
    #[cfg(not(windows))]
    _state: Mutex<()>,
}

/// Bind the relays, open the capture and start the three worker threads.
#[cfg(windows)]
fn launch<H: io::PacketIo>(
    ctx: Arc<EngineContext>,
    open: impl FnOnce(u16, u16) -> Result<H>,
) -> Result<RunningWinDivert> {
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

    // Diverted connections reach the relay as inbound ones. Without this
    // Windows Firewall drops them unless the user allowed the program.
    let admit = match crate::wfp::windows_wfp::WfpSession::admit_relay(tcp_relay_port) {
        Ok(session) => Some(session),
        Err(err) => {
            tracing::warn!(%err, "Windows Firewall may refuse connections to the relay");
            None
        }
    };

    let handle = match open(tcp_relay_port, udp_relay_port) {
        Ok(handle) => Arc::new(handle),
        Err(err) => {
            for addr in &registered_listeners {
                loop_guard.unregister_listener(*addr);
            }
            return Err(err);
        }
    };

    let ctx_swap = Arc::new(ArcSwap::from(Arc::clone(&ctx)));
    let policy_epoch = Arc::new(AtomicU64::new(1));
    let bitmap = Arc::new(PortDecisionBitmap::new());
    let flows = Arc::new(DivertedFlowTable::new());
    let running = Arc::new(AtomicBool::new(true));
    let (shutdown, rx) = watch::channel(false);
    let (udp_tx, udp_rx) =
        tokio::sync::mpsc::channel::<win_worker::DivertedUdpDatagram<H::Addr>>(512);
    let (decision_tx, decision_rx) =
        std::sync::mpsc::channel::<win_worker::DecisionEvent<H::Addr>>();
    let queued_pkts = Arc::new(std::sync::atomic::AtomicUsize::new(0));

    let dec_handle = Arc::clone(&handle);
    let dec_ctx = Arc::clone(&ctx_swap);
    let dec_policy = Arc::clone(&policy_epoch);
    let dec_bitmap = Arc::clone(&bitmap);
    let dec_flows = Arc::clone(&flows);
    let dec_tx = decision_tx.clone();
    let dec_queued = Arc::clone(&queued_pkts);
    let dec_udp_tx = udp_tx.clone();
    let decision_thread = match std::thread::Builder::new()
        .name(format!("{}-decision", H::NAME))
        .spawn(move || {
            win_worker::decision_loop(
                dec_handle,
                dec_ctx,
                dec_policy,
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
        .name(format!("{}-packet", H::NAME))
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
    let relay_policy = Arc::clone(&policy_epoch);
    let relay_flows = Arc::clone(&flows);
    let relay_thread = match std::thread::Builder::new()
        .name(format!("{}-relay", H::NAME))
        .spawn(move || {
            win_worker::relay_loop(
                relay,
                relay_handle,
                relay_ctx,
                relay_policy,
                relay_flows,
                udp_rx,
                rx,
            );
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
        H::NAME,
        format!(
            "Started the {} transparent engine (TCP relay :{tcp_relay_port}, UDP relay :{udp_relay_port})",
            H::NAME
        ),
    );

    Ok(RunningWinDivert {
        ctx_swap,
        policy_epoch,
        bitmap,
        handle,
        running,
        shutdown,
        stop_decisions: Box::new(move || {
            let _ = decision_tx.send(win_worker::DecisionEvent::Shutdown);
        }),
        packet_thread,
        decision_thread,
        relay_thread,
        tcp_relay_port,
        udp_relay_port,
        registered_listeners,
        _admit: admit,
    })
}

impl Default for WinDivertEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl WinDivertEngine {
    pub fn new() -> Self {
        Self::with(Capture::WinDivert)
    }

    /// The same engine capturing through the WinpkFilter NDIS driver.
    pub fn ndis() -> Self {
        Self::with(Capture::Ndis)
    }

    fn with(capture: Capture) -> Self {
        Self {
            capture,
            #[cfg(windows)]
            state: Mutex::new(None),
            #[cfg(not(windows))]
            _state: Mutex::new(()),
        }
    }

    fn verify_prerequisites(&self) -> Result<()> {
        let env = probe_host(None);
        let readiness = assess_engine(self.capture.mode(), &env);
        let label = self.capture.label();
        match readiness.level {
            ReadinessLevel::Ready => Ok(()),
            _ => {
                if let Some(hint) = readiness.search_hint {
                    bail!("{label} 引擎未就绪：{}（{}）", readiness.reason, hint);
                }
                bail!("{label} 引擎未就绪：{}", readiness.reason);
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
        self.capture.mode()
    }

    fn name(&self) -> &'static str {
        match self.capture {
            Capture::WinDivert => "Windows WinDivert 透明包拦截引擎 (ProxyBridge 架构)",
            Capture::Ndis => "Windows NDIS 过滤驱动引擎 (WinpkFilter)",
        }
    }

    fn stage(&self) -> ImplementationStage {
        match (self.capture.supported(), self.capture) {
            (false, _) => ImplementationStage::PreRegisteredStub,
            (true, Capture::WinDivert) => ImplementationStage::Real,
            // Only run on CI machines so far.
            (true, Capture::Ndis) => ImplementationStage::Experimental,
        }
    }

    fn capabilities(&self) -> EngineCapabilities {
        let supported = self.capture.supported();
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
            ensure!(self.state.lock().is_none(), "数据包引擎已在运行");
        }
        self.verify_prerequisites()
    }

    fn start(&self, ctx: Arc<EngineContext>) -> Result<()> {
        #[cfg(windows)]
        {
            let mut guard = self.state.lock();
            ensure!(guard.is_none(), "数据包引擎已在运行");
            self.verify_prerequisites()?;
            *guard = Some(match self.capture {
                Capture::WinDivert => launch(ctx, |tcp_port, udp_port| {
                    let filter = nat::build_divert_filter(tcp_port, udp_port);
                    ffi::WinDivertHandle::open(&filter, 0)
                })?,
                // The driver has no port filter to set: it hands over every
                // outbound frame and the shared decisions sort them out.
                Capture::Ndis => {
                    crate::ndis_engine::install::ensure_driver(&|_| {})?;
                    launch(ctx, |_, _| crate::ndis_engine::driver::NdisHandle::open())?
                }
            });
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = ctx;
            bail!("数据包拦截引擎仅支持 Windows 平台")
        }
    }

    fn replace_context(&self, ctx: Arc<EngineContext>) -> Result<()> {
        #[cfg(windows)]
        {
            let guard = self.state.lock();
            let run = guard.as_ref().context("数据包引擎尚未启动")?;
            ensure!(
                !run.packet_thread.is_finished()
                    && !run.decision_thread.is_finished()
                    && !run.relay_thread.is_finished(),
                "数据包引擎工作线程已退出"
            );
            run.ctx_swap.store(ctx);
            run.policy_epoch.fetch_add(1, Ordering::AcqRel);
            run.bitmap.clear_direct();
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = ctx;
            bail!("数据包引擎仅支持 Windows 平台")
        }
    }

    fn on_rules_reloaded(&self, _rule_version: u64) -> Result<()> {
        #[cfg(windows)]
        {
            if let Some(run) = self.state.lock().as_ref() {
                run.policy_epoch.fetch_add(1, Ordering::AcqRel);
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
            (run.stop_decisions)();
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
                self.capture.label(),
                format!("Stopped the packet engine (relays :{tcp_p}/:{udp_p} closed cleanly)"),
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
    use super::io::{Outbox, PacketAddr, PacketIo};
    use super::nat::{
        action_fails_closed, build_udp_reply_packet, inspect_packet, ip_packet_len,
        redirect_to_relay, redirect_to_relay_with, relay_peer_matches, restore_relay_reply_with,
        DivertedFlow, DivertedFlowTable, FlowKey, PortDecisionBitmap, UdpFlowKey,
    };
    use super::verdict::{UdpDecision, UdpVerdicts};
    use crate::sniff::{self, Found};
    use crate::transparent::{Intercepted, Relay};
    use crate::tun::device::OutboundGuard;
    use crate::tun::upstream::{self, UdpReply};
    use crate::EngineContext;
    use anyhow::{Context, Result};
    use arc_swap::ArcSwap;
    use parking_lot::RwLock;
    use proxyfilter_core::{
        ConnectionRecord, ConnectionState, RuleAction, RuleSource, TransportProtocol,
    };
    use std::collections::{HashMap, VecDeque};
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, UdpSocket};
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
    use tokio::sync::{mpsc, watch};

    /// Diverted connections share the data plane of the redirect engines. The
    /// decision thread exempts our own process, so upstream needs no marking.
    fn relay_of<H: PacketIo>() -> Relay {
        Relay {
            mode: H::MODE,
            unknown_name: H::NAME,
            guard: OutboundGuard::None,
        }
    }

    fn intercepted(flow: DivertedFlow) -> Intercepted {
        let owner = (flow.pid != 0).then_some(crate::process::RunningProcessInfo {
            pid: flow.pid,
            is_proxy_core: false,
            name: flow.process_name,
            path: flow.process_path,
        });
        Intercepted {
            src: flow.orig_src,
            dst: flow.orig_dst,
            domain: None,
            owner,
            local: None,
        }
    }

    struct ActiveTcpGuard(Arc<AtomicUsize>);
    impl Drop for ActiveTcpGuard {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::AcqRel);
        }
    }

    pub(crate) struct DivertedUdpDatagram<A> {
        pub(crate) flow: DivertedFlow,
        pub(crate) payload: Vec<u8>,
        pub(crate) reply_addr: A,
    }

    #[derive(Clone)]
    struct UdpSessionEntry<A> {
        id: u64,
        tx: mpsc::Sender<(Vec<u8>, A)>,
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

    pub(crate) struct PendingPacket<A> {
        pub(crate) meta: super::nat::PacketMeta,
        pub(crate) bytes: Vec<u8>,
        pub(crate) addr: A,
    }

    pub(crate) enum DecisionEvent<A> {
        Packet(PendingPacket<A>),
        Owner(
            (u8, SocketAddr, SocketAddr),
            Option<crate::process::RunningProcessInfo>,
            /// Decide now, even if the host name is still incomplete.
            bool,
        ),
        Shutdown,
    }

    /// How the relay knows a diverted connection: by the address it accepts it
    /// from, which a reflecting capture turns into the one the app called.
    fn tcp_key<H: PacketIo>(meta: &super::nat::PacketMeta) -> FlowKey {
        let ip = if H::REFLECTS { meta.dst } else { meta.src }.ip();
        FlowKey {
            proto: 6,
            is_ipv6: meta.is_ipv6,
            src_ip: ip.to_canonical(),
            src_port: meta.src.port(),
        }
    }

    /// Temporary: switches one change of the new packet path back off.
    fn pf_off(name: &str) -> bool {
        std::env::var_os(name).is_some() || std::env::var_os("PF_WD_ALL").is_some()
    }

    /// Temporary: the first packets of each kind, for diagnosis.
    fn pf_trace(kind: usize, text: impl FnOnce() -> String) {
        static SEEN: [AtomicUsize; 8] = [const { AtomicUsize::new(0) }; 8];
        if SEEN[kind].fetch_add(1, Ordering::Relaxed) < 8 {
            eprintln!("PFWD {}", text());
        }
    }

    fn relay_workers() -> usize {
        std::thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 8))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn packet_loop<H: PacketIo>(
        handle: Arc<H>,
        ctx_swap: Arc<ArcSwap<EngineContext>>,
        bitmap: Arc<PortDecisionBitmap>,
        flows: Arc<DivertedFlowTable>,
        running: Arc<AtomicBool>,
        tcp_relay_port: u16,
        udp_relay_port: u16,
        decision_tx: std::sync::mpsc::Sender<DecisionEvent<H::Addr>>,
        queued_pkts: Arc<AtomicUsize>,
    ) {
        let mut buf = vec![0u8; 256 * 1024];
        let mut addrs = Vec::new();
        let mut out = Outbox::new();
        let mut consecutive_errors = 0u32;

        while running.load(Ordering::Acquire) {
            let Ok(total) = handle.recv_batch(&mut buf, &mut addrs) else {
                if !running.load(Ordering::Acquire) {
                    break;
                }
                consecutive_errors = consecutive_errors.saturating_add(1);
                if consecutive_errors >= 64 {
                    tracing::warn!(
                        errors = consecutive_errors,
                        "{} recv failed repeatedly; stopping packet loop",
                        H::NAME
                    );
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
                continue;
            };
            consecutive_errors = 0;
            let bypass_lan = ctx_swap.load().dns_cfg.load().bypass_lan_multicast;
            let count = addrs.len();
            let mut at = 0usize;
            let helper = pf_off("PF_WD_HELPER");
            let full_sum = pf_off("PF_WD_FULLSUM");
            let mut all_inplace = !helper;
            // Packets whose bounds were read; only these go back to the driver.
            let mut parsed = count;
            for idx in 0..count {
                let len = if count == 1 {
                    total
                } else {
                    match ip_packet_len(&buf[at..total]) {
                        Some(len) => len,
                        None => {
                            eprintln!("PFSTAT batch stop count={count} at={at} total={total} head={:02x?}", &buf[at..total.min(at + 8)]);
                            parsed = idx;
                            break;
                        }
                    }
                };
                let (prev_buf, cur_buf) = buf.split_at_mut(at);
                let pkt = &mut cur_buf[..len];
                at += len;
                let (prev_addrs, cur_addrs) = addrs.split_at_mut(idx);
                let addr = &mut cur_addrs[0];
                let Some(meta) = inspect_packet(pkt) else {
                    if !all_inplace {
                        out.push(pkt, *addr, false);
                    }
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
                    if let Some(orig_dst) = flows.orig_dst_and_touch(&key) {
                        let csum_ok = !full_sum && addr.checksums_valid(meta.proto, meta.is_ipv6);
                        if meta.proto == 6 {
                            pf_trace(0, || {
                                format!(
                                    "leg2 flags={:#x} csum_ok={csum_ok} {}->{} len={}",
                                    meta.tcp_flags,
                                    meta.src,
                                    meta.dst,
                                    pkt.len()
                                )
                            });
                        }
                        if restore_relay_reply_with(pkt, orig_dst, H::REFLECTS, csum_ok) {
                            addr.set_outbound(false);
                            addr.set_impostor(true);
                            addr.mark_checksums_valid();
                            if !all_inplace {
                                out.push(pkt, *addr, helper);
                            }
                            continue;
                        }
                    }
                    if meta.proto == 6 {
                        pf_trace(1, || {
                            format!(
                                "leg2 NOFLOW flags={:#x} {}->{}",
                                meta.tcp_flags, meta.src, meta.dst
                            )
                        });
                    }
                    if !all_inplace {
                        out.push(pkt, *addr, false);
                    }
                    continue;
                }

                // Never divert loopback, multicast, unspecified, link-local, or broadcast traffic.
                if meta.dst.ip().is_loopback()
                    || meta.dst.ip().is_multicast()
                    || meta.dst.ip().is_unspecified()
                    || (bypass_lan && proxyfilter_core::is_multicast_or_link_local(meta.dst.ip()))
                {
                    if !all_inplace {
                        out.push(pkt, *addr, false);
                    }
                    continue;
                }

                // Fast-path: 1 atomic load for already-decided direct TCP source ports!
                if meta.proto == 6 {
                    let is_syn = (meta.tcp_flags & 0x02) != 0 && (meta.tcp_flags & 0x10) == 0;
                    let is_fin_rst = (meta.tcp_flags & 0x05) != 0;
                    let is_rst = (meta.tcp_flags & 0x04) != 0;
                    if !is_syn {
                        if let Some(is_direct) = bitmap.lookup(meta.src.port(), meta.is_ipv6) {
                            if is_direct {
                                if is_fin_rst {
                                    bitmap.clear_port(meta.src.port(), meta.is_ipv6);
                                }
                                if !all_inplace {
                                    out.push(pkt, *addr, false);
                                }
                                continue;
                            }
                            // Established intercepted TCP flow -> redirect to local TCP relay.
                            flows.touch(&tcp_key::<H>(&meta));
                            let csum_ok =
                                !full_sum && addr.checksums_valid(meta.proto, meta.is_ipv6);
                            pf_trace(2, || {
                                format!(
                                    "leg1 flags={:#x} csum_ok={csum_ok} {}->{} len={}",
                                    meta.tcp_flags,
                                    meta.src,
                                    meta.dst,
                                    pkt.len()
                                )
                            });
                            if redirect_to_relay_with(pkt, tcp_relay_port, H::REFLECTS, csum_ok)
                                .is_some()
                            {
                                if is_rst {
                                    bitmap.clear_port(meta.src.port(), meta.is_ipv6);
                                }
                                addr.set_outbound(false);
                                addr.set_impostor(true);
                                addr.mark_checksums_valid();
                                if !all_inplace {
                                    out.push(pkt, *addr, helper);
                                }
                                continue;
                            }
                        }
                    }
                }

                // First packet diverted to the decision thread: switch from zero-copy
                // inplace send to `out` containing only packets still being reinjected.
                if all_inplace {
                    all_inplace = false;
                    let mut p_at = 0usize;
                    for prev_addr in prev_addrs.iter() {
                        let Some(plen) = ip_packet_len(&prev_buf[p_at..]) else {
                            break;
                        };
                        out.push(&prev_buf[p_at..p_at + plen], *prev_addr, false);
                        p_at += plen;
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
                        addr: *addr,
                    }))
                    .is_err()
                {
                    queued_pkts.fetch_sub(1, Ordering::AcqRel);
                }
            }
            if all_inplace {
                if !handle.send_batch_inplace(&buf[..at], &addrs[..parsed]) {
                    let mut p_at = 0usize;
                    for addr in &mut addrs[..parsed] {
                        let plen = if count == 1 {
                            total
                        } else {
                            match ip_packet_len(&buf[p_at..at]) {
                                Some(l) => l,
                                None => break,
                            }
                        };
                        let _ = handle.send(&mut buf[p_at..p_at + plen], addr, false);
                        p_at += plen;
                    }
                }
            } else {
                handle.flush(&mut out);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn decision_loop<H: PacketIo>(
        handle: Arc<H>,
        ctx_swap: Arc<ArcSwap<EngineContext>>,
        policy_epoch: Arc<AtomicU64>,
        bitmap: Arc<PortDecisionBitmap>,
        flows: Arc<DivertedFlowTable>,
        tcp_relay_port: u16,
        udp_tx: mpsc::Sender<DivertedUdpDatagram<H::Addr>>,
        owner_tx: std::sync::mpsc::Sender<DecisionEvent<H::Addr>>,
        rx: std::sync::mpsc::Receiver<DecisionEvent<H::Addr>>,
        queued_pkts: Arc<AtomicUsize>,
    ) {
        let self_pid = std::process::id();
        let mut pending = super::PendingOwnerQueue::<PendingPacket<H::Addr>>::new(
            MAX_PENDING_OWNER_FLOWS,
            MAX_PENDING_PKTS_PER_FLOW,
        );

        let mut verdicts = UdpVerdicts::default();
        // QUIC flows whose hello is still incomplete, in the order they expire.
        let mut half: VecDeque<HalfHello> = VecDeque::new();

        loop {
            let event = match half.front() {
                None => rx.recv().ok(),
                Some(first) => match rx.recv_timeout(first.until - Instant::now().min(first.until))
                {
                    Ok(event) => Some(event),
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => None,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => half
                        .pop_front()
                        .map(|late| DecisionEvent::Owner(late.key, late.owner, true)),
                },
            };
            let Some(event) = event else { break };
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
                                let _ = tx.send(DecisionEvent::Owner(key, owner, false));
                            },
                        );
                    } else if let Some(at) = half.iter().position(|h| h.key == key) {
                        if pending.waiting(&key).map(quic_hello) != Some(Found::More) {
                            if let Some(done) = half.remove(at) {
                                let _ = owner_tx.send(DecisionEvent::Owner(key, done.owner, true));
                            }
                        }
                    }
                }
                DecisionEvent::Owner(key, owner, last_chance) => {
                    let ctx = ctx_swap.load_full();
                    let policy = (policy_epoch.load(Ordering::Acquire), ctx.rules.version());
                    verdicts.follow(policy);
                    let pid = owner.as_ref().map_or(0, |p| p.pid);
                    let idle = Duration::from_secs(
                        ctx.dns_cfg.load().udp_session_timeout_secs.clamp(1, 86_400),
                    );
                    if !last_chance
                        && key.0 == 17
                        && pending.waiting(&key).map(quic_hello) == Some(Found::More)
                        && !verdicts.knows_live(&(key.1, key.2), pid, idle)
                        && sniff::wants_host(
                            &ctx,
                            &ctx.rules.snapshot(),
                            sniff::app_of(owner.as_ref()),
                            key.2,
                            TransportProtocol::Udp,
                        )
                    {
                        let until = Instant::now() + sniff::QUIC_WAIT;
                        half.push_back(HalfHello { key, owner, until });
                        continue;
                    }
                    let packets = pending.take(&key);
                    dispatch_resolved_flow(
                        packets,
                        owner,
                        self_pid,
                        &*handle,
                        &ctx,
                        &bitmap,
                        &flows,
                        &mut verdicts,
                        tcp_relay_port,
                        &udp_tx,
                    );
                }
            }
        }
    }

    /// A QUIC flow waiting for the rest of its ClientHello.
    struct HalfHello {
        key: (u8, SocketAddr, SocketAddr),
        owner: Option<crate::process::RunningProcessInfo>,
        until: Instant,
    }

    fn quic_hello<A>(packets: &VecDeque<PendingPacket<A>>) -> Found {
        let payloads: Vec<Vec<u8>> = packets.iter().filter_map(udp_payload).collect();
        sniff::quic_host(&payloads)
    }

    fn udp_payload<A>(pkt: &PendingPacket<A>) -> Option<Vec<u8>> {
        let bytes = pkt.bytes.get(pkt.meta.l4_offset + 8..pkt.meta.total_len)?;
        Some(bytes.to_vec())
    }

    #[allow(clippy::too_many_arguments)]
    fn dispatch_resolved_flow<H: PacketIo>(
        packets: VecDeque<PendingPacket<H::Addr>>,
        owner: Option<crate::process::RunningProcessInfo>,
        self_pid: u32,
        handle: &H,
        ctx: &EngineContext,
        bitmap: &PortDecisionBitmap,
        flows: &DivertedFlowTable,
        verdicts: &mut UdpVerdicts,
        tcp_relay_port: u16,
        udp_tx: &mpsc::Sender<DivertedUdpDatagram<H::Addr>>,
    ) {
        let Some(meta) = packets.front().map(|first| first.meta) else {
            return;
        };
        let (pid, proc_name, proc_path) =
            owner
                .map(|p| (p.pid, p.name, p.path))
                .unwrap_or((0, String::new(), String::new()));

        // Self-process exemption: never loop ProxyFilterGUI's own outbound sockets!
        if pid == self_pid {
            if meta.proto == 6 {
                bitmap.mark_direct(meta.src.port(), meta.is_ipv6);
            }
            for mut pkt in packets {
                let _ = handle.send(&mut pkt.bytes, &mut pkt.addr, false);
            }
            return;
        }

        let transport = if meta.proto == 6 {
            TransportProtocol::Tcp
        } else {
            TransportProtocol::Udp
        };
        let dns = ctx.dns_cfg.load_full();
        let snapshot = ctx.rules.snapshot();
        let app = (pid, proc_name.as_str(), proc_path.as_str());
        let is_syn = meta.proto == 6 && meta.tcp_flags & 0x12 == 0x02;
        // The relay reads the host name and decides such a connection. One that
        // was already open when capture started has sent its name long ago.
        let undecided =
            is_syn && sniff::wants_host(ctx, &snapshot, app, meta.dst, TransportProtocol::Tcp);
        let idle = Duration::from_secs(dns.udp_session_timeout_secs.clamp(1, 86_400));
        let known = (meta.proto == 17)
            .then(|| verdicts.get(&(meta.src, meta.dst), pid, idle))
            .flatten();
        let repeated = known.is_some();
        let UdpDecision {
            mut outcome,
            host,
            named,
        } = known.unwrap_or_else(|| {
            let host = (meta.proto == 17
                && sniff::wants_host(ctx, &snapshot, app, meta.dst, transport))
            .then(|| quic_hello(&packets).host())
            .flatten();
            let (outcome, by_name) =
                sniff::evaluate_named(ctx, &snapshot, app, host.as_deref(), meta.dst, transport);
            let decision = UdpDecision {
                named: by_name && matches!(outcome.action, RuleAction::Proxy(_)),
                outcome,
                host,
            };
            if meta.proto == 17 {
                verdicts.put((meta.src, meta.dst), pid, decision.clone(), idle);
            }
            decision
        });
        let decided = outcome.clone();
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
        // A proxy that connects to the name resolves it itself: no local IPv6 address leaks.
        let ipv6_blocked = meta.is_ipv6
            && !named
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
        if !undecided && (action_fails_closed(&outcome.action) || udp_blocked || ipv6_blocked) {
            if meta.proto == 6 {
                // Clear any stale `intercept` bit/entry when a reused port's SYN is blocked.
                bitmap.clear_port(meta.src.port(), meta.is_ipv6);
                flows.remove(&tcp_key::<H>(&meta));
            }
            // Fail closed for Block and an unresolved AdaptiveGroup. The app gets
            // a reset, as from a firewall reject, instead of a long wait.
            if is_syn {
                for pkt in &packets {
                    if let Some(mut reply) = crate::tun::stack::build_tcp_reset(&pkt.bytes) {
                        let mut addr = pkt.addr;
                        addr.set_outbound(false);
                        addr.set_impostor(true);
                        addr.mark_checksums_valid();
                        let _ = handle.send(&mut reply, &mut addr, true);
                    }
                }
            }
            let record = ConnectionRecord {
                id: next_divert_conn_id(),
                timestamp_ms: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64,
                pid,
                process_name: if proc_name.is_empty() {
                    H::NAME.into()
                } else {
                    proc_name
                },
                process_path: proc_path,
                protocol: transport,
                is_ipv6: meta.is_ipv6,
                src_addr: meta.src.to_string(),
                dst_host: host.unwrap_or_else(|| meta.dst.ip().to_string()),
                dst_ip: Some(meta.dst.ip()),
                dst_port: meta.dst.port(),
                rule_name: outcome.rule_name,
                rule_source: outcome.rule_source,
                action_label: outcome.action.summary(),
                engine_used: H::MODE,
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
            if !flow.block() && !repeated {
                // A resent SYN of an attempt that is already counted.
                snapshot.uncount(&decided);
            }
            return;
        }

        match outcome.action {
            RuleAction::Direct if !undecided => {
                if meta.proto == 6 {
                    bitmap.mark_direct(meta.src.port(), meta.is_ipv6);
                }
                for mut pkt in packets {
                    let _ = handle.send(&mut pkt.bytes, &mut pkt.addr, false);
                }
            }
            _ => {
                let flow = DivertedFlow {
                    orig_src: meta.src,
                    orig_dst: meta.dst,
                    host,
                    named,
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
                    // The relay evaluates the rules again and counts the hit.
                    snapshot.uncount(&decided);
                    bitmap.mark_intercept(meta.src.port(), meta.is_ipv6);
                    flows.insert(tcp_key::<H>(&meta), flow);
                    for mut pkt in packets {
                        if redirect_to_relay(&mut pkt.bytes, tcp_relay_port, H::REFLECTS).is_some()
                        {
                            pkt.addr.set_outbound(false);
                            pkt.addr.set_impostor(true);
                            pkt.addr.mark_checksums_valid();
                            let _ = handle.send(&mut pkt.bytes, &mut pkt.addr, true);
                        }
                    }
                } else {
                    for pkt in packets {
                        if let Some(payload) = udp_payload(&pkt) {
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
        }
    }

    pub fn relay_loop<H: PacketIo>(
        relay: RelaySockets,
        handle: Arc<H>,
        ctx_swap: Arc<ArcSwap<EngineContext>>,
        policy_epoch: Arc<AtomicU64>,
        flows: Arc<DivertedFlowTable>,
        mut udp_rx: mpsc::Receiver<DivertedUdpDatagram<H::Addr>>,
        mut rx: watch::Receiver<bool>,
    ) {
        let Ok(rt) = (if pf_off("PF_WD_ST") {
            tokio::runtime::Builder::new_current_thread()
        } else {
            tokio::runtime::Builder::new_multi_thread()
        })
        .worker_threads(relay_workers())
        .thread_name("windivert-relay")
        .enable_all()
        .max_blocking_threads(16)
        .build() else {
            return;
        };
        rt.block_on(async move {
            let (Ok(tcp4), Ok(tcp6)) = (
                tokio::net::TcpListener::from_std(relay.tcp4),
                tokio::net::TcpListener::from_std(relay.tcp6),
            ) else {
                return;
            };
            // Keep the reserved UDP relay sockets alive while the capture is active.
            let _udp_keepalive = (relay.udp4, relay.udp6);
            let udp_sessions: Arc<RwLock<HashMap<UdpFlowKey, UdpSessionEntry<H::Addr>>>> =
                Arc::new(RwLock::new(HashMap::new()));
            let active_tcp = Arc::new(AtomicUsize::new(0));
            let mut udp_policy: Option<(u64, u64)> = None;
            let mut prune_tick = tokio::time::interval(Duration::from_secs(30));

            // Handle one accepted TCP connection from the family-specific relay.
            macro_rules! on_tcp {
                ($accepted:expr) => {{
                    let Ok((client, peer)) = $accepted else {
                        continue;
                    };
                    let key = FlowKey::from_peer(6, peer);
                    pf_trace(3, || format!("accept {peer}"));
                    // Validate peer identity before mutating `active`/`closed_at` so a
                    // mismatched local connect cannot close another client's active flow.
                    let Some((flow_id, flow_meta)) = flows.mark_active_if(&key, |flow| {
                        let expected = if H::REFLECTS {
                            flow.orig_dst
                        } else {
                            flow.orig_src
                        };
                        relay_peer_matches(peer.ip(), expected.ip())
                    }) else {
                        continue;
                    };
                    let ctx = ctx_swap.load_full();
                    let limit = crate::limits::flow_limit(&ctx);
                    if active_tcp.load(Ordering::Relaxed) >= limit {
                        crate::limits::note_limit_reached(&ctx, H::MODE.short_name(), limit);
                        flows.mark_closed(&key, flow_id);
                        continue;
                    }
                    active_tcp.fetch_add(1, Ordering::AcqRel);
                    let tcp_guard = ActiveTcpGuard(Arc::clone(&active_tcp));
                    let flows_c = Arc::clone(&flows);
                    tokio::spawn(async move {
                        let _tcp_guard = tcp_guard;
                        let _ = client.set_nodelay(true);
                        relay_of::<H>().tcp(ctx, client, intercepted(flow_meta)).await;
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
                        let policy = (policy_epoch.load(Ordering::Acquire), ctx.rules.version());
                        if udp_policy != Some(policy) {
                            // Mirror `UdpHub`: drop cached 4-tuple sessions on context or rule reloads.
                            udp_sessions.write().clear();
                            udp_policy = Some(policy);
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
                            crate::limits::note_limit_reached(&ctx, H::MODE.short_name(), limit);
                            continue;
                        }
                        let (tx, rx_pkt) = mpsc::channel::<(Vec<u8>, H::Addr)>(32);
                        let _ = tx.try_send(item);
                        let session_id = next_udp_session_id();
                        udp_sessions.write().insert(
                            session_key,
                            UdpSessionEntry { id: session_id, tx },
                        );
                        let sessions_c = Arc::clone(&udp_sessions);
                        let handle_c = Arc::clone(&handle);
                        tokio::spawn(async move {
                            handle_diverted_udp(handle_c, ctx, dgram.flow, rx_pkt).await;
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

    /// Relay one UDP flow over the data plane shared with TUN and the redirect
    /// engines, and hand its replies back to the app as packets.
    async fn handle_diverted_udp<H: PacketIo>(
        handle: Arc<H>,
        ctx: Arc<EngineContext>,
        meta: DivertedFlow,
        mut rx_from_client: mpsc::Receiver<(Vec<u8>, H::Addr)>,
    ) {
        let (src, dst) = (meta.orig_src, meta.orig_dst);
        let idle =
            Duration::from_secs(ctx.dns_cfg.load().udp_session_timeout_secs.clamp(1, 86_400));
        let Some(target) = meta.udp_target(&ctx, relay_of::<H>()) else {
            return;
        };
        let (to_upstream, from_client) = mpsc::channel::<Vec<u8>>(32);
        let (reply_tx, mut replies) = mpsc::channel::<Vec<u8>>(32);
        let relay = upstream::run_udp(target, src, idle, from_client, UdpReply::Payload(reply_tx));
        tokio::pin!(relay);
        let mut to_upstream = Some(to_upstream);
        let mut back: Option<H::Addr> = None;
        loop {
            tokio::select! {
                biased;
                Some(reply) = replies.recv() => {
                    let Some(mut addr) = back else { continue; };
                    let Some(mut packet) = build_udp_reply_packet(dst, src, &reply) else {
                        continue;
                    };
                    if handle.send(&mut packet, &mut addr, true).is_err() {
                        // Without a sender the relay ends and closes its record.
                        to_upstream = None;
                    }
                }
                datagram = rx_from_client.recv(), if to_upstream.is_some() => match datagram {
                    Some((payload, addr)) => {
                        back = Some(addr);
                        if let Some(tx) = &to_upstream {
                            // A full queue drops the datagram, as the network would.
                            let _ = tx.try_send(payload);
                        }
                    }
                    None => to_upstream = None,
                },
                () = &mut relay => break,
            }
        }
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
        assert_eq!(queue.waiting(&f1).map(|w| w.len()), Some(3));
        assert!(queue.waiting(&f2).is_none());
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
