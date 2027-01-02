//! L8: ProxyBridge-inspired Windows WinDivert 2.2 transparent TCP/UDP engine.
//!
//! Dynamically loads WHQL-signed `WinDivert.dll` + `WinDivert64.sys`/`WinDivert32.sys`,
//! maintains a lock-free 65536-port decision bitmap for zero-lock direct pass-through,
//! caches decided UDP flows on a policy-stamped fast path, reassembles IPv4/IPv6
//! fragments before rule evaluation, shares Full-Cone NAT (EIM + EIF) sessions via
//! [`crate::tun::eim`], and cleanly unwinds via `WinDivertShutdown`/`WinDivertClose`.

#[cfg(windows)]
pub mod ffi;
#[cfg(windows)]
pub(crate) mod io;
pub mod nat;
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
mod udp_flow;
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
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
#[cfg(windows)]
use parking_lot::RwLock;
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
    let fast_path = Arc::new(RwLock::new(win_worker::UdpFastPath::new()));
    let flows = Arc::new(DivertedFlowTable::new());
    let running = Arc::new(AtomicBool::new(true));
    let (shutdown, rx) = watch::channel(false);
    let (udp_tx, udp_rx) = tokio::sync::mpsc::channel::<win_worker::DivertedUdpDatagram<H::Addr>>(
        win_worker::UDP_TX_CAPACITY,
    );
    let (decision_tx, decision_rx) =
        std::sync::mpsc::channel::<win_worker::DecisionEvent<H::Addr>>();
    let queued_pkts = Arc::new(std::sync::atomic::AtomicUsize::new(0));

    let dec_handle = Arc::clone(&handle);
    let dec_ctx = Arc::clone(&ctx_swap);
    let dec_policy = Arc::clone(&policy_epoch);
    let dec_bitmap = Arc::clone(&bitmap);
    let dec_fast_path = Arc::clone(&fast_path);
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
                dec_fast_path,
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
    let pkt_policy = Arc::clone(&policy_epoch);
    let pkt_bitmap = Arc::clone(&bitmap);
    let pkt_fast_path = Arc::clone(&fast_path);
    let pkt_udp_tx = udp_tx;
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
                pkt_policy,
                pkt_bitmap,
                pkt_fast_path,
                pkt_udp_tx,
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
        action_fails_closed, build_udp_reply_packet, inspect_packet, ip_packet_len, is_ip_fragment,
        packet_df_set, redirect_to_relay, relay_peer_matches, restore_relay_reply, DivertedFlow,
        DivertedFlowTable, FlowKey, PortDecisionBitmap, UdpFlowKey,
    };
    use super::verdict::{PolicyStamp, PolicyToken, UdpDecision, UdpVerdicts};
    use crate::sniff::{self, Found};
    use crate::transparent::{Intercepted, Relay};
    use crate::tun::device::OutboundGuard;
    use crate::tun::eim::{
        self, EimCommand, EimDatagram, EimOutboundPacket, EimReplySink, EimTransportConfig,
        EimTransportHandle, EimTransportKey, UdpRouteFingerprint, EIM_CHANNEL_CAPACITY,
    };
    use crate::tun::fragments::{self, Reassembler};
    use crate::tun::stack::{
        build_frag_needed, build_port_unreachable, effective_udp_mtu, looks_like_quic_packet,
        udp_policy_block_reason_for_payload,
    };
    use crate::tun::upstream::{self, UdpReply, UpstreamTarget};
    use crate::EngineContext;
    use anyhow::{Context, Result};
    use arc_swap::ArcSwap;
    use parking_lot::RwLock;
    use proxyfilter_core::{
        ConnectionRecord, ConnectionState, MemLogCategory, MemLogLevel, RuleAction, RuleSource,
        TransportProtocol,
    };
    use std::collections::{BTreeMap, HashMap, VecDeque};
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, UdpSocket};
    use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
    use tokio::sync::{mpsc, watch};

    pub(super) const UDP_TX_CAPACITY: usize = 2048;
    const UDP_REPLY_CHANNEL_CAPACITY: usize = 256;
    const EIM_REPLY_SINK_CAPACITY: usize = 1024;
    const MAX_FAST_PATH_FLOWS: usize = 16_384;
    const MAX_REPLY_ADDRS: usize = 16_384;
    const MAX_QUEUED_DECISION_PKTS: usize = 1024;
    const MAX_PENDING_OWNER_FLOWS: usize = 512;
    const MAX_PENDING_PKTS_PER_FLOW: usize = 32;

    type ReplyAddrMap<A> = Arc<RwLock<HashMap<SocketAddr, (A, Instant)>>>;

    #[inline]
    fn canonical_addr(addr: SocketAddr) -> SocketAddr {
        SocketAddr::new(addr.ip().to_canonical(), addr.port())
    }

    /// Cached decision used by `packet_loop` to keep active UDP flows off
    /// `decision_loop` and `GetExtendedUdpTable`.
    #[derive(Clone)]
    pub(super) enum UdpFastVerdict {
        Direct,
        Intercept {
            flow: Box<DivertedFlow>,
            effective_mtu: u16,
        },
        Block {
            send_unreachable: bool,
        },
    }

    struct FastPathEntry {
        verdict: UdpFastVerdict,
        last_seen_ms: AtomicI64,
        idle_ms: i64,
        seq: u64,
    }

    /// Bounded, policy-stamped UDP fast-path table shared between `packet_loop`
    /// (read-lock hot path with throttled atomic activity updates) and
    /// `decision_loop` (updates & invalidation).
    pub(super) struct UdpFastPath {
        epoch: Instant,
        policy: Option<PolicyStamp>,
        entries: HashMap<UdpFlowKey, FastPathEntry>,
        order: BTreeMap<u64, UdpFlowKey>,
        next_seq: u64,
    }

    impl UdpFastPath {
        pub(super) fn new() -> Self {
            Self {
                epoch: Instant::now(),
                policy: None,
                entries: HashMap::new(),
                order: BTreeMap::new(),
                next_seq: 0,
            }
        }

        #[inline]
        fn now_ms(&self) -> i64 {
            self.epoch.elapsed().as_millis().min(i64::MAX as u128) as i64
        }

        /// Look up a live fast-path decision for `key` under `stamp`.
        /// Returns `None` immediately when the policy stamp has changed.
        pub(super) fn lookup(
            &self,
            stamp: &PolicyStamp,
            key: &UdpFlowKey,
        ) -> Option<UdpFastVerdict> {
            if self.policy.as_ref() != Some(stamp) {
                return None;
            }
            let entry = self.entries.get(key)?;
            let now = self.now_ms();
            let last = entry.last_seen_ms.load(Ordering::Relaxed);
            if now.saturating_sub(last) > entry.idle_ms {
                return None;
            }
            if now.saturating_sub(last) > 1_000 {
                entry.last_seen_ms.store(now, Ordering::Relaxed);
            }
            Some(entry.verdict.clone())
        }

        /// Clear cached fast-path entries when policy changes and adopt `stamp`.
        pub(super) fn reset_for_policy(&mut self, stamp: PolicyStamp) {
            if self.policy.as_ref() != Some(&stamp) {
                self.entries.clear();
                self.order.clear();
                self.policy = Some(stamp);
            }
        }

        /// Record a decided UDP flow under `stamp`.
        pub(super) fn put(
            &mut self,
            stamp: PolicyStamp,
            key: UdpFlowKey,
            verdict: UdpFastVerdict,
            idle: Duration,
        ) {
            if self.policy.is_some() && self.policy.as_ref() != Some(&stamp) {
                // Do not publish a stale decision computed under an older policy.
                return;
            }
            self.policy = Some(stamp);
            if let Some(prev) = self.entries.remove(&key) {
                self.order.remove(&prev.seq);
            }
            let now = self.now_ms();
            while let Some((&seq, &oldest)) = self.order.first_key_value() {
                let expired = self.entries.get(&oldest).is_none_or(|e| {
                    now.saturating_sub(e.last_seen_ms.load(Ordering::Relaxed)) > e.idle_ms
                });
                if !expired && self.entries.len() < MAX_FAST_PATH_FLOWS {
                    break;
                }
                self.order.remove(&seq);
                self.entries.remove(&oldest);
            }
            self.next_seq += 1;
            let seq = self.next_seq;
            self.order.insert(seq, key);
            self.entries.insert(
                key,
                FastPathEntry {
                    verdict,
                    last_seen_ms: AtomicI64::new(now),
                    idle_ms: idle.as_millis().min(i64::MAX as u128) as i64,
                    seq,
                },
            );
        }

        #[cfg(test)]
        fn len(&self) -> usize {
            self.entries.len()
        }
    }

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

    enum RelayUdpChannel {
        Eim {
            transport_key: EimTransportKey,
            tx: mpsc::Sender<EimCommand>,
            alive: eim::SubflowAlive,
        },
        Dedicated(mpsc::Sender<Vec<u8>>),
    }

    struct RelayUdpSession {
        channel: RelayUdpChannel,
        owner: (u32, String, String),
        announced: Option<String>,
        named: bool,
        is_quic: bool,
        fingerprint: UdpRouteFingerprint,
        effective_mtu: u16,
        last_active: Instant,
        idle_timeout: Duration,
    }

    impl RelayUdpSession {
        fn is_closed(&self) -> bool {
            match &self.channel {
                RelayUdpChannel::Eim { tx, alive, .. } => tx.is_closed() || !alive.is_alive(),
                RelayUdpChannel::Dedicated(tx) => tx.is_closed(),
            }
        }

        fn owner_tuple(&self) -> (u32, &str, &str) {
            (self.owner.0, &self.owner.1, &self.owner.2)
        }

        fn try_send(
            &mut self,
            orig_dst: SocketAddr,
            payload: Vec<u8>,
        ) -> std::result::Result<(), Vec<u8>> {
            self.last_active = Instant::now();
            match &self.channel {
                RelayUdpChannel::Eim { tx, alive, .. } => {
                    if !alive.is_alive() {
                        return Err(payload);
                    }
                    let pkt = EimOutboundPacket {
                        orig_dst,
                        target_domain: self.announced.clone(),
                        named: self.named,
                        is_fake_ip: false,
                        payload,
                        flow: None,
                        alive: None,
                        effective_mtu: self.effective_mtu,
                    };
                    match tx.try_send(EimCommand::Send(pkt)) {
                        Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => Ok(()),
                        Err(mpsc::error::TrySendError::Closed(EimCommand::Send(pkt))) => {
                            Err(pkt.payload)
                        }
                        Err(mpsc::error::TrySendError::Closed(EimCommand::DropFlow(_))) => {
                            unreachable!()
                        }
                    }
                }
                RelayUdpChannel::Dedicated(tx) => match tx.try_send(payload) {
                    Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => Ok(()),
                    Err(mpsc::error::TrySendError::Closed(pkt)) => Err(pkt),
                },
            }
        }
    }

    fn next_divert_conn_id() -> u64 {
        static NEXT_ID: AtomicU64 = AtomicU64::new(800_000);
        NEXT_ID.fetch_add(1, Ordering::Relaxed)
    }

    /// Push `pkt` into `out`, splitting it into IP fragments when `pkt` exceeds
    /// `addr.max_ip_mtu()` and checksum recalculation is not requested (e.g.
    /// reassembled Direct packets leaving through a 1514-byte NDIS buffer).
    fn push_out_maybe_split<A: PacketAddr>(
        out: &mut Outbox<A>,
        pkt: &[u8],
        addr: A,
        recalc: bool,
        next_frag_id: &AtomicU32,
    ) {
        let mtu = addr.max_ip_mtu();
        if !recalc && pkt.len() > mtu {
            let id = next_frag_id.fetch_add(1, Ordering::Relaxed);
            for part in fragments::split(pkt.to_vec(), mtu, id) {
                out.push(&part, addr, false);
            }
        } else {
            out.push(pkt, addr, recalc);
        }
    }

    /// Send an IP packet via `handle`, fragmenting to `addr.max_ip_mtu()` when
    /// needed (NDIS `IntermediateBuffer` is capped at 1514 Ethernet bytes).
    fn send_ip_packet_fragmented<H: PacketIo>(
        handle: &H,
        mut pkt: Vec<u8>,
        mut addr: H::Addr,
        recalc: bool,
        next_frag_id: &AtomicU32,
    ) -> bool {
        let mtu = addr.max_ip_mtu();
        if pkt.len() <= mtu {
            return handle.send(&mut pkt, &mut addr, recalc).is_ok();
        }
        let id = next_frag_id.fetch_add(1, Ordering::Relaxed);
        let parts = fragments::split(pkt, mtu, id);
        let mut ok = true;
        for mut part in parts {
            let mut part_addr = addr;
            if handle.send(&mut part, &mut part_addr, false).is_err() {
                ok = false;
            }
        }
        ok
    }

    /// Build, fragment (if larger than `addr.max_ip_mtu()`), and inject a UDP
    /// reply packet. Single-packet send failures log a throttled warning and
    /// drop only that datagram instead of tearing down the UDP session.
    pub(super) fn send_udp_reply_packet<H: PacketIo>(
        handle: &H,
        ctx: &EngineContext,
        src: SocketAddr,
        dst: SocketAddr,
        payload: &[u8],
        mut addr: H::Addr,
        next_frag_id: &AtomicU32,
    ) -> bool {
        let Some(packet) = build_udp_reply_packet(src, dst, payload) else {
            ctx.telemetry.mem_logs().push_sampled(
                MemLogLevel::Warn,
                MemLogCategory::Engine,
                H::NAME,
                format!(
                    "{} failed to build UDP reply {src} -> {dst} ({}B)",
                    H::MODE.short_name(),
                    payload.len()
                ),
            );
            return false;
        };
        addr.set_outbound(false);
        addr.set_impostor(true);
        addr.mark_checksums_valid();
        let mtu = addr.max_ip_mtu();
        if packet.len() <= mtu {
            let mut pkt = packet;
            if let Err(err) = handle.send(&mut pkt, &mut addr, false) {
                ctx.telemetry.mem_logs().push_sampled(
                    MemLogLevel::Warn,
                    MemLogCategory::Engine,
                    H::NAME,
                    format!(
                        "{} dropped UDP reply {src} -> {dst} ({}B): {err}",
                        H::MODE.short_name(),
                        payload.len()
                    ),
                );
                return false;
            }
            return true;
        }
        let id = next_frag_id.fetch_add(1, Ordering::Relaxed);
        let parts = fragments::split(packet, mtu, id);
        let count = parts.len();
        let mut all_ok = true;
        for (idx, mut part) in parts.into_iter().enumerate() {
            let mut part_addr = addr;
            if let Err(err) = handle.send(&mut part, &mut part_addr, false) {
                all_ok = false;
                ctx.telemetry.mem_logs().push_sampled(
                    MemLogLevel::Warn,
                    MemLogCategory::Engine,
                    H::NAME,
                    format!(
                        "{} dropped UDP reply fragment {}/{count} {src} -> {dst} (MTU {mtu}): {err}",
                        H::MODE.short_name(),
                        idx + 1
                    ),
                );
            }
        }
        all_ok
    }

    /// Inject ICMPv4 Fragmentation Needed (Type 3 Code 4) or ICMPv6 Packet Too
    /// Big (Type 2 Code 0) back to the local application.
    pub(super) fn send_frag_needed_reply<H: PacketIo>(
        handle: &H,
        app: SocketAddr,
        dst: SocketAddr,
        orig_pkt: &[u8],
        mut addr: H::Addr,
        effective_mtu: u16,
    ) {
        if let Some(mut icmp) = build_frag_needed(app, dst, orig_pkt, effective_mtu) {
            addr.set_outbound(false);
            addr.set_impostor(true);
            addr.mark_checksums_valid();
            let _ = handle.send(&mut icmp, &mut addr, false);
        }
    }

    /// Inject ICMPv4/ICMPv6 Port Unreachable back to the local application.
    pub(super) fn send_udp_unreachable_reply<H: PacketIo>(
        handle: &H,
        app: SocketAddr,
        dst: SocketAddr,
        payload: &[u8],
        mut addr: H::Addr,
    ) {
        if let Some(mut icmp) = build_port_unreachable(app, dst, payload) {
            addr.set_outbound(false);
            addr.set_impostor(true);
            addr.mark_checksums_valid();
            let _ = handle.send(&mut icmp, &mut addr, false);
        }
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

    fn bind_dual_stack_tcp_pair() -> Result<(TcpListener, TcpListener, u16)> {
        let mut last_err = None;
        for _ in 0..16 {
            let tcp4 = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0))
                .context("无法绑定 WinDivert IPv4 TCP 中继端口")?;
            let port = tcp4.local_addr()?.port();
            match TcpListener::bind((Ipv6Addr::UNSPECIFIED, port)) {
                Ok(tcp6) => return Ok((tcp4, tcp6, port)),
                Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => {
                    last_err = Some(err);
                    drop(tcp4);
                }
                Err(err) => {
                    return Err(err).context("无法绑定 WinDivert IPv6 TCP 中继端口");
                }
            }
        }
        Err(last_err
            .map(anyhow::Error::from)
            .unwrap_or_else(|| anyhow::anyhow!("端口冲突")))
        .context("无法绑定 WinDivert IPv6 TCP 中继端口")
    }

    fn bind_dual_stack_udp_pair() -> Result<(UdpSocket, UdpSocket, u16)> {
        let mut last_err = None;
        for _ in 0..16 {
            let udp4 = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
                .context("无法绑定 WinDivert IPv4 UDP 中继端口")?;
            let port = udp4.local_addr()?.port();
            match UdpSocket::bind((Ipv6Addr::UNSPECIFIED, port)) {
                Ok(udp6) => return Ok((udp4, udp6, port)),
                Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => {
                    last_err = Some(err);
                    drop(udp4);
                }
                Err(err) => {
                    return Err(err).context("无法绑定 WinDivert IPv6 UDP 中继端口");
                }
            }
        }
        Err(last_err
            .map(anyhow::Error::from)
            .unwrap_or_else(|| anyhow::anyhow!("端口冲突")))
        .context("无法绑定 WinDivert IPv6 UDP 中继端口")
    }

    impl RelaySockets {
        pub(crate) fn bind() -> Result<Self> {
            let (tcp4, tcp6, tcp_port) = bind_dual_stack_tcp_pair()?;
            let (udp4, udp6, udp_port) = bind_dual_stack_udp_pair()?;
            crate::widen_relay_window(&tcp4);
            crate::widen_relay_window(&tcp6);
            crate::udp_socket::configure_std_udp_socket(&udp4);
            crate::udp_socket::configure_std_udp_socket(&udp6);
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

    fn relay_workers() -> usize {
        std::thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 8))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn packet_loop<H: PacketIo>(
        handle: Arc<H>,
        ctx_swap: Arc<ArcSwap<EngineContext>>,
        policy_epoch: Arc<AtomicU64>,
        bitmap: Arc<PortDecisionBitmap>,
        fast_path: Arc<RwLock<UdpFastPath>>,
        udp_tx: mpsc::Sender<DivertedUdpDatagram<H::Addr>>,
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
        let mut reassembler = Reassembler::default();
        let next_frag_id = AtomicU32::new(1);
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
                    ctx_swap.load().telemetry.mem_logs().push(
                        MemLogLevel::Error,
                        MemLogCategory::Error,
                        H::NAME,
                        format!(
                            "{} recv failed {consecutive_errors} times in a row; packet loop stopped",
                            H::NAME
                        ),
                    );
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
                continue;
            };
            consecutive_errors = 0;
            // Capture the policy stamp once per batch while holding strong Arcs
            // so pointer comparisons cannot suffer allocator ABA during the batch.
            let batch_ctx = ctx_swap.load_full();
            let (_batch_tok, _batch_rules, _batch_prot, batch_dns) =
                PolicyToken::capture(&policy_epoch, &batch_ctx);
            let batch_stamp = _batch_tok.stamp;
            let bypass_lan = batch_dns.bypass_lan_multicast;

            let count = addrs.len();
            let mut at = 0usize;
            let mut all_inplace = true;
            // Packets whose bounds were read; only these go back to the driver.
            let mut parsed = count;
            for idx in 0..count {
                let len = if count == 1 {
                    total
                } else {
                    match ip_packet_len(&buf[at..total]) {
                        Some(len) => len,
                        None => {
                            parsed = idx;
                            break;
                        }
                    }
                };
                let (prev_buf, cur_buf) = buf.split_at_mut(at);
                let raw_pkt = &mut cur_buf[..len];
                at += len;
                let (prev_addrs, cur_addrs) = addrs.split_at_mut(idx);
                let addr = &mut cur_addrs[0];

                macro_rules! leave_inplace {
                    () => {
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
                    };
                }

                // Reassemble IPv4/IPv6 fragments before inspecting L4 headers so
                // fragmented datagrams never bypass policy rules.
                let mut reassembled: Option<Vec<u8>> = None;
                let mut is_reassembled = false;
                let pkt: &mut [u8] = if is_ip_fragment(raw_pkt) {
                    leave_inplace!();
                    let Some(whole) = reassembler.accept(raw_pkt.to_vec()) else {
                        continue;
                    };
                    is_reassembled = true;
                    reassembled = Some(whole);
                    reassembled.as_mut().unwrap().as_mut_slice()
                } else {
                    raw_pkt
                };

                let Some(meta) = inspect_packet(pkt) else {
                    if !all_inplace {
                        push_out_maybe_split(&mut out, pkt, *addr, false, &next_frag_id);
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
                        // The driver's checksum flags are no guarantee of
                        // what the field holds (a loopback reply flagged valid
                        // carried a partial sum), so sum the whole packet.
                        if restore_relay_reply(pkt, orig_dst, H::REFLECTS) {
                            addr.set_outbound(false);
                            addr.set_impostor(true);
                            addr.mark_checksums_valid();
                            if !all_inplace {
                                push_out_maybe_split(&mut out, pkt, *addr, false, &next_frag_id);
                            }
                            continue;
                        }
                    }
                    if !all_inplace {
                        push_out_maybe_split(&mut out, pkt, *addr, false, &next_frag_id);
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
                        push_out_maybe_split(&mut out, pkt, *addr, false, &next_frag_id);
                    }
                    continue;
                }

                // Fast-path: 1 atomic load for already-decided direct/intercepted TCP source ports.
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
                                    push_out_maybe_split(
                                        &mut out,
                                        pkt,
                                        *addr,
                                        false,
                                        &next_frag_id,
                                    );
                                }
                                continue;
                            }
                            // Established intercepted TCP flow -> redirect to local TCP relay.
                            flows.touch(&tcp_key::<H>(&meta));
                            if redirect_to_relay(pkt, tcp_relay_port, H::REFLECTS).is_some() {
                                if is_rst {
                                    bitmap.clear_port(meta.src.port(), meta.is_ipv6);
                                }
                                addr.set_outbound(false);
                                addr.set_impostor(true);
                                addr.mark_checksums_valid();
                                if !all_inplace {
                                    push_out_maybe_split(
                                        &mut out,
                                        pkt,
                                        *addr,
                                        false,
                                        &next_frag_id,
                                    );
                                }
                                continue;
                            }
                        }
                    }
                } else if meta.proto == 17 {
                    // UDP fast path: decided active flows stay off `decision_loop`
                    // and `GetExtendedUdpTable` until idle expiry or policy change.
                    let fv = fast_path
                        .read()
                        .lookup(&batch_stamp, &UdpFlowKey::new(meta.src, meta.dst));
                    if let Some(fv) = fv {
                        match fv {
                            UdpFastVerdict::Direct => {
                                if packet_df_set(pkt) && meta.total_len > addr.max_ip_mtu() {
                                    leave_inplace!();
                                    send_frag_needed_reply(
                                        &*handle,
                                        meta.src,
                                        meta.dst,
                                        pkt,
                                        *addr,
                                        addr.max_ip_mtu() as u16,
                                    );
                                    continue;
                                }
                                if !all_inplace || is_reassembled {
                                    push_out_maybe_split(
                                        &mut out,
                                        pkt,
                                        *addr,
                                        false,
                                        &next_frag_id,
                                    );
                                }
                                continue;
                            }
                            UdpFastVerdict::Intercept {
                                flow,
                                effective_mtu,
                            } => {
                                leave_inplace!();
                                if packet_df_set(pkt) && meta.total_len > usize::from(effective_mtu)
                                {
                                    send_frag_needed_reply(
                                        &*handle,
                                        meta.src,
                                        meta.dst,
                                        pkt,
                                        *addr,
                                        effective_mtu,
                                    );
                                    continue;
                                }
                                if let Some(payload) = pkt.get(meta.l4_offset + 8..meta.total_len) {
                                    let mut reply_addr = *addr;
                                    reply_addr.set_outbound(false);
                                    reply_addr.set_impostor(true);
                                    reply_addr.mark_checksums_valid();
                                    let _ = udp_tx.try_send(DivertedUdpDatagram {
                                        flow: *flow,
                                        payload: payload.to_vec(),
                                        reply_addr,
                                    });
                                }
                                continue;
                            }
                            UdpFastVerdict::Block { send_unreachable } => {
                                leave_inplace!();
                                if send_unreachable {
                                    if let Some(payload) =
                                        pkt.get(meta.l4_offset + 8..meta.total_len)
                                    {
                                        send_udp_unreachable_reply(
                                            &*handle, meta.src, meta.dst, payload, *addr,
                                        );
                                    }
                                }
                                continue;
                            }
                        }
                    }
                }

                // First packet diverted to the decision thread: switch from zero-copy
                // inplace send to `out` containing only packets still being reinjected.
                leave_inplace!();

                // Offload process-table lookup and rule evaluation off the packet hot path.
                if queued_pkts.load(Ordering::Acquire) >= MAX_QUEUED_DECISION_PKTS {
                    continue;
                }
                queued_pkts.fetch_add(1, Ordering::AcqRel);
                let bytes = if is_reassembled {
                    reassembled.take().unwrap()
                } else {
                    pkt.to_vec()
                };
                if decision_tx
                    .send(DecisionEvent::Packet(PendingPacket {
                        meta,
                        bytes,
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
        fast_path: Arc<RwLock<UdpFastPath>>,
        flows: Arc<DivertedFlowTable>,
        tcp_relay_port: u16,
        udp_tx: mpsc::Sender<DivertedUdpDatagram<H::Addr>>,
        owner_tx: std::sync::mpsc::Sender<DecisionEvent<H::Addr>>,
        rx: std::sync::mpsc::Receiver<DecisionEvent<H::Addr>>,
        queued_pkts: Arc<AtomicUsize>,
    ) {
        let self_pid = std::process::id();
        let next_frag_id = AtomicU32::new(1);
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
                    let (token, snapshot, protection, dns) =
                        PolicyToken::capture(&policy_epoch, &ctx);
                    let stamp = token.stamp;
                    let idle = Duration::from_secs(dns.udp_session_timeout_secs.clamp(1, 86_400));
                    if verdicts.revalidate(token, &ctx, &snapshot, &protection, &dns, idle) {
                        fast_path.write().reset_for_policy(stamp);
                    }
                    let pid = owner.as_ref().map_or(0, |p| p.pid);
                    if !last_chance
                        && key.0 == 17
                        && pending.waiting(&key).map(quic_hello) == Some(Found::More)
                        && !verdicts.knows_live(&(key.1, key.2), pid, idle)
                        && sniff::wants_host(
                            &ctx,
                            &snapshot,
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
                        stamp,
                        &bitmap,
                        &fast_path,
                        &flows,
                        &mut verdicts,
                        tcp_relay_port,
                        &udp_tx,
                        &next_frag_id,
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
        stamp: PolicyStamp,
        bitmap: &PortDecisionBitmap,
        fast_path: &RwLock<UdpFastPath>,
        flows: &DivertedFlowTable,
        verdicts: &mut UdpVerdicts,
        tcp_relay_port: u16,
        udp_tx: &mpsc::Sender<DivertedUdpDatagram<H::Addr>>,
        next_frag_id: &AtomicU32,
    ) {
        let Some(meta) = packets.front().map(|first| first.meta) else {
            return;
        };
        let (pid, proc_name, proc_path) =
            owner
                .map(|p| (p.pid, p.name, p.path))
                .unwrap_or((0, String::new(), String::new()));

        let dns = ctx.dns_cfg.load_full();
        let idle = Duration::from_secs(dns.udp_session_timeout_secs.clamp(1, 86_400));

        // Self-process exemption: never loop ProxyFilterGUI's own outbound sockets!
        if pid == self_pid {
            if meta.proto == 6 {
                bitmap.mark_direct(meta.src.port(), meta.is_ipv6);
            } else if meta.proto == 17 {
                fast_path.write().put(
                    stamp,
                    UdpFlowKey::new(meta.src, meta.dst),
                    UdpFastVerdict::Direct,
                    idle,
                );
            }
            for pkt in packets {
                let _ = send_ip_packet_fragmented(handle, pkt.bytes, pkt.addr, false, next_frag_id);
            }
            return;
        }

        let transport = if meta.proto == 6 {
            TransportProtocol::Tcp
        } else {
            TransportProtocol::Udp
        };
        let snapshot = ctx.rules.snapshot();
        let protection = ctx.protection.load_full();
        let app = (pid, proc_name.as_str(), proc_path.as_str());
        let is_syn = meta.proto == 6 && meta.tcp_flags & 0x12 == 0x02;
        // The relay reads the host name and decides such a connection. One that
        // was already open when capture started has sent its name long ago.
        let undecided =
            is_syn && sniff::wants_host(ctx, &snapshot, app, meta.dst, TransportProtocol::Tcp);
        let known = (meta.proto == 17)
            .then(|| verdicts.get(&(meta.src, meta.dst), pid, idle))
            .flatten();
        let repeated = known.is_some();
        let packet_is_quic = (meta.proto == 17)
            && packets
                .iter()
                .filter_map(udp_payload)
                .any(|p| looks_like_quic_packet(&p));
        let UdpDecision {
            mut outcome,
            host,
            named,
            mut is_quic,
        } = known.unwrap_or_else(|| {
            let host = (meta.proto == 17
                && sniff::wants_host(ctx, &snapshot, app, meta.dst, transport))
            .then(|| quic_hello(&packets).host())
            .flatten();
            let (outcome, by_name) =
                sniff::evaluate_named(ctx, &snapshot, app, host.as_deref(), meta.dst, transport);
            let named = by_name && matches!(outcome.action, RuleAction::Proxy(_));
            let decision = UdpDecision {
                named,
                outcome: outcome.clone(),
                host: host.clone(),
                is_quic: packet_is_quic,
            };
            if meta.proto == 17 {
                let fp = eim::fingerprint_from_outcome(
                    &snapshot,
                    &protection,
                    &dns,
                    &outcome,
                    by_name,
                    None,
                    host.as_deref(),
                    meta.dst,
                    false,
                    false,
                    Some(packet_is_quic),
                );
                verdicts.put(
                    (meta.src, meta.dst),
                    pid,
                    proc_name.clone(),
                    proc_path.clone(),
                    decision.clone(),
                    Some(fp),
                    idle,
                );
            }
            decision
        });
        if meta.proto == 17 && !is_quic && packet_is_quic {
            is_quic = true;
            let updated = UdpDecision {
                named,
                outcome: outcome.clone(),
                host: host.clone(),
                is_quic: true,
            };
            let by_name = named && matches!(outcome.action, RuleAction::Proxy(_));
            let fp = eim::fingerprint_from_outcome(
                &snapshot,
                &protection,
                &dns,
                &outcome,
                by_name,
                None,
                host.as_deref(),
                meta.dst,
                false,
                false,
                Some(true),
            );
            verdicts.put(
                (meta.src, meta.dst),
                pid,
                proc_name.clone(),
                proc_path.clone(),
                updated,
                Some(fp),
                idle,
            );
        }
        let decided = outcome.clone();
        // The same UDP and QUIC policy as TUN and the redirect relays.
        let policy_block_reason = if transport == TransportProtocol::Udp
            && !action_fails_closed(&outcome.action)
            && outcome.rule_source != RuleSource::LoopGuard
        {
            udp_policy_block_reason_for_payload(
                &protection,
                &dns,
                meta.dst.port(),
                matches!(outcome.action, RuleAction::Proxy(_)),
                Some(is_quic),
            )
        } else {
            None
        };
        let udp_blocked = policy_block_reason.is_some();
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
            .lookup_route_for(id, transport)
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
            let send_unreachable = meta.proto == 17 && outcome.rule_source != RuleSource::LoopGuard;
            if meta.proto == 17 {
                fast_path.write().put(
                    stamp,
                    UdpFlowKey::new(meta.src, meta.dst),
                    UdpFastVerdict::Block { send_unreachable },
                    idle,
                );
            }
            // Fail closed for Block and an unresolved AdaptiveGroup. The app gets
            // a reset / ICMP Port Unreachable instead of a long wait.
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
            } else if send_unreachable {
                for pkt in &packets {
                    if let Some(payload) = pkt.bytes.get(pkt.meta.l4_offset + 8..pkt.meta.total_len)
                    {
                        send_udp_unreachable_reply(handle, meta.src, meta.dst, payload, pkt.addr);
                    }
                }
            }
            let log_proc = if proc_name.is_empty() {
                H::NAME
            } else {
                proc_name.as_str()
            };
            if let Some(reason) = policy_block_reason {
                ctx.telemetry.mem_logs().push(
                    MemLogLevel::Warn,
                    MemLogCategory::Bypass,
                    log_proc,
                    format!(
                        "{} UDP blocked by policy ({reason}) -> {}",
                        H::MODE.short_name(),
                        meta.dst
                    ),
                );
            }
            let (rule_source, rule_name) = if let Some(reason) = policy_block_reason {
                (
                    RuleSource::UdpPolicy,
                    format!("{} ({reason})", outcome.rule_name),
                )
            } else {
                (outcome.rule_source, outcome.rule_name)
            };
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
                rule_name,
                rule_source,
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
                protection.handle_direct_connections,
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
                } else if meta.proto == 17 {
                    fast_path.write().put(
                        stamp,
                        UdpFlowKey::new(meta.src, meta.dst),
                        UdpFastVerdict::Direct,
                        idle,
                    );
                }
                for pkt in packets {
                    if meta.proto == 17
                        && packet_df_set(&pkt.bytes)
                        && pkt.meta.total_len > pkt.addr.max_ip_mtu()
                    {
                        send_frag_needed_reply(
                            handle,
                            meta.src,
                            meta.dst,
                            &pkt.bytes,
                            pkt.addr,
                            pkt.addr.max_ip_mtu() as u16,
                        );
                        continue;
                    }
                    let _ =
                        send_ip_packet_fragmented(handle, pkt.bytes, pkt.addr, false, next_frag_id);
                }
            }
            _ => {
                let node = match &outcome.action {
                    RuleAction::Proxy(id) => snapshot.lookup_route_for(id, transport),
                    _ => None,
                };
                let effective_mtu = effective_udp_mtu(&outcome.action, node.as_ref(), meta.is_ipv6);
                let flow = DivertedFlow {
                    orig_src: meta.src,
                    orig_dst: meta.dst,
                    host,
                    named,
                    is_quic,
                    pid,
                    process_name: proc_name,
                    process_path: proc_path,
                    rule_id: outcome.rule_id,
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
                    fast_path.write().put(
                        stamp,
                        UdpFlowKey::new(meta.src, meta.dst),
                        UdpFastVerdict::Intercept {
                            flow: Box::new(flow.clone()),
                            effective_mtu,
                        },
                        idle,
                    );
                    for pkt in packets {
                        if packet_df_set(&pkt.bytes)
                            && pkt.meta.total_len > usize::from(effective_mtu)
                        {
                            send_frag_needed_reply(
                                handle,
                                meta.src,
                                meta.dst,
                                &pkt.bytes,
                                pkt.addr,
                                effective_mtu,
                            );
                            continue;
                        }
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

    fn refresh_relay_udp_policy(
        policy_epoch: &AtomicU64,
        ctx: &EngineContext,
        policy_token: &mut Option<PolicyToken>,
        udp_sessions: &mut HashMap<UdpFlowKey, RelayUdpSession>,
        eim_transports: &mut HashMap<EimTransportKey, EimTransportHandle>,
    ) -> Arc<proxyfilter_core::DnsAndLeakConfig> {
        let (token, rules, protection, dns) = PolicyToken::capture(policy_epoch, ctx);
        if policy_token
            .as_ref()
            .is_some_and(|cur| cur.matches(&token.stamp))
        {
            return dns;
        }
        // When `EngineContext` itself is replaced, drop every session and EIM
        // transport so no running task retains the stale `cfg.ctx`.
        if policy_token
            .as_ref()
            .is_some_and(|cur| cur.stamp.ctx_ptr != token.stamp.ctx_ptr)
        {
            for (key, session) in udp_sessions.drain() {
                if let RelayUdpChannel::Eim { transport_key, .. } = session.channel {
                    if let Some(handle) = eim_transports.get(&transport_key) {
                        handle.drop_flow(key.dst);
                    }
                }
            }
            eim_transports.clear();
            *policy_token = Some(token);
            return dns;
        }
        let new_idle = Duration::from_secs(dns.udp_session_timeout_secs.clamp(1, 86_400));
        let mut evicted = Vec::new();
        for (&key, session) in udp_sessions.iter_mut() {
            let new_fp = eim::compute_udp_fingerprint(
                ctx,
                &rules,
                &protection,
                &dns,
                session.owner_tuple(),
                None,
                session.announced.as_deref(),
                key.dst,
                Some(session.is_quic),
            );
            if eim::fingerprint_still_valid(
                &session.fingerprint,
                &new_fp,
                &rules,
                TransportProtocol::Udp,
            ) {
                session.idle_timeout = new_idle;
            } else {
                evicted.push(key);
            }
        }
        for key in evicted {
            if let Some(session) = udp_sessions.remove(&key) {
                if let RelayUdpChannel::Eim { transport_key, .. } = session.channel {
                    if let Some(handle) = eim_transports.get(&transport_key) {
                        handle.drop_flow(key.dst);
                    }
                }
            }
        }
        eim_transports.retain(|_, h| !h.is_closed());
        *policy_token = Some(token);
        dns
    }

    fn reap_relay_udp_state<A>(
        udp_sessions: &mut HashMap<UdpFlowKey, RelayUdpSession>,
        eim_transports: &mut HashMap<EimTransportKey, EimTransportHandle>,
        reply_addrs: &RwLock<HashMap<SocketAddr, (A, Instant)>>,
    ) {
        let mut expired = Vec::new();
        for (&key, s) in udp_sessions.iter() {
            let timed_out = s.last_active.elapsed() >= s.idle_timeout;
            if s.is_closed() || timed_out {
                expired.push((key, timed_out));
            }
        }
        for (key, timed_out) in expired {
            if let Some(session) = udp_sessions.remove(&key) {
                if timed_out {
                    if let RelayUdpChannel::Eim { transport_key, .. } = session.channel {
                        if let Some(handle) = eim_transports.get(&transport_key) {
                            handle.drop_flow(key.dst);
                        }
                    }
                }
            }
        }
        eim_transports.retain(|_, h| !h.is_closed());
        let mut addrs = reply_addrs.write();
        addrs.retain(|_, (_, at)| at.elapsed() < Duration::from_secs(300));
        if addrs.len() > MAX_REPLY_ADDRS {
            let excess = addrs.len() - MAX_REPLY_ADDRS;
            let mut by_age: Vec<(SocketAddr, Instant)> =
                addrs.iter().map(|(&k, (_, at))| (k, *at)).collect();
            by_age.sort_by_key(|(_, at)| *at);
            for (k, _) in by_age.into_iter().take(excess) {
                addrs.remove(&k);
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
        let Ok(rt) = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(relay_workers())
            .thread_name("windivert-relay")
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
            // Keep the reserved UDP relay sockets alive while the capture is active.
            let _udp_keepalive = (relay.udp4, relay.udp6);
            let mut udp_sessions: HashMap<UdpFlowKey, RelayUdpSession> = HashMap::new();
            let mut eim_transports: HashMap<EimTransportKey, EimTransportHandle> = HashMap::new();
            let reply_addrs: ReplyAddrMap<H::Addr> = Arc::new(RwLock::new(HashMap::new()));
            let (eim_reply_tx, mut eim_reply_rx) =
                mpsc::channel::<EimDatagram>(EIM_REPLY_SINK_CAPACITY);
            let next_frag_id = Arc::new(AtomicU32::new(1));
            let active_tcp = Arc::new(AtomicUsize::new(0));
            let mut policy_token: Option<PolicyToken> = None;
            let mut prune_tick = tokio::time::interval(Duration::from_secs(30));
            let rt_handle = tokio::runtime::Handle::current();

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
                        let ctx = ctx_swap.load_full();
                        refresh_relay_udp_policy(
                            &policy_epoch,
                            &ctx,
                            &mut policy_token,
                            &mut udp_sessions,
                            &mut eim_transports,
                        );
                        reap_relay_udp_state(&mut udp_sessions, &mut eim_transports, &reply_addrs);
                    }
                    Some(reply) = eim_reply_rx.recv() => {
                        let app_src = canonical_addr(reply.dst);
                        let addr = reply_addrs.write().get_mut(&app_src).map(|(a, at)| {
                            *at = Instant::now();
                            *a
                        });
                        if let Some(session) = udp_sessions.get_mut(&UdpFlowKey::new(app_src, reply.src)) {
                            session.last_active = Instant::now();
                        }
                        let Some(addr) = addr else {
                            continue;
                        };
                        let ctx = ctx_swap.load_full();
                        let _ = send_udp_reply_packet(
                            &*handle,
                            &ctx,
                            reply.src,
                            app_src,
                            &reply.payload,
                            addr,
                            &next_frag_id,
                        );
                    }
                    accepted = tcp4.accept() => on_tcp!(accepted),
                    accepted = tcp6.accept() => on_tcp!(accepted),
                    maybe_dgram = udp_rx.recv() => {
                        let Some(dgram) = maybe_dgram else { break; };
                        let ctx = ctx_swap.load_full();
                        let dns = refresh_relay_udp_policy(
                            &policy_epoch,
                            &ctx,
                            &mut policy_token,
                            &mut udp_sessions,
                            &mut eim_transports,
                        );
                        let orig_src = canonical_addr(dgram.flow.orig_src);
                        let orig_dst = dgram.flow.orig_dst;
                        reply_addrs.write().insert(orig_src, (dgram.reply_addr, Instant::now()));
                        let session_key = UdpFlowKey::new(orig_src, orig_dst);
                        let payload = if let Some(existing) = udp_sessions.get_mut(&session_key) {
                            let same_owner_and_action = existing.owner.0 == dgram.flow.pid
                                && existing.fingerprint.action == dgram.flow.action;
                            if same_owner_and_action {
                                match existing.try_send(orig_dst, dgram.payload) {
                                    Ok(()) => continue,
                                    Err(returned) => {
                                        udp_sessions.remove(&session_key);
                                        returned
                                    }
                                }
                            } else {
                                if let Some(stale) = udp_sessions.remove(&session_key) {
                                    if let RelayUdpChannel::Eim { transport_key, .. } = stale.channel {
                                        if let Some(handle) = eim_transports.get(&transport_key) {
                                            handle.drop_flow(orig_dst);
                                        }
                                    }
                                }
                                dgram.payload
                            }
                        } else {
                            dgram.payload
                        };
                        let limit = crate::limits::flow_limit(&ctx);
                        if udp_sessions.len() >= limit {
                            reap_relay_udp_state(&mut udp_sessions, &mut eim_transports, &reply_addrs);
                        }
                        if udp_sessions.len() >= limit {
                            crate::limits::note_limit_reached(&ctx, H::MODE.short_name(), limit);
                            continue;
                        }
                        let rule_source = dgram.flow.rule_source;
                        let rule_id = dgram.flow.rule_id.clone();
                        let rule_name = dgram.flow.rule_name.clone();
                        let via_nic = dgram.flow.via_nic.clone();
                        let nic_missing_policy = dgram.flow.nic_missing_policy;
                        let host = dgram.flow.host.clone();
                        let named = dgram.flow.named;
                        let is_quic = dgram.flow.is_quic;
                        let pid = dgram.flow.pid;
                        let proc_name = dgram.flow.process_name.clone();
                        let proc_path = dgram.flow.process_path.clone();
                        let action = dgram.flow.action.clone();
                        let reply_addr = dgram.reply_addr;
                        let Some(target) = dgram.flow.udp_target(&ctx, relay_of::<H>()) else {
                            if rule_source != RuleSource::LoopGuard {
                                send_udp_unreachable_reply(
                                    &*handle, orig_src, orig_dst, &payload, reply_addr,
                                );
                            }
                            continue;
                        };
                        let rules = ctx.rules.snapshot();
                        let protection = ctx.protection.load_full();
                        let outcome = proxyfilter_core::MatchOutcome {
                            rule_id,
                            rule_name,
                            rule_source,
                            action,
                            via_nic,
                            nic_missing_policy,
                            eval_ns: 0,
                        };
                        let fingerprint = eim::fingerprint_from_outcome(
                            &rules,
                            &protection,
                            &dns,
                            &outcome,
                            named,
                            None,
                            host.as_deref(),
                            orig_dst,
                            false,
                            false,
                            Some(is_quic),
                        );
                        let effective_mtu = effective_udp_mtu(
                            &target.action,
                            target.node.as_ref(),
                            orig_dst.is_ipv6(),
                        );
                        let idle_timeout =
                            Duration::from_secs(dns.udp_session_timeout_secs.clamp(1, 86_400));
                        let announced = host.filter(|_| named);

                        if let Some(outbound_key) = fingerprint.outbound_key.clone() {
                            let transport_key = EimTransportKey {
                                app_src: orig_src,
                                outbound: outbound_key.clone(),
                            };
                            let make_cfg = || EimTransportConfig {
                                ctx: Arc::clone(&ctx),
                                app_src: orig_src,
                                outbound: outbound_key.clone(),
                                action: target.action.clone(),
                                node: target.node.clone(),
                                nic: target.nic.clone(),
                                nic_missing_policy: target.nic_missing_policy,
                                guard: OutboundGuard::None,
                                pid,
                                process_name: proc_name.clone(),
                                process_path: proc_path.clone(),
                                idle_timeout,
                                reply: EimReplySink::Datagram(eim_reply_tx.clone()),
                                initial_dst: orig_dst,
                            };
                            if eim_transports
                                .get(&transport_key)
                                .is_some_and(EimTransportHandle::is_closed)
                            {
                                eim_transports.remove(&transport_key);
                            }
                            if !eim_transports.contains_key(&transport_key) {
                                eim_transports.insert(
                                    transport_key.clone(),
                                    eim::spawn_eim_transport(&rt_handle, make_cfg()),
                                );
                            }
                            let (alive, alive_guard) = eim::SubflowAlive::new();
                            let first_pkt = EimOutboundPacket {
                                orig_dst,
                                target_domain: announced.clone(),
                                named,
                                is_fake_ip: false,
                                payload,
                                flow: Some(target.flow),
                                alive: Some(alive_guard),
                                effective_mtu,
                            };
                            let mut tx = eim_transports
                                .get(&transport_key)
                                .expect("transport inserted")
                                .tx
                                .clone();
                            let first_res = eim_transports
                                .get_mut(&transport_key)
                                .expect("transport inserted")
                                .try_send(first_pkt);
                            let queued = match first_res {
                                Ok(()) => true,
                                Err(mpsc::error::TrySendError::Closed(EimCommand::Send(pkt))) => {
                                    let mut fresh =
                                        eim::spawn_eim_transport(&rt_handle, make_cfg());
                                    tx = fresh.tx.clone();
                                    match fresh.try_send(pkt) {
                                        Ok(()) => {
                                            eim_transports.insert(transport_key.clone(), fresh);
                                            true
                                        }
                                        Err(mpsc::error::TrySendError::Closed(
                                            EimCommand::Send(pkt),
                                        ))
                                        | Err(mpsc::error::TrySendError::Full(
                                            EimCommand::Send(pkt),
                                        )) => {
                                            eim_transports.remove(&transport_key);
                                            if let Some(f) = pkt.flow {
                                                f.close();
                                            }
                                            false
                                        }
                                        Err(mpsc::error::TrySendError::Closed(
                                            EimCommand::DropFlow(_),
                                        ))
                                        | Err(mpsc::error::TrySendError::Full(
                                            EimCommand::DropFlow(_),
                                        )) => unreachable!(),
                                    }
                                }
                                Err(mpsc::error::TrySendError::Full(EimCommand::Send(pkt))) => {
                                    if let Some(f) = pkt.flow {
                                        f.close();
                                    }
                                    false
                                }
                                Err(mpsc::error::TrySendError::Closed(EimCommand::DropFlow(_)))
                                | Err(mpsc::error::TrySendError::Full(EimCommand::DropFlow(_))) => {
                                    unreachable!()
                                }
                            };
                            if !queued {
                                continue;
                            }
                            udp_sessions.insert(
                                session_key,
                                RelayUdpSession {
                                    channel: RelayUdpChannel::Eim {
                                        transport_key,
                                        tx,
                                        alive,
                                    },
                                    owner: (pid, proc_name, proc_path),
                                    announced,
                                    named,
                                    is_quic,
                                    fingerprint,
                                    effective_mtu,
                                    last_active: Instant::now(),
                                    idle_timeout,
                                },
                            );
                        } else {
                            // Dedicated fallback (e.g. DNS-over-TCP behind a non-UDP proxy).
                            let (tx, rx_pkt) = mpsc::channel::<Vec<u8>>(EIM_CHANNEL_CAPACITY);
                            let _ = tx.try_send(payload);
                            udp_sessions.insert(
                                session_key,
                                RelayUdpSession {
                                    channel: RelayUdpChannel::Dedicated(tx),
                                    owner: (pid, proc_name, proc_path),
                                    announced,
                                    named,
                                    is_quic,
                                    fingerprint,
                                    effective_mtu,
                                    last_active: Instant::now(),
                                    idle_timeout,
                                },
                            );
                            let handle_c = Arc::clone(&handle);
                            let ctx_c = Arc::clone(&ctx);
                            let reply_addrs_c = Arc::clone(&reply_addrs);
                            let frag_id_c = Arc::clone(&next_frag_id);
                            tokio::spawn(async move {
                                handle_diverted_udp(
                                    handle_c,
                                    ctx_c,
                                    target,
                                    orig_src,
                                    orig_dst,
                                    idle_timeout,
                                    rx_pkt,
                                    reply_addrs_c,
                                    frag_id_c,
                                )
                                .await;
                            });
                        }
                    }
                }
            }
        });
        rt.shutdown_timeout(Duration::from_secs(1));
    }

    /// Relay one dedicated UDP flow (DNS-over-TCP fallback) and fragment
    /// oversized replies without tearing down the session on transient send errors.
    #[allow(clippy::too_many_arguments)]
    async fn handle_diverted_udp<H: PacketIo>(
        handle: Arc<H>,
        ctx: Arc<EngineContext>,
        target: UpstreamTarget,
        src: SocketAddr,
        dst: SocketAddr,
        idle: Duration,
        mut rx_from_client: mpsc::Receiver<Vec<u8>>,
        reply_addrs: ReplyAddrMap<H::Addr>,
        next_frag_id: Arc<AtomicU32>,
    ) {
        let (to_upstream, from_client) = mpsc::channel::<Vec<u8>>(EIM_CHANNEL_CAPACITY);
        let (reply_tx, mut replies) = mpsc::channel::<Vec<u8>>(UDP_REPLY_CHANNEL_CAPACITY);
        let relay = upstream::run_udp(target, src, idle, from_client, UdpReply::Payload(reply_tx));
        tokio::pin!(relay);
        let mut to_upstream = Some(to_upstream);
        loop {
            tokio::select! {
                biased;
                Some(reply) = replies.recv() => {
                    let addr = reply_addrs.read().get(&src).map(|(a, _)| *a);
                    let Some(addr) = addr else { continue; };
                    // Transient or oversized reply errors drop only this datagram;
                    // the session stays alive.
                    let _ = send_udp_reply_packet(
                        &*handle,
                        &ctx,
                        dst,
                        src,
                        &reply,
                        addr,
                        &next_frag_id,
                    );
                }
                datagram = rx_from_client.recv(), if to_upstream.is_some() => match datagram {
                    Some(payload) => {
                        if let Some(tx) = &to_upstream {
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
        use crate::windivert_engine::io::PacketStop;
        use parking_lot::Mutex;
        use proxyfilter_core::{EngineMode, ProxyNode, ProxyProtocol, RoutingRule, UdpPolicy};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener as AsyncTcpListener;
        use tokio::net::UdpSocket as AsyncUdpSocket;

        #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
        struct TestAddr {
            outbound: bool,
            impostor: bool,
            valid: bool,
            mtu: usize,
        }

        impl TestAddr {
            fn with_mtu(mtu: usize) -> Self {
                Self {
                    outbound: true,
                    impostor: false,
                    valid: false,
                    mtu,
                }
            }
        }

        impl PacketAddr for TestAddr {
            fn set_outbound(&mut self, outbound: bool) {
                self.outbound = outbound;
            }
            fn set_impostor(&mut self, impostor: bool) {
                self.impostor = impostor;
            }
            fn mark_checksums_valid(&mut self) {
                self.valid = true;
            }
            fn max_ip_mtu(&self) -> usize {
                if self.mtu == 0 {
                    1500
                } else {
                    self.mtu
                }
            }
        }

        struct MockHandle {
            inbound: Mutex<VecDeque<(Vec<u8>, TestAddr)>>,
            sent: Mutex<Vec<(Vec<u8>, TestAddr, bool)>>,
            fail_send: AtomicBool,
            stopped: AtomicBool,
            notify: std::sync::Condvar,
            wait_mu: std::sync::Mutex<()>,
        }

        impl MockHandle {
            fn new() -> Self {
                Self {
                    inbound: Mutex::new(VecDeque::new()),
                    sent: Mutex::new(Vec::new()),
                    fail_send: AtomicBool::new(false),
                    stopped: AtomicBool::new(false),
                    notify: std::sync::Condvar::new(),
                    wait_mu: std::sync::Mutex::new(()),
                }
            }

            fn push_inbound(&self, pkt: Vec<u8>, addr: TestAddr) {
                self.inbound.lock().push_back((pkt, addr));
                self.notify.notify_all();
            }

            fn take_sent(&self) -> Vec<(Vec<u8>, TestAddr, bool)> {
                std::mem::take(&mut *self.sent.lock())
            }
        }

        impl PacketStop for MockHandle {
            fn shutdown(&self) {
                self.stopped.store(true, Ordering::Release);
                self.notify.notify_all();
            }
        }

        impl PacketIo for MockHandle {
            type Addr = TestAddr;
            const MODE: EngineMode = EngineMode::NdisFilter;
            const NAME: &'static str = "ndis-test";
            const REFLECTS: bool = true;

            fn recv(&self, buf: &mut [u8], addr: &mut Self::Addr) -> Result<usize> {
                loop {
                    if let Some((pkt, a)) = self.inbound.lock().pop_front() {
                        buf[..pkt.len()].copy_from_slice(&pkt);
                        *addr = a;
                        return Ok(pkt.len());
                    }
                    if self.stopped.load(Ordering::Acquire) {
                        anyhow::bail!("stopped");
                    }
                    let guard = self.wait_mu.lock().unwrap();
                    let _ = self.notify.wait_timeout(guard, Duration::from_millis(10));
                }
            }

            fn send(&self, packet: &mut [u8], addr: &mut Self::Addr, recalc: bool) -> Result<()> {
                if self.fail_send.load(Ordering::Acquire) {
                    anyhow::bail!("transient send failure");
                }
                self.sent.lock().push((packet.to_vec(), *addr, recalc));
                Ok(())
            }
        }

        fn make_udp_packet(src: SocketAddr, dst: SocketAddr, payload: &[u8], df: bool) -> Vec<u8> {
            let mut pkt = build_udp_reply_packet(src, dst, payload).unwrap();
            if df && pkt[0] >> 4 == 4 {
                pkt[6] |= 0x40;
                assert!(super::super::nat::recalc_checksums(&mut pkt));
            }
            pkt
        }

        fn make_socks_node(id: &str, port: u16) -> ProxyNode {
            ProxyNode {
                ipsec_psk: None,
                id: id.into(),
                name: id.into(),
                protocol: ProxyProtocol::Socks5,
                host: "127.0.0.1".into(),
                port,
                username: None,
                password: None,
                cipher: None,
                tls_skip_verify: false,
                supports_udp: true,
                bind_nic_id: None,
                dns: Vec::new(),
                tags: Vec::new(),
                latency_ms: Some(15),
                healthy: true,
            }
        }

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
        fn oversized_ndis_udp_replies_are_fragmented_and_errors_never_kill_session() {
            let ctx = crate::transparent::tests::ctx(RuleAction::Direct);
            let handle = MockHandle::new();
            let src: SocketAddr = "203.0.113.10:19132".parse().unwrap();
            let dst: SocketAddr = "192.168.1.50:55000".parse().unwrap();
            let next_id = AtomicU32::new(10);
            let payload = vec![0x5a; 3200];

            // NDIS 1500B IP MTU must split a 3228B IPv4 UDP reply cleanly.
            assert!(send_udp_reply_packet(
                &handle,
                &ctx,
                src,
                dst,
                &payload,
                TestAddr::with_mtu(1500),
                &next_id,
            ));
            let parts = handle.take_sent();
            assert!(parts.len() >= 3);
            assert!(parts
                .iter()
                .all(|(p, a, recalc)| p.len() <= 1500 && !a.outbound && a.impostor && !recalc));

            let mut r = Reassembler::default();
            let mut whole = None;
            for (part, _, _) in parts {
                whole = r.accept(part);
            }
            let whole = whole.expect("NDIS fragments must reassemble cleanly");
            let meta = inspect_packet(&whole).unwrap();
            assert_eq!(meta.src, src);
            assert_eq!(meta.dst, dst);
            assert_eq!(
                &whole[meta.l4_offset + 8..meta.total_len],
                payload.as_slice()
            );

            // Transient send error drops only the single datagram and logs a warning.
            handle.fail_send.store(true, Ordering::Release);
            assert!(!send_udp_reply_packet(
                &handle,
                &ctx,
                src,
                dst,
                b"tiny",
                TestAddr::with_mtu(1500),
                &next_id,
            ));
            assert!(!ctx
                .telemetry
                .mem_logs()
                .snapshot("", None, 64)
                .entries
                .is_empty());

            // IPv6 oversized reply splits cleanly while respecting 1280B floor.
            handle.fail_send.store(false, Ordering::Release);
            let src6: SocketAddr = "[2001:db8::10]:443".parse().unwrap();
            let dst6: SocketAddr = "[2001:db8::50]:55000".parse().unwrap();
            assert!(send_udp_reply_packet(
                &handle,
                &ctx,
                src6,
                dst6,
                &payload,
                TestAddr::with_mtu(1496),
                &next_id,
            ));
            let parts6 = handle.take_sent();
            assert!(parts6.len() >= 3);
            assert!(parts6.iter().all(|(p, _, _)| p.len() <= 1496));
            let mut r6 = Reassembler::default();
            let mut whole6 = None;
            for (part, _, _) in parts6 {
                whole6 = r6.accept(part);
            }
            let meta6 = inspect_packet(&whole6.unwrap()).unwrap();
            assert!(meta6.is_ipv6);
            assert_eq!(meta6.src, src6);
            assert_eq!(meta6.dst, dst6);
        }

        #[test]
        fn udp_fast_path_hits_until_policy_stamp_changes() {
            let ctx = crate::transparent::tests::ctx(RuleAction::Direct);
            let epoch = AtomicU64::new(1);
            let (tok1, _, _, _) = PolicyToken::capture(&epoch, &ctx);
            let mut fp = UdpFastPath::new();
            let key = UdpFlowKey::new(
                "192.168.1.50:55000".parse().unwrap(),
                "1.1.1.1:19132".parse().unwrap(),
            );
            fp.put(
                tok1.stamp,
                key,
                UdpFastVerdict::Direct,
                Duration::from_secs(60),
            );
            assert!(matches!(
                fp.lookup(&tok1.stamp, &key),
                Some(UdpFastVerdict::Direct)
            ));

            // In-place protection store changes the stamp and invalidates lookup immediately.
            let mut prot = (*ctx.protection.load_full()).clone();
            prot.udp_policy = UdpPolicy::BlockAllUdpOnRuleMatch;
            ctx.protection.store(Arc::new(prot));
            let (tok2, _, _, _) = PolicyToken::capture(&epoch, &ctx);
            assert_ne!(tok1.stamp, tok2.stamp);
            assert!(fp.lookup(&tok2.stamp, &key).is_none());

            // Clearing for the new stamp drops old entries cleanly.
            fp.reset_for_policy(tok2.stamp);
            assert_eq!(fp.len(), 0);
        }

        #[test]
        fn packet_loop_reassembles_fragments_and_uses_udp_fast_path_with_pmtud() {
            let ctx = crate::transparent::tests::ctx(RuleAction::Direct);
            let ctx_swap = Arc::new(ArcSwap::from(Arc::clone(&ctx)));
            let policy_epoch = Arc::new(AtomicU64::new(1));
            let bitmap = Arc::new(PortDecisionBitmap::new());
            let fast_path = Arc::new(RwLock::new(UdpFastPath::new()));
            let flows = Arc::new(DivertedFlowTable::new());
            let running = Arc::new(AtomicBool::new(true));
            let handle = Arc::new(MockHandle::new());
            let (udp_tx, mut udp_rx) = mpsc::channel(16);
            let (decision_tx, decision_rx) = std::sync::mpsc::channel();
            let queued_pkts = Arc::new(AtomicUsize::new(0));

            let app: SocketAddr = "192.168.1.50:55000".parse().unwrap();
            let dst: SocketAddr = "203.0.113.7:19132".parse().unwrap();
            let (tok, _, _, _) = PolicyToken::capture(&policy_epoch, &ctx);
            let flow = DivertedFlow {
                orig_src: app,
                orig_dst: dst,
                host: None,
                named: false,
                is_quic: false,
                pid: 42,
                process_name: "mc.exe".into(),
                process_path: String::new(),
                rule_id: "r1".into(),
                rule_name: "r1".into(),
                rule_source: RuleSource::User,
                action: RuleAction::Proxy("n1".into()),
                via_nic: None,
                nic_missing_policy: Default::default(),
                created_at: Instant::now(),
            };
            fast_path.write().put(
                tok.stamp,
                UdpFlowKey::new(app, dst),
                UdpFastVerdict::Intercept {
                    flow: Box::new(flow),
                    effective_mtu: 1452,
                },
                Duration::from_secs(60),
            );

            // Feed a fragmented 2200B IPv4 UDP datagram: must be reassembled and
            // sent straight to `udp_tx` without hitting `decision_tx` or leaking raw fragments.
            let payload = vec![0x7c; 2200];
            let whole = make_udp_packet(app, dst, &payload, false);
            let frags = fragments::split(whole, 1500, 0x1234);
            assert!(frags.len() >= 2);
            for frag in frags {
                handle.push_inbound(frag, TestAddr::with_mtu(1500));
            }
            // Also feed an oversized DF=1 probe (1492B > 1452B): must trigger ICMP Type 3 Code 4.
            let probe = make_udp_packet(app, dst, &vec![0x11; 1464], true);
            assert_eq!(probe.len(), 1492);
            handle.push_inbound(probe, TestAddr::with_mtu(1500));

            let h_c = Arc::clone(&handle);
            let r_c = Arc::clone(&running);
            let thread = std::thread::spawn(move || {
                packet_loop(
                    h_c,
                    ctx_swap,
                    policy_epoch,
                    bitmap,
                    fast_path,
                    udp_tx,
                    flows,
                    r_c,
                    41001,
                    41002,
                    decision_tx,
                    queued_pkts,
                );
            });

            let dgram = udp_rx
                .blocking_recv()
                .expect("reassembled UDP must reach udp_tx");
            assert_eq!(dgram.payload, payload);
            assert!(
                decision_rx.try_recv().is_err(),
                "fast-path Intercept must bypass decision_loop"
            );

            // Wait briefly for the DF=1 probe ICMP Frag Needed reply.
            let mut icmp_seen = None;
            for _ in 0..50 {
                let sent = handle.take_sent();
                if let Some((pkt, addr, _)) = sent
                    .into_iter()
                    .find(|(p, _, _)| p.len() >= 28 && p[9] == 1)
                {
                    icmp_seen = Some((pkt, addr));
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            running.store(false, Ordering::Release);
            handle.shutdown();
            thread.join().unwrap();

            let (icmp, addr) =
                icmp_seen.expect("DF=1 oversized UDP probe must receive ICMP Frag Needed");
            assert!(!addr.outbound && addr.impostor);
            assert_eq!(icmp[20], 3, "ICMP Type 3");
            assert_eq!(icmp[21], 4, "ICMP Code 4 (Fragmentation Needed)");
            assert_eq!(u16::from_be_bytes([icmp[26], icmp[27]]), 1452);
        }

        #[test]
        fn udp_443_quic_policy_blocks_quic_and_allows_non_quic_payloads() {
            let ctx = crate::transparent::tests::ctx(RuleAction::Direct);
            let mut prot = (*ctx.protection.load_full()).clone();
            prot.udp_policy = UdpPolicy::BlockQuic443OnRuleMatch;
            ctx.protection.store(Arc::new(prot));

            let epoch = AtomicU64::new(1);
            let (tok, snap, p, d) = PolicyToken::capture(&epoch, &ctx);
            let bitmap = PortDecisionBitmap::new();
            let fast_path = RwLock::new(UdpFastPath::new());
            let flows = DivertedFlowTable::new();
            let mut verdicts = UdpVerdicts::default();
            verdicts.revalidate(tok, &ctx, &snap, &p, &d, Duration::from_secs(60));
            let handle = MockHandle::new();
            let (udp_tx, _udp_rx) = mpsc::channel(8);
            let next_id = AtomicU32::new(1);

            let app: SocketAddr = "192.168.1.50:55000".parse().unwrap();
            let dst: SocketAddr = "198.51.100.7:443".parse().unwrap();
            let stamp = tok_stamp(&epoch, &ctx);

            // STUN Binding Request on UDP:443 must pass through directly (no ICMP block).
            let stun_raw = make_udp_packet(
                app,
                dst,
                &[0x00, 0x01, 0x00, 0x00, 0x21, 0x12, 0xa4, 0x42],
                false,
            );
            let stun_meta = inspect_packet(&stun_raw).unwrap();
            let mut stun_pkts = VecDeque::new();
            stun_pkts.push_back(PendingPacket {
                meta: stun_meta,
                bytes: stun_raw,
                addr: TestAddr::with_mtu(1500),
            });
            dispatch_resolved_flow(
                stun_pkts,
                None,
                u32::MAX,
                &handle,
                &ctx,
                stamp,
                &bitmap,
                &fast_path,
                &flows,
                &mut verdicts,
                41001,
                &udp_tx,
                &next_id,
            );
            let stun_sent = handle.take_sent();
            assert_eq!(stun_sent.len(), 1);
            assert_eq!(stun_sent[0].0[9], 17, "STUN UDP:443 must be passed through");
            assert_eq!(ctx.telemetry.snapshot(10).blocked_connections, 0);

            // QUIC Long Header on UDP:443 must be blocked with ICMP Port Unreachable.
            let app_quic: SocketAddr = "192.168.1.50:55001".parse().unwrap();
            let quic_raw =
                make_udp_packet(app_quic, dst, &[0xc0, 0x00, 0x00, 0x00, 0x01, 0x08], false);
            let quic_meta = inspect_packet(&quic_raw).unwrap();
            let mut quic_pkts = VecDeque::new();
            quic_pkts.push_back(PendingPacket {
                meta: quic_meta,
                bytes: quic_raw,
                addr: TestAddr::with_mtu(1500),
            });
            dispatch_resolved_flow(
                quic_pkts,
                None,
                u32::MAX,
                &handle,
                &ctx,
                stamp,
                &bitmap,
                &fast_path,
                &flows,
                &mut verdicts,
                41001,
                &udp_tx,
                &next_id,
            );

            let sent = handle.take_sent();
            assert_eq!(sent.len(), 1);
            let (icmp, addr, _) = &sent[0];
            assert!(!addr.outbound && addr.impostor);
            assert_eq!(icmp[9], 1);
            assert_eq!(icmp[20], 3);
            assert_eq!(icmp[21], 3);

            let conns = ctx.telemetry.snapshot(10).recent_connections;
            assert!(conns.iter().any(|c| c.rule_source == RuleSource::UdpPolicy));
        }

        fn tok_stamp(epoch: &AtomicU64, ctx: &EngineContext) -> PolicyStamp {
            PolicyToken::capture(epoch, ctx).0.stamp
        }

        #[test]
        fn full_cone_eim_reuses_one_socks5_associate_and_delivers_third_party_eif_reply() {
            let rt = tokio::runtime::Runtime::new().unwrap();
            let assoc_count = Arc::new(AtomicUsize::new(0));
            let third_party: SocketAddr = "203.0.113.99:40000".parse().unwrap();

            let (proxy_port, proxy_task) = rt.block_on(async {
                let listener = AsyncTcpListener::bind("127.0.0.1:0").await.unwrap();
                let port = listener.local_addr().unwrap().port();
                let count_c = Arc::clone(&assoc_count);
                let task = tokio::spawn(async move {
                    let (mut ctl, _) = listener.accept().await.unwrap();
                    count_c.fetch_add(1, Ordering::AcqRel);
                    let mut greeting = [0u8; 3];
                    ctl.read_exact(&mut greeting).await.unwrap();
                    ctl.write_all(&[5, 0]).await.unwrap();
                    let mut req = [0u8; 10];
                    ctl.read_exact(&mut req).await.unwrap();
                    assert_eq!(req[1], 3, "UDP ASSOCIATE");
                    assert_eq!(&req[4..10], &[0, 0, 0, 0, 0, 0], "must send 0.0.0.0:0");

                    let udp = AsyncUdpSocket::bind("127.0.0.1:0").await.unwrap();
                    let [hi, lo] = udp.local_addr().unwrap().port().to_be_bytes();
                    ctl.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, hi, lo])
                        .await
                        .unwrap();

                    let mut buf = [0u8; 2048];
                    // First datagram from client -> echo back from target 1.
                    let (n1, from1) = udp.recv_from(&mut buf).await.unwrap();
                    udp.send_to(&buf[..n1], from1).await.unwrap();
                    // Second datagram to a different destination -> same client UDP port!
                    let (n2, from2) = udp.recv_from(&mut buf).await.unwrap();
                    assert_eq!(from1, from2, "Full-Cone EIM must reuse one client UDP port");
                    udp.send_to(&buf[..n2], from2).await.unwrap();

                    // Unsolicited EIF reply from a third-party external endpoint.
                    let mut eif = vec![0, 0, 0, 1, 203, 0, 113, 99];
                    eif.extend_from_slice(&40000u16.to_be_bytes());
                    eif.extend_from_slice(b"eif-pong");
                    udp.send_to(&eif, from1).await.unwrap();

                    tokio::time::sleep(Duration::from_millis(250)).await;
                });
                (port, task)
            });

            let ctx = crate::transparent::tests::ctx(RuleAction::Direct);
            let node = make_socks_node("n1", proxy_port);
            let rule = RoutingRule {
                id: "r-proxy".into(),
                name: "proxy".into(),
                enabled: true,
                cidrs: vec!["203.0.113.0/24".into()],
                action: RuleAction::Proxy("n1".into()),
                ..Default::default()
            };
            ctx.rules.hot_reload_with_policy(
                vec![rule],
                vec![node],
                Vec::new(),
                RuleAction::Direct,
                Default::default(),
            );

            let relay = RelaySockets::bind().unwrap();
            let handle = Arc::new(MockHandle::new());
            let ctx_swap = Arc::new(ArcSwap::from(Arc::clone(&ctx)));
            let policy_epoch = Arc::new(AtomicU64::new(1));
            let flows = Arc::new(DivertedFlowTable::new());
            let (udp_tx, udp_rx) = mpsc::channel(32);
            let (shutdown_tx, shutdown_rx) = watch::channel(false);

            let h_c = Arc::clone(&handle);
            let relay_thread = std::thread::spawn(move || {
                relay_loop(
                    relay,
                    h_c,
                    ctx_swap,
                    policy_epoch,
                    flows,
                    udp_rx,
                    shutdown_rx,
                );
            });

            let app: SocketAddr = "192.168.1.50:55555".parse().unwrap();
            let dst1: SocketAddr = "203.0.113.10:19132".parse().unwrap();
            let dst2: SocketAddr = "203.0.113.20:3478".parse().unwrap();
            let mk = |dst: SocketAddr, body: &[u8]| DivertedUdpDatagram {
                flow: DivertedFlow {
                    orig_src: app,
                    orig_dst: dst,
                    host: None,
                    named: false,
                    is_quic: false,
                    pid: 99,
                    process_name: "game.exe".into(),
                    process_path: String::new(),
                    rule_id: "r-proxy".into(),
                    rule_name: "proxy".into(),
                    rule_source: RuleSource::User,
                    action: RuleAction::Proxy("n1".into()),
                    via_nic: None,
                    nic_missing_policy: Default::default(),
                    created_at: Instant::now(),
                },
                payload: body.to_vec(),
                reply_addr: TestAddr::with_mtu(1500),
            };
            udp_tx.blocking_send(mk(dst1, b"p1")).unwrap();
            udp_tx.blocking_send(mk(dst2, b"p2")).unwrap();

            let mut seen_srcs = Vec::new();
            for _ in 0..100 {
                for (pkt, _, _) in handle.take_sent() {
                    if let Some(meta) = inspect_packet(&pkt) {
                        if meta.proto == 17 && meta.dst == app {
                            seen_srcs
                                .push((meta.src, pkt[meta.l4_offset + 8..meta.total_len].to_vec()));
                        }
                    }
                }
                if seen_srcs.len() >= 3 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let _ = shutdown_tx.send(true);
            relay_thread.join().unwrap();
            rt.block_on(proxy_task).unwrap();

            assert_eq!(
                assoc_count.load(Ordering::Acquire),
                1,
                "must reuse 1 UDP ASSOCIATE"
            );
            assert!(seen_srcs.iter().any(|(s, p)| *s == dst1 && p == b"p1"));
            assert!(seen_srcs.iter().any(|(s, p)| *s == dst2 && p == b"p2"));
            assert!(
                seen_srcs
                    .iter()
                    .any(|(s, p)| *s == third_party && p == b"eif-pong"),
                "EIF third-party reply must reach app; got {seen_srcs:?}"
            );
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

#[cfg(all(test, windows))]
mod relay_bind_tests {
    #[test]
    fn relay_sockets_bind_dual_stack_tcp_and_udp_pairs() {
        let relays = super::win_worker::RelaySockets::bind().expect("dual-stack relay bind");
        assert_eq!(relays.tcp4.local_addr().unwrap().port(), relays.tcp_port);
        assert_eq!(relays.tcp6.local_addr().unwrap().port(), relays.tcp_port);
        assert_eq!(relays.udp4.local_addr().unwrap().port(), relays.udp_port);
        assert_eq!(relays.udp6.local_addr().unwrap().port(), relays.udp_port);
    }

    #[test]
    fn windivert_open_error_describes_transient_retry_codes() {
        assert!(
            super::ffi::describe_open_error(1072).contains("1072")
                || super::ffi::describe_open_error(1072)
                    .contains("ERROR_SERVICE_MARKED_FOR_DELETE")
        );
        assert!(super::ffi::describe_open_error(170).contains("ERROR_BUSY"));
    }
}
