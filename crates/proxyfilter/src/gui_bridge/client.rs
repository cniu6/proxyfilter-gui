//! Native remote client implementation of [`UiCore`].
//!
//! Used by `--ui-client` on Windows, Linux, and macOS to talk to the long-lived
//! Core + Tray host over the private owner-only bridge; `UiCore::Local` stays
//! available for single-process fallback targets and tests.
use super::client_rules::UiRules;
use super::client_telemetry::{UiJournal, UiTelemetry};
use super::client_wifi::{RemoteWifiController, UiWifiController};
use super::protocol::{
    BridgeRequest, ControlWaitReply, GuiExitIntent, GuiFault, GuiHeartbeat, HostToGuiCmd,
    UnlockBootstrap, UnlockReply, UnlockRequest,
};
use super::transport::{bridge_call, spawn_parent_exit_watcher, spawn_stdin_eof_watcher};
use crate::core::rule_data::{RuleDataFault, RuleDataStatus};
use crate::core::shared::{
    AppCommand, CommandState, DraftView, ExitCheck, HostFacts, Layer, LookupState, Mirror,
    MirrorOptions, NodeIps, OwnIps, Place, PortStats, Reached, Resolved, RuleDataStatusWire,
    StrictStatus, UdpProbeState, CONNECTIONS_SENT,
};
use crate::core::update::{Asset, Check, Download as LocalDownload, Fault, Transfer, UpdateRoute};
use crate::core::{SwitchReport, UnifiedCore};
use crate::problem::Problem;
use crate::web::{settings::WebSettings, WebError, WebStatus};
use anyhow::{anyhow, Context, Result};
use parking_lot::{Mutex, RwLock, RwLockReadGuard};
use proxyfilter_core::{
    AppConfig, ConfigBundle, EngineMode, MemoryLogRing, Preferences, ProfileInfo, RoutingProfile,
    TelemetrySnapshot,
};
use proxyfilter_engine::dns::{DnsStats, PoolStats};
use proxyfilter_engine::{EngineDescriptor, EngineStatus, LoopGuard};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::future::Future;
use std::io::{BufRead, BufReader};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::runtime::Runtime;
use tokio::task::{AbortHandle, JoinHandle};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(15);
const LONG_TIMEOUT: Duration = Duration::from_secs(65);
const MAX_BOOTSTRAP_BYTES: usize = 64 * 1024;
const MAX_MIRROR_LOGS: usize = 2000;

/// Read-only committed profile shared across local and remote UI modes.
#[derive(Clone)]
#[cfg_attr(
    any(windows, target_os = "linux", target_os = "macos"),
    allow(dead_code)
)]
pub(crate) enum UiConfigView {
    Local(crate::core::ConfigView),
    Remote(Arc<RwLock<AppConfig>>),
}

impl UiConfigView {
    pub(crate) fn read(&self) -> RwLockReadGuard<'_, AppConfig> {
        match self {
            Self::Local(view) => view.read(),
            Self::Remote(cfg) => cfg.read(),
        }
    }
}

/// Update package handle owned either in-process (local) or by the Host (remote).
pub(crate) enum UiDownload {
    Local(LocalDownload),
    Remote,
}

struct AbortOnDrop(Option<AbortHandle>);

impl AbortOnDrop {
    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            handle.abort();
        }
    }
}

struct CancelRemoteDownload {
    rpc: Arc<RemoteRpc>,
    armed: bool,
}

impl Drop for CancelRemoteDownload {
    fn drop(&mut self) {
        if self.armed {
            let rpc = Arc::clone(&self.rpc);
            std::thread::spawn(move || {
                let _ = rpc.call::<()>("cancel_download", Value::Null);
            });
        }
    }
}

#[derive(serde::Deserialize)]
struct DownloadStatusReply {
    done: u64,
    speed: u64,
    left: u32,
    route: Option<UpdateRoute>,
    result: Option<std::result::Result<UpdateRoute, String>>,
}

/// Authenticated synchronous client for the Host's private local UI bridge.
pub(crate) struct RemoteRpc {
    endpoint: String,
    token: String,
    disconnected: AtomicBool,
}

impl RemoteRpc {
    fn new(endpoint: String, token: String) -> Self {
        Self {
            endpoint,
            token,
            disconnected: AtomicBool::new(false),
        }
    }

    fn timeout_for(method: &str) -> Duration {
        if matches!(
            method,
            "submit"
                | "download_geo_data"
                | "download_rule_list"
                | "install_release"
                | "set_boot_start"
                | "start_elevation"
                | "scripts_run"
                | "check_release"
                | "resolve_host"
                | "check_port"
        ) {
            LONG_TIMEOUT
        } else {
            DEFAULT_TIMEOUT
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn is_disconnected(&self) -> bool {
        self.disconnected.load(Ordering::Acquire)
    }

    pub(crate) fn call_raw(&self, method: &str, params: Value) -> Result<Value> {
        let req = BridgeRequest {
            token: self.token.clone(),
            method: method.to_owned(),
            params,
        };
        let encoded = serde_json::to_vec(&req)?;
        let timeout = Self::timeout_for(method);
        let reply_bytes = match bridge_call(&self.endpoint, &encoded, timeout) {
            Ok(bytes) => {
                self.disconnected.store(false, Ordering::Release);
                bytes
            }
            Err(err) => {
                if matches!(
                    err,
                    proxyfilter_engine::ipc::ClientError::Unreachable
                        | proxyfilter_engine::ipc::ClientError::Protocol(
                            proxyfilter_core::ipc::ProtocolError::Closed
                        )
                ) {
                    self.disconnected.store(true, Ordering::Release);
                }
                return Err(anyhow!(Problem::new(
                    crate::i18n::problem::unclassified,
                    "PF5201"
                )));
            }
        };
        let envelope: Value = serde_json::from_slice(&reply_bytes).context("bridge reply")?;
        if let Some(ok) = envelope.get("ok") {
            return Ok(ok.clone());
        }
        if let Some(err) = envelope.get("error") {
            let code = err.get("code").and_then(Value::as_str).unwrap_or("PF0000");
            let text = err.get("text").and_then(Value::as_str).unwrap_or("");
            return Err(Problem::from_wire(code, text).into());
        }
        Err(anyhow!(Problem::new(
            crate::i18n::problem::unclassified,
            "PF5203"
        )))
    }

    pub(crate) fn call<T: DeserializeOwned>(&self, method: &str, params: Value) -> Result<T> {
        let value = self.call_raw(method, params)?;
        serde_json::from_value(value).context("bridge payload")
    }
}

#[derive(Default)]
struct Drafts {
    hops: Vec<String>,
    view: DraftView,
    asked: Option<Instant>,
    waiting: bool,
}

#[derive(Default)]
struct HeartbeatState {
    ui_tick_seq: AtomicU64,
    hwnd: AtomicIsize,
    hidden_in_tray: AtomicBool,
    has_dirty_drafts: AtomicBool,
}

#[derive(Default)]
struct RuleDataCache {
    wire: RuleDataStatusWire,
    asked: Option<Instant>,
    fetching: bool,
}

pub(crate) struct RemoteCore {
    rpc: Arc<RemoteRpc>,
    runtime: Runtime,
    config: Arc<RwLock<AppConfig>>,
    rule_engine: UiRules,
    telemetry_seen: Arc<RwLock<TelemetrySnapshot>>,
    logs: Arc<MemoryLogRing>,
    journal_available: Arc<AtomicBool>,
    loop_guard: Arc<LoopGuard>,
    seen: Arc<RwLock<Mirror>>,
    host: RwLock<HostFacts>,
    drafts: Arc<Mutex<Drafts>>,
    rule_data: Arc<Mutex<RuleDataCache>>,
    held: AtomicU64,
    held_logs: Mutex<Option<(u64, u64, usize)>>,
    held_log_seq: AtomicU64,
    looks: AtomicU64,
    poll_want_conns: AtomicBool,
    poll_signal: Arc<tokio::sync::Notify>,
    engines: Vec<EngineDescriptor>,
    heartbeat: Arc<HeartbeatState>,
    visual_tray: Arc<AtomicBool>,
    recovered_fault: Mutex<Option<GuiFault>>,
    control_rx: Mutex<Option<mpsc::Receiver<HostToGuiCmd>>>,
    stop: Arc<AtomicBool>,
    exit_on_disconnect: bool,
    me: Weak<RemoteCore>,
}

impl Drop for RemoteCore {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.poll_signal.notify_waiters();
    }
}

impl RemoteCore {
    pub(crate) fn connect(
        endpoint: String,
        token: String,
        visual_tray: bool,
        recovered_fault: Option<GuiFault>,
        exit_on_disconnect: bool,
    ) -> Result<Arc<Self>> {
        let rpc = Arc::new(RemoteRpc::new(endpoint, token));
        let opts = MirrorOptions {
            connections: Some(0),
            logs_since: None,
            want_host: Some(true),
            want_startup: Some(true),
        };
        let mut first: Mirror = rpc.call("mirror", json!([u64::MAX, Value::Null, opts]))?;
        let text = first.config.take().ok_or_else(|| anyhow!("profile"))?;
        let config: AppConfig = serde_json::from_str(&text)?;
        let logs = Arc::new(MemoryLogRing::default());
        let initial_logs = first.logs.take().unwrap_or_default();
        let held_logs = (
            initial_logs.total_recorded,
            initial_logs.auto_clear_count,
            initial_logs.used_bytes,
        );
        logs.mirror(initial_logs);
        let held_log_seq = AtomicU64::new(logs.latest_seq());
        let loop_guard = Arc::new(LoopGuard::default());
        loop_guard.mirror(first.loop_diagnostics);
        let host = first.host.take().unwrap_or_default();
        let engines = if let Some(startup) = first.startup.take() {
            startup.engines
        } else {
            rpc.call("engines", Value::Null)?
        };
        let rule_engine = UiRules::remote(&config);
        rule_engine.set_remote_hits(first.hits.clone(), first.default_hits);
        let telemetry_seen = Arc::new(RwLock::new(first.telemetry.clone()));
        let journal_available = Arc::new(AtomicBool::new(first.journal_available));
        let held = AtomicU64::new(first.revision);
        let seen = Arc::new(RwLock::new(first));
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("proxyfilter-ui-rpc")
            .enable_all()
            .build()?;
        let (control_tx, control_rx) = mpsc::channel();
        let visual_tray = Arc::new(AtomicBool::new(visual_tray));
        let heartbeat = Arc::new(HeartbeatState::default());

        let core = Arc::new_cyclic(|me| Self {
            rpc: Arc::clone(&rpc),
            runtime,
            config: Arc::new(RwLock::new(config)),
            rule_engine,
            telemetry_seen,
            logs,
            journal_available,
            loop_guard,
            seen,
            host: RwLock::new(host),
            drafts: Arc::default(),
            rule_data: Arc::default(),
            held,
            held_logs: Mutex::new(Some(held_logs)),
            held_log_seq,
            looks: AtomicU64::new(0),
            poll_want_conns: AtomicBool::new(false),
            poll_signal: Arc::new(tokio::sync::Notify::new()),
            engines,
            heartbeat: Arc::clone(&heartbeat),
            visual_tray: Arc::clone(&visual_tray),
            recovered_fault: Mutex::new(recovered_fault),
            control_rx: Mutex::new(Some(control_rx)),
            stop: Arc::new(AtomicBool::new(false)),
            exit_on_disconnect,
            me: me.clone(),
        });

        core.spawn_control_loop(control_tx);
        core.spawn_poll_loop();
        core.refresh_rule_data_async();
        Ok(core)
    }

    fn spawn_control_loop(&self, tx: mpsc::Sender<HostToGuiCmd>) {
        let rpc = Arc::clone(&self.rpc);
        let heartbeat = Arc::clone(&self.heartbeat);
        let visual_tray = Arc::clone(&self.visual_tray);
        let stop = Arc::clone(&self.stop);
        let exit_on_disconnect = self.exit_on_disconnect;
        let _ = std::thread::Builder::new()
            .name("proxyfilter-ui-control".into())
            .spawn(move || {
                let mut consecutive_failures = 0u32;
                while !stop.load(Ordering::Acquire) {
                    let hb = GuiHeartbeat {
                        ui_tick_seq: heartbeat.ui_tick_seq.load(Ordering::Relaxed),
                        hwnd: heartbeat.hwnd.load(Ordering::Relaxed),
                        hidden_in_tray: heartbeat.hidden_in_tray.load(Ordering::Relaxed),
                        has_dirty_drafts: heartbeat.has_dirty_drafts.load(Ordering::Relaxed),
                    };
                    match rpc.call::<ControlWaitReply>("__control_wait", json!(hb)) {
                        Ok(reply) => {
                            consecutive_failures = 0;
                            visual_tray.store(reply.visual_tray, Ordering::Release);
                            if let Some(cmd) = reply.cmd {
                                if tx.send(cmd).is_err() {
                                    break;
                                }
                            }
                        }
                        Err(_) => {
                            if stop.load(Ordering::Acquire) {
                                break;
                            }
                            consecutive_failures = consecutive_failures.saturating_add(1);
                            if consecutive_failures >= 10 {
                                // Host disappeared permanently; exit cleanly so no orphan window stays.
                                if exit_on_disconnect && !stop.load(Ordering::Acquire) {
                                    std::process::exit(0);
                                }
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(200));
                        }
                    }
                }
            });
    }

    fn spawn_poll_loop(&self) {
        let weak = self.me.clone();
        let stop = Arc::clone(&self.stop);
        self.runtime.spawn(async move {
            while !stop.load(Ordering::Acquire) {
                let Some(core) = weak.upgrade() else {
                    break;
                };
                let signal = Arc::clone(&core.poll_signal);
                drop(core);
                let _ = tokio::time::timeout(Duration::from_millis(900), signal.notified()).await;
                if stop.load(Ordering::Acquire) {
                    break;
                }
                let Some(core) = weak.upgrade() else {
                    break;
                };
                let want_conns = core.poll_want_conns.load(Ordering::Relaxed);
                let core_bg = Arc::clone(&core);
                let _ = tokio::task::spawn_blocking(move || {
                    core_bg.poll_mirror(want_conns);
                })
                .await;
            }
        });
    }

    fn mirror_params(&self, want_connections: bool, want_host: bool) -> Value {
        let held_logs = *self.held_logs.lock();
        let logs_since = held_logs
            .map(|(_, clears, used)| (self.held_log_seq.load(Ordering::Acquire), clears, used));
        let opts = MirrorOptions {
            connections: Some(if want_connections {
                CONNECTIONS_SENT
            } else {
                0
            }),
            logs_since,
            want_host: Some(want_host),
            want_startup: None,
        };
        json!([self.held.load(Ordering::Acquire), held_logs, opts])
    }

    fn publish(&self, mut next: Mirror) {
        if let Some(text) = next.config.take() {
            if let Ok(config) = serde_json::from_str::<AppConfig>(&text) {
                if let Some(mut held) = self.config.try_write() {
                    self.rule_engine.publish_remote(&config);
                    *held = config;
                    self.held.store(next.revision, Ordering::Release);
                }
            }
        }
        if let Some(host) = next.host.take() {
            *self.host.write() = host;
        }
        self.rule_engine
            .set_remote_hits(std::mem::take(&mut next.hits), next.default_hits);
        *self.telemetry_seen.write() = next.telemetry.clone();
        self.journal_available
            .store(next.journal_available, Ordering::Release);
        if let Some(logs) = next.logs.take() {
            let version = (logs.total_recorded, logs.auto_clear_count, logs.used_bytes);
            self.logs.mirror(logs);
            self.held_log_seq
                .store(self.logs.latest_seq(), Ordering::Release);
            *self.held_logs.lock() = Some(version);
        } else if let Some(delta) = next.log_delta.take() {
            let version = (
                delta.total_recorded,
                delta.auto_clear_count,
                delta.used_bytes,
            );
            self.logs.apply_delta(delta, MAX_MIRROR_LOGS);
            self.held_log_seq
                .store(self.logs.latest_seq(), Ordering::Release);
            *self.held_logs.lock() = Some(version);
        }
        self.loop_guard.mirror(next.loop_diagnostics);
        *self.seen.write() = next;
    }

    pub(crate) fn poll_mirror(&self, want_connections: bool) {
        let asked = self.looks.load(Ordering::Acquire);
        if let Ok(next) = self
            .rpc
            .call::<Mirror>("mirror", self.mirror_params(want_connections, false))
        {
            if asked == self.looks.load(Ordering::Acquire) {
                self.publish(next);
            }
        }
    }

    fn refresh(&self) {
        self.looks.fetch_add(1, Ordering::AcqRel);
        let want_conns = self.poll_want_conns.load(Ordering::Relaxed);
        if let Ok(next) = self
            .rpc
            .call::<Mirror>("mirror", self.mirror_params(want_conns, false))
        {
            self.publish(next);
        }
    }

    fn change<T: DeserializeOwned>(&self, method: &str, params: Value) -> Result<T> {
        let result = self.rpc.call(method, params);
        self.refresh();
        result
    }

    fn change_then_poll<T: DeserializeOwned>(&self, method: &str, params: Value) -> Result<T> {
        let result = self.rpc.call(method, params);
        self.poll_signal.notify_one();
        result
    }

    fn refresh_rule_data_async(&self) {
        let mut cache = self.rule_data.lock();
        if cache.fetching {
            return;
        }
        cache.fetching = true;
        cache.asked = Some(Instant::now());
        drop(cache);
        let rpc = Arc::clone(&self.rpc);
        let cache = Arc::clone(&self.rule_data);
        std::thread::spawn(move || {
            let res = rpc.call::<RuleDataStatusWire>("rule_data_status", Value::Null);
            let mut st = cache.lock();
            st.fetching = false;
            if let Ok(wire) = res {
                st.wire = wire;
            }
        });
    }

    fn rule_data_wire(&self) -> RuleDataStatusWire {
        let due = {
            let st = self.rule_data.lock();
            st.asked
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(3))
        };
        if due {
            self.refresh_rule_data_async();
        }
        self.rule_data.lock().wire.clone()
    }

    fn draft(&self, hops: &[String]) -> DraftView {
        let mut drafts = self.drafts.lock();
        if drafts.hops != hops {
            drafts.hops = hops.to_vec();
            drafts.view = DraftView::default();
            drafts.asked = None;
        }
        let view = drafts.view.clone();
        let due = drafts
            .asked
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(1));
        if !drafts.waiting && due && !hops.is_empty() {
            drafts.waiting = true;
            drafts.asked = Some(Instant::now());
            drop(drafts);
            let rpc = Arc::clone(&self.rpc);
            let kept = Arc::clone(&self.drafts);
            let hops = hops.to_vec();
            std::thread::spawn(move || {
                let answer = rpc.call::<DraftView>("draft_view", json!([hops]));
                let mut drafts = kept.lock();
                drafts.waiting = false;
                if drafts.hops == hops {
                    if let Ok(view) = answer {
                        drafts.view = view;
                    }
                }
            });
        }
        view
    }

    fn change_draft(&self, hops: &[String], method: &str, params: Value) -> Result<()> {
        let result = self.change(method, params);
        let view = self
            .rpc
            .call::<DraftView>("draft_view", json!([hops]))
            .unwrap_or_default();
        let mut drafts = self.drafts.lock();
        drafts.hops = hops.to_vec();
        drafts.view = view;
        drafts.asked = Some(Instant::now());
        result
    }
}

#[cfg_attr(
    any(windows, target_os = "linux", target_os = "macos"),
    allow(dead_code)
)]
enum UiCoreInner {
    Local(Arc<UnifiedCore>),
    Remote(Arc<RemoteCore>),
}

/// Unified desktop core handle: remote Host-backed [`RemoteCore`] inside
/// Windows/Linux/macOS `--ui-client`, or in-process [`UnifiedCore`] for fallback
/// targets and unit tests.
pub(crate) struct UiCore {
    pub data_dir: PathBuf,
    pub config: UiConfigView,
    pub rule_engine: UiRules,
    pub telemetry: Arc<UiTelemetry>,
    pub loop_guard: Arc<LoopGuard>,
    journal: UiJournal,
    inner: UiCoreInner,
}

impl UiCore {
    #[cfg_attr(
        any(windows, target_os = "linux", target_os = "macos"),
        allow(dead_code)
    )]
    pub(crate) fn local(core: Arc<UnifiedCore>) -> Arc<Self> {
        let telemetry = Arc::new(UiTelemetry::local(Arc::clone(&core.telemetry)));
        let journal = UiJournal::Local(Arc::clone(core.journal()));
        Arc::new(Self {
            data_dir: core.data_dir.clone(),
            config: UiConfigView::Local(core.config.clone()),
            rule_engine: UiRules::Local(core.rule_engine.clone()),
            telemetry,
            loop_guard: Arc::clone(&core.loop_guard),
            journal,
            inner: UiCoreInner::Local(core),
        })
    }

    pub(crate) fn remote(data_dir: PathBuf, core: Arc<RemoteCore>) -> Arc<Self> {
        let telemetry = Arc::new(UiTelemetry::remote(
            Arc::clone(&core.rpc),
            Arc::clone(&core.telemetry_seen),
            Arc::clone(&core.logs),
        ));
        let journal = UiJournal::Remote {
            rpc: Arc::clone(&core.rpc),
            available: Arc::clone(&core.journal_available),
        };
        Arc::new(Self {
            data_dir,
            config: UiConfigView::Remote(Arc::clone(&core.config)),
            rule_engine: core.rule_engine.clone(),
            telemetry,
            loop_guard: Arc::clone(&core.loop_guard),
            journal,
            inner: UiCoreInner::Remote(core),
        })
    }

    pub(crate) fn local_core(&self) -> Option<&Arc<UnifiedCore>> {
        match &self.inner {
            UiCoreInner::Local(core) => Some(core),
            UiCoreInner::Remote(_) => None,
        }
    }

    pub(crate) fn is_remote(&self) -> bool {
        matches!(self.inner, UiCoreInner::Remote(_))
    }

    pub(crate) fn host_has_visual_tray(&self) -> bool {
        match &self.inner {
            UiCoreInner::Local(_) => false,
            UiCoreInner::Remote(r) => r.visual_tray.load(Ordering::Acquire),
        }
    }

    pub(crate) fn take_recovered_fault(&self) -> Option<GuiFault> {
        match &self.inner {
            UiCoreInner::Local(_) => None,
            UiCoreInner::Remote(r) => r.recovered_fault.lock().take(),
        }
    }

    pub(crate) fn record_ui_heartbeat(&self, hwnd: isize, hidden: bool, dirty: bool) {
        if let UiCoreInner::Remote(r) = &self.inner {
            r.heartbeat.hwnd.store(hwnd, Ordering::Relaxed);
            r.heartbeat.hidden_in_tray.store(hidden, Ordering::Relaxed);
            r.heartbeat.has_dirty_drafts.store(dirty, Ordering::Relaxed);
            r.heartbeat.ui_tick_seq.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(crate) fn report_exit_intent(&self, intent: GuiExitIntent) {
        if let UiCoreInner::Remote(r) = &self.inner {
            let _ = r.rpc.call::<()>("__gui_intent", json!([intent]));
        }
    }

    pub(crate) fn ack_control(&self, seq: u64) {
        if let UiCoreInner::Remote(r) = &self.inner {
            let rpc = Arc::clone(&r.rpc);
            std::thread::spawn(move || {
                let _ = rpc.call::<()>("__control_ack", json!([seq]));
            });
        }
    }

    pub(crate) fn take_control_rx(&self) -> Option<mpsc::Receiver<HostToGuiCmd>> {
        match &self.inner {
            UiCoreInner::Local(_) => None,
            UiCoreInner::Remote(r) => r.control_rx.lock().take(),
        }
    }

    pub(crate) fn set_wants_connections(&self, want: bool) {
        if let UiCoreInner::Remote(r) = &self.inner {
            r.poll_want_conns.store(want, Ordering::Relaxed);
        }
    }

    pub(crate) fn request_poll(&self) {
        if let UiCoreInner::Remote(r) = &self.inner {
            r.poll_signal.notify_one();
        }
    }

    pub(crate) fn create_wifi_controller(&self) -> UiWifiController {
        match &self.inner {
            UiCoreInner::Local(c) => UiWifiController::Local(
                crate::core::wifi::WifiController::new(&c.data_dir, Arc::clone(&c.loop_guard)),
            ),
            UiCoreInner::Remote(r) => {
                UiWifiController::Remote(RemoteWifiController::new(Arc::clone(&r.rpc)))
            }
        }
    }

    pub(crate) fn dns_stats(&self) -> Option<DnsStats> {
        match &self.inner {
            UiCoreInner::Local(_) => proxyfilter_engine::dns::current().map(|d| d.stats()),
            UiCoreInner::Remote(r) => r.seen.read().dns_stats.map(|s| DnsStats {
                queries: s.queries,
                fake_answers: s.fake_answers,
                forwarded: s.forwarded,
                nodata: 0,
                malformed: 0,
                upstream_errors: s.upstream_errors,
                fail_closed: s.fail_closed,
                pool: PoolStats {
                    mappings: s.pool_mappings,
                    capacity: s.pool_capacity,
                    evictions: 0,
                },
            }),
        }
    }

    pub(crate) fn journal(&self) -> &UiJournal {
        &self.journal
    }

    pub(crate) fn config_revision(&self) -> u64 {
        match &self.inner {
            UiCoreInner::Local(c) => c.config_revision(),
            UiCoreInner::Remote(r) => r.held.load(Ordering::Acquire),
        }
    }

    pub(crate) fn config_snapshot(&self) -> (u64, AppConfig) {
        match &self.inner {
            UiCoreInner::Local(c) => c.config_snapshot(),
            UiCoreInner::Remote(r) => (r.held.load(Ordering::Acquire), r.config.read().clone()),
        }
    }

    pub(crate) fn engine_status(&self) -> EngineStatus {
        match &self.inner {
            UiCoreInner::Local(c) => c.engine_status(),
            UiCoreInner::Remote(r) => r.seen.read().engine_status,
        }
    }

    pub(crate) fn display_status(&self) -> EngineStatus {
        match &self.inner {
            UiCoreInner::Local(c) => c.display_status(),
            UiCoreInner::Remote(r) => r.seen.read().display_status,
        }
    }

    pub(crate) fn command_state(&self) -> CommandState {
        match &self.inner {
            UiCoreInner::Local(c) => c.command_state(),
            UiCoreInner::Remote(r) => r.seen.read().command_state,
        }
    }

    pub(crate) fn main_address(&self, cfg: &AppConfig) -> String {
        match &self.inner {
            UiCoreInner::Local(c) => c.main_address(cfg),
            UiCoreInner::Remote(r) => r.seen.read().main_address.clone(),
        }
    }

    pub(crate) fn main_listener_running(&self) -> bool {
        match &self.inner {
            UiCoreInner::Local(c) => c.main_listener_running(),
            UiCoreInner::Remote(r) => r.seen.read().main_listener_running,
        }
    }

    pub(crate) fn active_profile(&self) -> Option<String> {
        match &self.inner {
            UiCoreInner::Local(c) => c.active_profile(),
            UiCoreInner::Remote(r) => r.seen.read().active_profile.clone(),
        }
    }

    pub(crate) fn system_port_id(&self) -> Option<String> {
        match &self.inner {
            UiCoreInner::Local(c) => c.system_port_id(),
            UiCoreInner::Remote(r) => r.seen.read().system_port.clone(),
        }
    }

    pub(crate) fn is_os_system_proxy_applied(&self) -> bool {
        match &self.inner {
            UiCoreInner::Local(c) => c.is_os_system_proxy_applied(),
            UiCoreInner::Remote(r) => r.seen.read().system_proxy_applied,
        }
    }

    pub(crate) fn running_ports(&self) -> usize {
        match &self.inner {
            UiCoreInner::Local(c) => c.running_ports(),
            UiCoreInner::Remote(r) => r.seen.read().running_ports,
        }
    }

    pub(crate) fn port_stats(&self, id: &str) -> PortStats {
        match &self.inner {
            UiCoreInner::Local(c) => c.port_stats(id),
            UiCoreInner::Remote(r) => r
                .seen
                .read()
                .port_stats
                .get(id)
                .copied()
                .unwrap_or_default(),
        }
    }

    pub(crate) fn forward_stats(&self, id: &str) -> PortStats {
        match &self.inner {
            UiCoreInner::Local(c) => c.forward_stats(id),
            UiCoreInner::Remote(r) => r
                .seen
                .read()
                .forward_stats
                .get(id)
                .copied()
                .unwrap_or_default(),
        }
    }

    pub(crate) fn strict_status(&self) -> StrictStatus {
        match &self.inner {
            UiCoreInner::Local(c) => c.strict_status(),
            UiCoreInner::Remote(r) => r.seen.read().strict,
        }
    }

    pub(crate) fn has_recovery_notice(&self) -> bool {
        match &self.inner {
            UiCoreInner::Local(c) => c.has_recovery_notice(),
            UiCoreInner::Remote(r) => r.seen.read().recovery_notice,
        }
    }

    pub(crate) fn diagnostic(&self) -> Option<String> {
        match &self.inner {
            UiCoreInner::Local(c) => c.diagnostic(),
            UiCoreInner::Remote(r) => r.seen.read().diagnostic.clone(),
        }
    }

    pub(crate) fn is_encrypted(&self) -> bool {
        match &self.inner {
            UiCoreInner::Local(c) => c.is_encrypted(),
            UiCoreInner::Remote(r) => r.seen.read().encrypted,
        }
    }

    pub(crate) fn preferences(&self) -> Preferences {
        match &self.inner {
            UiCoreInner::Local(c) => c.preferences(),
            UiCoreInner::Remote(r) => r.seen.read().preferences,
        }
    }

    pub(crate) fn engine_descriptors(&self) -> Vec<EngineDescriptor> {
        match &self.inner {
            UiCoreInner::Local(c) => c.engine_descriptors(),
            UiCoreInner::Remote(r) => r.engines.clone(),
        }
    }

    pub(crate) fn any_probe_running(&self) -> bool {
        match &self.inner {
            UiCoreInner::Local(c) => c.any_probe_running(),
            UiCoreInner::Remote(r) => r.seen.read().probe_running,
        }
    }

    pub(crate) fn probe_status(&self, id: &str) -> Option<String> {
        match &self.inner {
            UiCoreInner::Local(c) => c.probe_status(id),
            UiCoreInner::Remote(r) => r.seen.read().probe_status.get(id).cloned(),
        }
    }

    pub(crate) fn udp_probe_state(&self, id: &str) -> Option<UdpProbeState> {
        match &self.inner {
            UiCoreInner::Local(c) => c.udp_probe_state(id),
            UiCoreInner::Remote(r) => r.seen.read().udp_probe.get(id).copied(),
        }
    }

    pub(crate) fn node_server_ips(&self, id: &str) -> (Option<Ipv4Addr>, Option<Ipv6Addr>) {
        match &self.inner {
            UiCoreInner::Local(c) => c.node_server_ips(id),
            UiCoreInner::Remote(r) => r
                .seen
                .read()
                .node_server_ips
                .get(id)
                .copied()
                .unwrap_or_default(),
        }
    }

    pub(crate) fn node_ips(&self, id: &str) -> NodeIps {
        match &self.inner {
            UiCoreInner::Local(c) => c.node_ips(id),
            UiCoreInner::Remote(r) => r.seen.read().node_ips.get(id).copied().unwrap_or_default(),
        }
    }

    pub(crate) fn node_ip_problem(&self, id: &str) -> Option<Problem> {
        match &self.inner {
            UiCoreInner::Local(c) => c.node_ip_problem(id),
            UiCoreInner::Remote(r) => r.seen.read().node_ip_problems.get(id).copied(),
        }
    }

    pub(crate) fn known_place(&self, ip: IpAddr) -> Option<Place> {
        match &self.inner {
            UiCoreInner::Local(c) => c.known_place(ip),
            UiCoreInner::Remote(_) => match self.ip_place(ip) {
                Place::Pending => None,
                place => Some(place),
            },
        }
    }

    pub(crate) fn ip_place(&self, ip: IpAddr) -> Place {
        match &self.inner {
            UiCoreInner::Local(c) => c.ip_place(ip),
            UiCoreInner::Remote(r) => {
                if let Some(place) = r.seen.read().places.get(&ip) {
                    return place.clone();
                }
                let drafts = r.drafts.lock();
                drafts
                    .view
                    .places
                    .iter()
                    .find(|(addr, _)| *addr == ip)
                    .map_or(Place::Pending, |(_, place)| place.clone())
            }
        }
    }

    pub(crate) fn trial_chain(&self, hops: &[String], only: Option<usize>) -> Result<()> {
        match &self.inner {
            UiCoreInner::Local(c) => c.trial_chain(hops, only),
            UiCoreInner::Remote(r) => r.change_draft(hops, "trial_chain", json!([hops, only])),
        }
    }

    pub(crate) fn chain_trial(&self, hops: &[String]) -> Vec<Layer> {
        match &self.inner {
            UiCoreInner::Local(c) => c.chain_trial(hops),
            UiCoreInner::Remote(r) => {
                let mut layers = r.draft(hops).layers;
                layers.resize(hops.len(), Layer::Untested);
                layers
            }
        }
    }

    pub(crate) fn refresh_draft_exit(&self, hops: &[String]) -> Result<()> {
        match &self.inner {
            UiCoreInner::Local(c) => c.refresh_draft_exit(hops),
            UiCoreInner::Remote(r) => r.change_draft(hops, "refresh_draft_exit", json!([hops])),
        }
    }

    pub(crate) fn draft_exit(&self, hops: &[String]) -> (NodeIps, Option<Problem>) {
        match &self.inner {
            UiCoreInner::Local(c) => c.draft_exit(hops),
            UiCoreInner::Remote(r) => {
                let view = r.draft(hops);
                (view.exit, view.problem)
            }
        }
    }

    pub(crate) fn relocate_servers(&self, ids: &[String]) -> Result<()> {
        match &self.inner {
            UiCoreInner::Local(c) => c.relocate_servers(ids),
            UiCoreInner::Remote(r) => r.change_then_poll("relocate_servers", json!([ids])),
        }
    }

    pub(crate) fn own_ips(&self) -> OwnIps {
        match &self.inner {
            UiCoreInner::Local(c) => c.own_ips(),
            UiCoreInner::Remote(r) => r.seen.read().own_ips.clone(),
        }
    }

    pub(crate) fn ip_lookup(&self) -> LookupState {
        match &self.inner {
            UiCoreInner::Local(c) => c.ip_lookup(),
            UiCoreInner::Remote(r) => r.seen.read().ip_lookup.clone(),
        }
    }

    pub(crate) fn exit_ip(&self) -> Option<ExitCheck> {
        match &self.inner {
            UiCoreInner::Local(c) => c.exit_ip(),
            UiCoreInner::Remote(r) => r.seen.read().exit_check.clone(),
        }
    }

    pub(crate) fn web_settings(&self) -> WebSettings {
        match &self.inner {
            UiCoreInner::Local(c) => c.web_settings(),
            UiCoreInner::Remote(r) => r.seen.read().web_settings.clone(),
        }
    }

    pub(crate) fn web_status(&self) -> WebStatus {
        match &self.inner {
            UiCoreInner::Local(c) => c.web_status(),
            UiCoreInner::Remote(r) => r.seen.read().web_status.clone(),
        }
    }

    pub(crate) fn set_web_password(
        self: &Arc<Self>,
        current: Option<String>,
        new: String,
    ) -> std::result::Result<WebStatus, WebError> {
        match &self.inner {
            UiCoreInner::Local(c) => c.set_web_password(current, new),
            UiCoreInner::Remote(r) => {
                let params = json!([current.unwrap_or_default(), new]);
                r.change::<std::result::Result<WebStatus, WebError>>("set_web_password", params)
                    .unwrap_or_else(|e| Err(WebError::Start(e.to_string())))
            }
        }
    }

    pub(crate) fn save_web_settings(
        self: &Arc<Self>,
        settings: WebSettings,
    ) -> std::result::Result<WebStatus, WebError> {
        match &self.inner {
            UiCoreInner::Local(c) => c.save_web_settings(settings),
            UiCoreInner::Remote(r) => r
                .change::<std::result::Result<WebStatus, WebError>>(
                    "save_web_settings",
                    json!([settings]),
                )
                .unwrap_or_else(|e| Err(WebError::Start(e.to_string()))),
        }
    }

    pub(crate) fn try_submit(
        &self,
        command: AppCommand,
        expected_config_revision: u64,
    ) -> Result<Pin<Box<dyn Future<Output = Result<u64>> + Send + 'static>>> {
        match &self.inner {
            UiCoreInner::Local(c) => Ok(Box::pin(c.try_submit(command, expected_config_revision)?)),
            UiCoreInner::Remote(r) => {
                let state = command.state();
                let params = match command {
                    AppCommand::Apply(config) => json!([
                        "apply",
                        expected_config_revision,
                        serde_json::to_string(&config)?
                    ]),
                    AppCommand::Switch(mode) => {
                        json!(["switch", expected_config_revision, mode])
                    }
                    AppCommand::Start => json!(["start", expected_config_revision]),
                    AppCommand::Stop => json!(["stop", expected_config_revision]),
                };
                r.seen.write().command_state = state;
                let task_core = Arc::clone(r);
                let task = r.runtime.spawn_blocking(move || {
                    let res = task_core.rpc.call::<u64>("submit", params);
                    task_core.refresh();
                    res
                });
                Ok(Box::pin(async move {
                    task.await.map_err(|_| {
                        anyhow!(Problem::new(crate::i18n::runtime::task_stopped, "PF1108"))
                    })?
                }))
            }
        }
    }

    pub(crate) fn start_engine(&self) -> Result<()> {
        match &self.inner {
            UiCoreInner::Local(c) => c.start_engine(),
            UiCoreInner::Remote(r) => r.change("start_engine", Value::Null),
        }
    }

    pub(crate) fn switch_engine(&self, mode: EngineMode) -> Result<()> {
        match &self.inner {
            UiCoreInner::Local(c) => c.switch_engine(mode),
            UiCoreInner::Remote(r) => r.change("switch_engine", json!([mode])),
        }
    }

    pub(crate) fn set_strict(&self, on: bool) -> Result<()> {
        match &self.inner {
            UiCoreInner::Local(c) => c.set_strict(on),
            UiCoreInner::Remote(r) => r.change("set_strict", json!([on])),
        }
    }

    pub(crate) fn select_system_proxy(
        &self,
        id: Option<String>,
        enabled: bool,
        expected: u64,
    ) -> Result<()> {
        match &self.inner {
            UiCoreInner::Local(c) => c.select_system_proxy(id, enabled, expected),
            UiCoreInner::Remote(r) => {
                r.change("select_system_proxy", json!([id, enabled, expected]))
            }
        }
    }

    pub(crate) fn save_preferences(&self, preferences: Preferences) -> Result<()> {
        match &self.inner {
            UiCoreInner::Local(c) => c.save_preferences(preferences),
            UiCoreInner::Remote(r) => r.change("save_preferences", json!([preferences])),
        }
    }

    pub(crate) fn clear_logs(&self) -> Result<()> {
        match &self.inner {
            UiCoreInner::Local(c) => c.clear_logs(),
            UiCoreInner::Remote(r) => r.change_then_poll("clear_logs", Value::Null),
        }
    }

    pub(crate) fn dismiss_recovery_notice(&self) {
        match &self.inner {
            UiCoreInner::Local(c) => c.dismiss_recovery_notice(),
            UiCoreInner::Remote(r) => {
                let _ = r.change_then_poll::<()>("dismiss_recovery_notice", Value::Null);
            }
        }
    }

    pub(crate) fn read_profile_toml(&self, id: Option<&str>) -> Result<String> {
        match &self.inner {
            UiCoreInner::Local(c) => c.read_profile_toml(id),
            UiCoreInner::Remote(r) => r.rpc.call("read_profile_toml", json!([id])),
        }
    }

    pub(crate) fn list_profiles(&self) -> Result<Vec<ProfileInfo>> {
        match &self.inner {
            UiCoreInner::Local(c) => c.list_profiles(),
            UiCoreInner::Remote(r) => r.rpc.call("list_profiles", Value::Null),
        }
    }

    pub(crate) fn switch_profile(&self, id: &str) -> Result<SwitchReport> {
        match &self.inner {
            UiCoreInner::Local(c) => c.switch_profile(id),
            UiCoreInner::Remote(r) => {
                let backup_name = r.change("switch_profile", json!([id]))?;
                Ok(SwitchReport { backup_name })
            }
        }
    }

    pub(crate) fn rename_profile(&self, id: &str, name: &str) -> Result<()> {
        match &self.inner {
            UiCoreInner::Local(c) => c.rename_profile(id, name),
            UiCoreInner::Remote(r) => r.change("rename_profile", json!([id, name])),
        }
    }

    pub(crate) fn duplicate_profile(&self, id: &str, name: &str) -> Result<String> {
        match &self.inner {
            UiCoreInner::Local(c) => c.duplicate_profile(id, name),
            UiCoreInner::Remote(r) => r.change("duplicate_profile", json!([id, name])),
        }
    }

    pub(crate) fn delete_profile(&self, id: &str) -> Result<()> {
        match &self.inner {
            UiCoreInner::Local(c) => c.delete_profile(id),
            UiCoreInner::Remote(r) => r.change("delete_profile", json!([id])),
        }
    }

    pub(crate) fn save_profile_as(&self, name: &str) -> Result<String> {
        match &self.inner {
            UiCoreInner::Local(c) => c.save_profile_as(name),
            UiCoreInner::Remote(r) => r.change("save_profile_as", json!([name])),
        }
    }

    pub(crate) fn save_profile_toml(&self, id: &str, raw: &str) -> Result<RoutingProfile> {
        match &self.inner {
            UiCoreInner::Local(c) => c.save_profile_toml(id, raw),
            UiCoreInner::Remote(r) => r.change("save_profile_toml", json!([id, raw])),
        }
    }

    pub(crate) fn apply_profile_toml(&self, raw: &str) -> Result<RoutingProfile> {
        match &self.inner {
            UiCoreInner::Local(c) => c.apply_profile_toml(raw),
            UiCoreInner::Remote(r) => r.change("apply_profile_toml", json!([raw])),
        }
    }

    pub(crate) fn create_profile_from_toml(
        &self,
        raw: &str,
        name_hint: &str,
    ) -> Result<(String, RoutingProfile)> {
        match &self.inner {
            UiCoreInner::Local(c) => c.create_profile_from_toml(raw, name_hint),
            UiCoreInner::Remote(r) => r.change("create_profile_from_toml", json!([raw, name_hint])),
        }
    }

    pub(crate) fn import_profile(&self, name: &str, profile: RoutingProfile) -> Result<String> {
        match &self.inner {
            UiCoreInner::Local(c) => c.import_profile(name, profile),
            UiCoreInner::Remote(r) => r.change("import_profile", json!([name, profile])),
        }
    }

    pub(crate) fn import_bundle(&self, bundle: ConfigBundle) -> Result<()> {
        match &self.inner {
            UiCoreInner::Local(c) => c.import_bundle(bundle),
            UiCoreInner::Remote(r) => {
                let text = proxyfilter_core::encode_bundle(&bundle)?;
                r.change("import_bundle", json!([text]))
            }
        }
    }

    pub(crate) fn export_bundle(&self, ui_prefs: String) -> Result<String> {
        match &self.inner {
            UiCoreInner::Local(c) => c.export_bundle(ui_prefs),
            UiCoreInner::Remote(r) => r.rpc.call("export_bundle", json!([ui_prefs])),
        }
    }

    pub(crate) fn enable_encryption(&self, passphrase: &str) -> Result<()> {
        match &self.inner {
            UiCoreInner::Local(c) => c.enable_encryption(passphrase),
            UiCoreInner::Remote(r) => r.change("enable_encryption", json!([passphrase])),
        }
    }

    pub(crate) fn disable_encryption(&self, current_passphrase: &str) -> Result<()> {
        match &self.inner {
            UiCoreInner::Local(c) => c.disable_encryption(current_passphrase),
            UiCoreInner::Remote(r) => r.change("disable_encryption", json!([current_passphrase])),
        }
    }

    pub(crate) fn change_passphrase(&self, current: &str, new: &str) -> Result<()> {
        match &self.inner {
            UiCoreInner::Local(c) => c.change_passphrase(current, new),
            UiCoreInner::Remote(r) => r.change("change_passphrase", json!([current, new])),
        }
    }

    pub(crate) fn probe_all_nodes(&self, ids: &[String]) -> Result<usize> {
        match &self.inner {
            UiCoreInner::Local(c) => c.probe_all_nodes(ids),
            UiCoreInner::Remote(r) => r.change_then_poll("probe_all_nodes", json!([ids])),
        }
    }

    pub(crate) fn probe_nodes_udp(&self, ids: &[String]) -> Result<usize> {
        match &self.inner {
            UiCoreInner::Local(c) => c.probe_nodes_udp(ids),
            UiCoreInner::Remote(r) => r.change_then_poll("probe_nodes_udp", json!([ids])),
        }
    }

    pub(crate) fn refresh_node_ips(&self, ids: &[String]) -> Result<usize> {
        match &self.inner {
            UiCoreInner::Local(c) => c.refresh_node_ips(ids),
            UiCoreInner::Remote(r) => r.change_then_poll("refresh_node_ips", json!([ids])),
        }
    }

    pub(crate) fn refresh_own_ips(&self) -> Result<()> {
        match &self.inner {
            UiCoreInner::Local(c) => c.refresh_own_ips(),
            UiCoreInner::Remote(r) => r.change_then_poll("refresh_own_ips", Value::Null),
        }
    }

    pub(crate) fn lookup_ip(&self, raw: &str) -> Result<()> {
        match &self.inner {
            UiCoreInner::Local(c) => c.lookup_ip(raw),
            UiCoreInner::Remote(r) => r.change_then_poll("lookup_ip", json!([raw])),
        }
    }

    pub(crate) fn check_exit_ip(&self) -> Result<()> {
        match &self.inner {
            UiCoreInner::Local(c) => c.check_exit_ip(),
            UiCoreInner::Remote(r) => r.change_then_poll("check_exit_ip", Value::Null),
        }
    }

    pub(crate) fn resolve_host(
        &self,
        host: String,
    ) -> Result<JoinHandle<std::result::Result<Resolved, Problem>>> {
        match &self.inner {
            UiCoreInner::Local(c) => c.resolve_host(host),
            UiCoreInner::Remote(r) => {
                let rpc = Arc::clone(&r.rpc);
                Ok(r.runtime
                    .spawn_blocking(move || flatten(rpc.call("resolve_host", json!([host])))))
            }
        }
    }

    pub(crate) fn check_port(
        &self,
        host: String,
        port: u16,
    ) -> Result<JoinHandle<std::result::Result<Reached, Problem>>> {
        match &self.inner {
            UiCoreInner::Local(c) => c.check_port(host, port),
            UiCoreInner::Remote(r) => {
                let rpc = Arc::clone(&r.rpc);
                Ok(r.runtime
                    .spawn_blocking(move || flatten(rpc.call("check_port", json!([host, port])))))
            }
        }
    }

    pub(crate) fn rule_data_status(&self) -> RuleDataStatus {
        match &self.inner {
            UiCoreInner::Local(c) => c.rule_data_status(),
            UiCoreInner::Remote(r) => {
                let wire = r.rule_data_wire();
                RuleDataStatus {
                    geosite: ms_to_time(wire.geosite_ms),
                    geoip: ms_to_time(wire.geoip_ms),
                }
            }
        }
    }

    pub(crate) fn rule_list_updated(&self, url: &str) -> Option<SystemTime> {
        match &self.inner {
            UiCoreInner::Local(c) => c.rule_list_updated(url),
            UiCoreInner::Remote(r) => ms_to_time(r.rule_data_wire().lists_ms.get(url).copied()),
        }
    }

    pub(crate) fn forget_rule_list(&self, url: &str) {
        match &self.inner {
            UiCoreInner::Local(c) => c.forget_rule_list(url),
            UiCoreInner::Remote(r) => {
                let _ = r.rpc.call::<()>("forget_rule_list", json!([url]));
                r.refresh_rule_data_async();
            }
        }
    }

    pub(crate) fn download_geo_data(
        self: &Arc<Self>,
        proxy: String,
    ) -> JoinHandle<std::result::Result<(), RuleDataFault>> {
        match &self.inner {
            UiCoreInner::Local(c) => c.download_geo_data(proxy),
            UiCoreInner::Remote(r) => {
                let task_core = Arc::clone(r);
                r.runtime.spawn_blocking(move || {
                    let res = task_core
                        .rpc
                        .call::<std::result::Result<(), RuleDataFault>>(
                            "download_geo_data",
                            json!([proxy]),
                        )
                        .unwrap_or(Err(RuleDataFault::Network));
                    task_core.refresh_rule_data_async();
                    res
                })
            }
        }
    }

    pub(crate) fn download_rule_list(
        self: &Arc<Self>,
        url: String,
        proxy: String,
    ) -> JoinHandle<std::result::Result<(usize, usize), RuleDataFault>> {
        match &self.inner {
            UiCoreInner::Local(c) => c.download_rule_list(url, proxy),
            UiCoreInner::Remote(r) => {
                let task_core = Arc::clone(r);
                r.runtime.spawn_blocking(move || {
                    let res = task_core
                        .rpc
                        .call::<std::result::Result<(usize, usize), RuleDataFault>>(
                            "download_rule_list",
                            json!([url, proxy]),
                        )
                        .unwrap_or(Err(RuleDataFault::Network));
                    task_core.refresh_rule_data_async();
                    res
                })
            }
        }
    }

    pub(crate) fn check_release(
        &self,
        proxy: String,
    ) -> JoinHandle<std::result::Result<(Check, UpdateRoute), Fault>> {
        match &self.inner {
            UiCoreInner::Local(c) => c.check_release(proxy),
            UiCoreInner::Remote(r) => {
                let rpc = Arc::clone(&r.rpc);
                r.runtime.spawn_blocking(move || {
                    match rpc.call::<std::result::Result<(Check, UpdateRoute), String>>(
                        "check_release",
                        json!([proxy]),
                    ) {
                        Ok(found) => found.map_err(|code| decode_fault(&code)),
                        Err(_) => Err(Fault::Network),
                    }
                })
            }
        }
    }

    pub(crate) fn kept_release(&self, asset: Asset) -> JoinHandle<Option<UiDownload>> {
        match &self.inner {
            UiCoreInner::Local(c) => {
                let inner = c.kept_release(asset);
                let mut guard = AbortOnDrop(Some(inner.abort_handle()));
                c.spawn_ui(async move {
                    let found = inner.await.ok().flatten().map(UiDownload::Local);
                    guard.disarm();
                    found
                })
            }
            UiCoreInner::Remote(r) => {
                let rpc = Arc::clone(&r.rpc);
                r.runtime.spawn_blocking(move || {
                    matches!(rpc.call::<bool>("kept_release", json!([])), Ok(true))
                        .then_some(UiDownload::Remote)
                })
            }
        }
    }

    pub(crate) fn download_release(
        &self,
        proxy: String,
        asset: Asset,
        preferred: Option<UpdateRoute>,
        transfer: Arc<Transfer>,
    ) -> JoinHandle<std::result::Result<(UiDownload, UpdateRoute), Fault>> {
        match &self.inner {
            UiCoreInner::Local(c) => {
                let inner = c.download_release(proxy, asset, preferred, transfer);
                let mut guard = AbortOnDrop(Some(inner.abort_handle()));
                c.spawn_ui(async move {
                    let res = inner
                        .await
                        .map_err(|_| Fault::Storage)?
                        .map(|(download, route)| (UiDownload::Local(download), route));
                    guard.disarm();
                    res
                })
            }
            UiCoreInner::Remote(r) => {
                let rpc = Arc::clone(&r.rpc);
                r.runtime.spawn(async move {
                    let mut cancel = CancelRemoteDownload {
                        rpc: Arc::clone(&rpc),
                        armed: true,
                    };
                    let start_rpc = Arc::clone(&rpc);
                    let started = tokio::task::spawn_blocking(move || {
                        start_rpc.call::<()>("download_release", json!([proxy, preferred]))
                    })
                    .await;
                    if !matches!(started, Ok(Ok(()))) {
                        cancel.armed = false;
                        return Err(Fault::Install);
                    }
                    loop {
                        tokio::time::sleep(Duration::from_millis(250)).await;
                        let poll_rpc = Arc::clone(&rpc);
                        let status = tokio::task::spawn_blocking(move || {
                            poll_rpc.call::<DownloadStatusReply>("download_status", Value::Null)
                        })
                        .await;
                        let Ok(Ok(status)) = status else {
                            cancel.armed = false;
                            return Err(Fault::Network);
                        };
                        transfer.received.store(status.done, Ordering::Relaxed);
                        transfer.speed.store(status.speed, Ordering::Relaxed);
                        transfer.left.store(status.left, Ordering::Relaxed);
                        *transfer.route.lock() = status.route;
                        if let Some(done) = status.result {
                            cancel.armed = false;
                            return match done {
                                Ok(route) => Ok((UiDownload::Remote, route)),
                                Err(code) => Err(decode_fault(&code)),
                            };
                        }
                    }
                })
            }
        }
    }

    pub(crate) fn install_release(
        &self,
        download: UiDownload,
        engine_running: Option<bool>,
    ) -> JoinHandle<std::result::Result<(), Fault>> {
        match (&self.inner, download) {
            (UiCoreInner::Local(c), UiDownload::Local(d)) => c.install_release(d, engine_running),
            (UiCoreInner::Remote(r), _) => {
                let rpc = Arc::clone(&r.rpc);
                let running = engine_running.unwrap_or(false);
                let allow_portable = engine_running.is_some();
                r.runtime.spawn_blocking(move || {
                    match rpc.call::<std::result::Result<(), String>>(
                        "install_release",
                        json!([running, allow_portable]),
                    ) {
                        Ok(res) => res.map_err(|code| decode_fault(&code)),
                        Err(_) => Err(Fault::Install),
                    }
                })
            }
            (UiCoreInner::Local(_), UiDownload::Remote) => {
                unreachable!("local core never produces remote downloads")
            }
        }
    }

    pub(crate) fn start_elevation(&self, target: &str) -> JoinHandle<Result<u64>> {
        let token = target.to_owned();
        match &self.inner {
            UiCoreInner::Remote(r) => {
                let rpc = Arc::clone(&r.rpc);
                r.runtime
                    .spawn_blocking(move || rpc.call::<u64>("start_elevation", json!([token])))
            }
            UiCoreInner::Local(c) => {
                c.spawn_ui(async move { anyhow::bail!("local elevation uses direct flow") })
            }
        }
    }

    pub(crate) fn poll_elevation(&self) -> JoinHandle<Result<Value>> {
        match &self.inner {
            UiCoreInner::Remote(r) => {
                let rpc = Arc::clone(&r.rpc);
                r.runtime
                    .spawn_blocking(move || rpc.call::<Value>("poll_elevation", Value::Null))
            }
            UiCoreInner::Local(c) => {
                c.spawn_ui(async move { anyhow::bail!("local elevation uses direct flow") })
            }
        }
    }

    pub(crate) fn scripts_load(
        &self,
    ) -> Result<crate::core::startup_scripts::StartupScriptsConfig> {
        match &self.inner {
            UiCoreInner::Local(_) => crate::core::startup_scripts::load_config(&self.data_dir),
            UiCoreInner::Remote(r) => r.rpc.call("scripts_load", Value::Null),
        }
    }

    pub(crate) fn scripts_results(&self) -> Vec<crate::core::startup_scripts::ScriptRunResult> {
        match &self.inner {
            UiCoreInner::Local(_) => crate::core::startup_scripts::last_results(),
            UiCoreInner::Remote(r) => r
                .rpc
                .call("scripts_results", Value::Null)
                .unwrap_or_default(),
        }
    }

    pub(crate) fn scripts_save(
        &self,
        config: &crate::core::startup_scripts::StartupScriptsConfig,
    ) -> Result<()> {
        match &self.inner {
            UiCoreInner::Local(_) => {
                crate::core::startup_scripts::save_config(&self.data_dir, config)
            }
            UiCoreInner::Remote(r) => r.rpc.call("scripts_save", json!([config])),
        }
    }

    pub(crate) fn scripts_run(
        &self,
        script: &crate::core::startup_scripts::StartupScript,
    ) -> Result<crate::core::startup_scripts::ScriptRunResult> {
        match &self.inner {
            UiCoreInner::Local(_) => {
                let res = crate::core::startup_scripts::run_script_blocking(script);
                crate::core::startup_scripts::record_result(res.clone());
                Ok(res)
            }
            UiCoreInner::Remote(r) => r.rpc.call("scripts_run", json!([script])),
        }
    }
}

fn ms_to_time(ms: Option<u64>) -> Option<SystemTime> {
    ms.map(|v| UNIX_EPOCH + Duration::from_millis(v))
}

fn flatten<T>(answer: Result<std::result::Result<T, Problem>>) -> std::result::Result<T, Problem> {
    answer.unwrap_or_else(|error| Err(Problem::from_error(&error)))
}

fn decode_fault(wire: &str) -> Fault {
    let (code, until) = match wire.split_once('@') {
        Some((code, until)) => (code, until.parse().ok()),
        None => (wire, None),
    };
    [
        Fault::Proxy,
        Fault::Network,
        Fault::RateLimit(until),
        Fault::Metadata,
        Fault::InvalidAsset,
        Fault::Storage,
        Fault::Elevated,
        Fault::Install,
    ]
    .into_iter()
    .find(|fault| fault.code() == code)
    .unwrap_or(Fault::Network)
}

fn read_bootstrap_line<T: DeserializeOwned>() -> Result<(T, std::io::Stdin)> {
    use std::io::Read;
    let stdin = std::io::stdin();
    let mut reader = BufReader::new(stdin);
    let mut buf = Vec::new();
    let read = (&mut reader)
        .take(MAX_BOOTSTRAP_BYTES as u64)
        .read_until(b'\n', &mut buf)?;
    if read == 0 {
        anyhow::bail!("missing bootstrap line on stdin");
    }
    let payload: T = serde_json::from_slice(&buf)?;
    let stdin = reader.into_inner();
    Ok((payload, stdin))
}

/// Entrypoint for `--ui-client`. Reads its private endpoint and session token
/// from `stdin` (never argv) and terminates immediately if the Host dies.
pub(crate) fn start_gui_client() -> Result<()> {
    let (bootstrap, stdin) = read_bootstrap_line::<super::protocol::BootstrapPayload>()?;
    spawn_stdin_eof_watcher(stdin);
    spawn_parent_exit_watcher(bootstrap.host_pid);
    if let Ok((prefs, _)) =
        proxyfilter_core::PersistenceStore::new(&bootstrap.data_dir).load_preferences_with_warning()
    {
        crate::i18n::activate(prefs.language);
    }
    #[cfg(target_os = "linux")]
    {
        if !crate::ui::render_env::has_linux_display() {
            anyhow::bail!("{}", crate::i18n::cli::no_display());
        }
        crate::system::prepare_x11_scale_factor();
    }
    let remote = RemoteCore::connect(
        bootstrap.endpoint,
        bootstrap.token,
        bootstrap.visual_tray,
        bootstrap.recovered_fault,
        true,
    )?;
    let core = UiCore::remote(bootstrap.data_dir, remote);
    let auto_activate = bootstrap
        .auto_activate
        .as_deref()
        .and_then(crate::elevation::ElevationTarget::from_token);
    crate::desktop_client(core, auto_activate, bootstrap.activation_token)
}

/// Entrypoint for `--ui-unlock`. Sends the user's passphrase directly to the
/// waiting Host over its one-shot private pipe and exits once unlocked or closed.
pub(crate) fn start_unlock_client() -> Result<()> {
    let (bootstrap, stdin) = read_bootstrap_line::<UnlockBootstrap>()?;
    spawn_stdin_eof_watcher(stdin);
    spawn_parent_exit_watcher(bootstrap.host_pid);
    if let Ok((prefs, _)) =
        proxyfilter_core::PersistenceStore::new(&bootstrap.data_dir).load_preferences_with_warning()
    {
        crate::i18n::activate(prefs.language);
    }
    #[cfg(target_os = "linux")]
    {
        if !crate::ui::render_env::has_linux_display() {
            anyhow::bail!("{}", crate::i18n::cli::no_display());
        }
        crate::system::prepare_x11_scale_factor();
    }
    crate::desktop_unlock_remote(bootstrap)
}

/// Verify an encrypted-profile passphrase against the waiting Host listener.
pub(crate) fn unlock_over_bridge(bootstrap: &UnlockBootstrap, passphrase: &str) -> Result<()> {
    let req = UnlockRequest {
        token: bootstrap.token.clone(),
        passphrase: passphrase.to_owned(),
    };
    let encoded = serde_json::to_vec(&req)?;
    let raw = bridge_call(&bootstrap.endpoint, &encoded, Duration::from_secs(30))
        .map_err(|_| Problem::new(crate::i18n::problem::unclassified, "PF5201"))?;
    let reply: UnlockReply = serde_json::from_slice(&raw)?;
    if reply.ok {
        return Ok(());
    }
    let code = reply.code.as_deref().unwrap_or("PF1041");
    let text = reply.text.as_deref().unwrap_or("");
    Err(Problem::from_wire(code, text).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui_bridge::protocol::{endpoint_name, random_token, tokens_match};
    use crate::gui_bridge::transport::BridgeServer;
    use crate::web::api::{answer_json, PageState};

    #[test]
    fn remote_core_syncs_mirror_mutates_and_tracks_disconnect() {
        let dir = tempfile::tempdir().unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let cfg = AppConfig {
            active_engine: EngineMode::MixedInbound,
            mixed_listen_addr: addr.to_string(),
            ..AppConfig::default()
        };
        proxyfilter_core::PersistenceStore::new(dir.path())
            .save_config(&cfg)
            .unwrap();
        let core = UnifiedCore::boot(dir.path().to_owned()).unwrap();
        let page = Arc::new(PageState::new(false));
        let token = random_token();
        let endpoint = endpoint_name(dir.path(), "clitest");
        let server_core = Arc::clone(&core);
        let server_page = Arc::clone(&page);
        let server_token = token.clone();
        let server = BridgeServer::bind(
            &endpoint,
            Arc::new(move |raw| {
                let Ok(req) = serde_json::from_slice::<BridgeRequest>(raw) else {
                    return br#"{"error":{"code":"PF5203","text":"bad"}}"#.to_vec();
                };
                if !tokens_match(&server_token, &req.token) {
                    return br#"{"error":{"code":"PF5205","text":"auth"}}"#.to_vec();
                }
                match req.method.as_str() {
                    "__control_wait" => {
                        let reply = ControlWaitReply {
                            cmd: None,
                            visual_tray: true,
                            locale_tag: "en".into(),
                        };
                        serde_json::to_vec(&json!({ "ok": reply })).unwrap()
                    }
                    "__control_ack" | "__gui_intent" => br#"{"ok":null}"#.to_vec(),
                    method => answer_json(&server_core, &server_page, method, &req.params, true)
                        .map(String::into_bytes)
                        .unwrap_or_else(|| {
                            br#"{"error":{"code":"PF5211","text":"unknown"}}"#.to_vec()
                        }),
                }
            }),
        )
        .unwrap();
        let remote_ep = server.name();

        let remote = RemoteCore::connect(remote_ep, token, true, None, false).unwrap();
        let ui = UiCore::remote(dir.path().to_owned(), remote);
        assert!(ui.is_remote());
        assert!(ui.host_has_visual_tray());
        assert_eq!(ui.config.read().mixed_listen_addr, addr.to_string());

        // Apply a config change via try_submit and verify revision increments.
        let (rev, mut next_cfg) = ui.config_snapshot();
        next_cfg.auto_elevate = !next_cfg.auto_elevate;
        let expected_elevate = next_cfg.auto_elevate;
        let submit = ui
            .try_submit(AppCommand::Apply(Box::new(next_cfg)), rev)
            .unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let new_rev = rt.block_on(submit).unwrap();
        assert!(new_rev > rev);
        assert_eq!(ui.config.read().auto_elevate, expected_elevate);

        // Preferences + connection history + close_connections round-trip.
        let mut prefs = ui.preferences();
        prefs.language = proxyfilter_core::Language::En;
        ui.save_preferences(prefs).unwrap();
        assert_eq!(core.preferences().language, proxyfilter_core::Language::En);

        ui.telemetry.conn_history().set_recording(true);
        let deadline = Instant::now() + Duration::from_secs(3);
        while !core
            .telemetry
            .conn_history()
            .snapshot("", None, None, 10)
            .recording
        {
            assert!(Instant::now() < deadline, "recording did not propagate");
            std::thread::sleep(Duration::from_millis(25));
        }
        ui.telemetry.conn_history().clear();
        assert_eq!(ui.telemetry.close_connections(&[999_999]), 0);

        // Dropping the bridge server makes subsequent calls fail and mark disconnected.
        drop(server);
        if let UiCoreInner::Remote(r) = &ui.inner {
            assert!(r.rpc.call::<()>("clear_logs", Value::Null).is_err());
            assert!(r.rpc.is_disconnected());
        }
        core.shutdown().unwrap();
    }
}
