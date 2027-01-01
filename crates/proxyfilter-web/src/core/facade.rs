//! The core the window holds, answered by the server.

use super::rules::LiveRules;
use super::shared::{
    AppCommand, CommandState, DnsStatsWire, DraftView, ExitCheck, HostFacts, Layer, LookupState,
    Mirror, MirrorOptions, NodeIps, OwnIps, Place, PortStats, Reached, Resolved, StrictStatus,
    CONNECTIONS_SENT,
};
use super::task::Task;
use super::update::{self, Asset, Checked, Download, Fault, Transfer, UpdateRoute};
use crate::problem::Problem;
use crate::remote;
use crate::web::{settings::WebSettings, WebError, WebStatus};
use anyhow::{anyhow, Result};
use parking_lot::{RwLock, RwLockReadGuard};
use proxyfilter_core::telemetry::ConnectionHistoryRing;
use proxyfilter_core::{
    AppConfig, ConfigBundle, EngineMode, MemLogCategory, MemoryLogRing, MemoryLogSnapshot,
    Preferences, ProfileInfo, RoutingProfile, TelemetrySnapshot,
};
use proxyfilter_engine::{EngineDescriptor, EngineStatus, LoopGuard};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Weak};
use std::time::Duration;
use web_time::Instant;

pub(super) static HOST: LazyLock<RwLock<HostFacts>> = LazyLock::new(Default::default);

/// Read-only committed profile, as on the desktop.
#[derive(Clone)]
pub struct ConfigView(Arc<RwLock<AppConfig>>);

impl ConfigView {
    pub fn read(&self) -> RwLockReadGuard<'_, AppConfig> {
        self.0.read()
    }
}

/// The server's memory log, copied here.
pub struct MemLogs(MemoryLogRing);

impl MemLogs {
    pub fn snapshot_upto(
        &self,
        query: &str,
        category: Option<MemLogCategory>,
        limit: usize,
        upto: Option<u64>,
    ) -> MemoryLogSnapshot {
        self.0.snapshot_upto(query, category, limit, upto)
    }

    pub fn version(&self) -> (u64, u64, usize) {
        self.0.version()
    }

    pub fn clear(&self) {
        self.0.clear();
        let _ = remote::call::<()>("clear_memory_logs", Value::Null);
    }
}

pub struct Telemetry {
    seen: RwLock<TelemetrySnapshot>,
    logs: MemLogs,
    conn_history: Arc<ConnectionHistoryRing>,
}

impl Telemetry {
    pub fn snapshot(&self, connections: usize) -> TelemetrySnapshot {
        let mut snapshot = self.seen.read().clone();
        snapshot.recent_connections.truncate(connections);
        snapshot
    }

    pub fn mem_logs(&self) -> &MemLogs {
        &self.logs
    }

    pub fn conn_history(&self) -> &Arc<ConnectionHistoryRing> {
        &self.conn_history
    }

    /// Ask the server to disconnect these live flows; returns how many it did.
    pub fn close_connections(&self, ids: &[u64]) -> usize {
        remote::call("close_connections", json!([ids])).unwrap_or(0)
    }

    /// The server does not expose remote process flow termination yet.
    pub fn close_process_connections(&self, _pid: u32) -> usize {
        0
    }
}

pub(crate) struct Journal(Arc<RwLock<Mirror>>);

impl Journal {
    /// Both of the server's logs; the next look brings the memory log here.
    pub(crate) fn report(&self, problem: Problem) {
        self.report_as(problem, problem.text());
    }

    pub(crate) fn report_as(&self, problem: Problem, message: &str) {
        let code = problem.code();
        remote::then::<()>("record_journal", json!([code]), |_| {});
        let entry = json!([code, message]);
        remote::then::<()>("push_memory_log", entry, |_| {});
    }

    pub(crate) fn available(&self) -> bool {
        self.0.read().journal_available
    }
}

/// Outcome of `switch_profile`.
pub struct SwitchReport {
    pub backup_name: Option<String>,
}

pub struct UnifiedCore {
    pub data_dir: PathBuf,
    pub config: ConfigView,
    pub rule_engine: LiveRules,
    pub telemetry: Arc<Telemetry>,
    pub loop_guard: Arc<LoopGuard>,
    seen: Arc<RwLock<Mirror>>,
    drafts: Arc<parking_lot::Mutex<Drafts>>,
    journal: Journal,
    /// The revision of the profile held in `config`.
    held: AtomicU64,
    /// Log buffer version `(total_recorded, auto_clear_count, used_bytes)` mirrored here.
    held_logs: parking_lot::Mutex<Option<(u64, u64, usize)>>,
    /// Newest log sequence number currently mirrored locally for incremental deltas.
    held_log_seq: AtomicU64,
    /// Counts looks taken, so that a slow one cannot undo a newer one.
    looks: AtomicU64,
    /// Profiles preloaded with the initial startup mirror, consumed once by `ProfilesCache`.
    initial_profiles: parking_lot::Mutex<Option<Vec<ProfileInfo>>>,
    /// Wakes the unified poll loop immediately when switching to live views or regaining focus.
    poll_signal: Arc<tokio::sync::Notify>,
    engines: Vec<EngineDescriptor>,
    me: Weak<UnifiedCore>,
}

fn mirror_dns_stats(stats: Option<&DnsStatsWire>) {
    proxyfilter_engine::dns::mirror(stats.map(|s| proxyfilter_engine::dns::DnsStats {
        queries: s.queries,
        fake_answers: s.fake_answers,
        forwarded: s.forwarded,
        upstream_errors: s.upstream_errors,
        fail_closed: s.fail_closed,
        pool: proxyfilter_engine::dns::PoolStats {
            mappings: s.pool_mappings,
            capacity: s.pool_capacity,
        },
    }));
}

/// The hops the chain editor last asked about. They need not be saved, so no
/// look at the server carries them.
#[derive(Default)]
struct Drafts {
    hops: Vec<String>,
    view: DraftView,
    asked: Option<Instant>,
    waiting: bool,
}

fn ask<T: DeserializeOwned>(method: &str, params: Value) -> Result<T> {
    remote::call(method, params)
}

/// Live counters for one port-forwarding entry come from the same `PortStats` mirror shape.
impl UnifiedCore {
    /// The first look; fetches the startup bundle in the same round-trip so
    /// boot avoids a waterfall of synchronous XHRs.
    pub(crate) fn connect() -> Result<Arc<Self>> {
        let opts = MirrorOptions {
            connections: Some(0),
            logs_since: None,
            want_host: Some(true),
            want_startup: Some(true),
        };
        let mut first: Mirror = ask("mirror", json!([u64::MAX, Value::Null, opts]))?;
        let text = first.config.take().ok_or_else(|| anyhow!("profile"))?;
        let config: AppConfig = serde_json::from_str(&text)?;
        let logs = MemoryLogRing::default();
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
        mirror_dns_stats(first.dns_stats.as_ref());
        let host = first.host.take().unwrap_or_default();
        let data_dir = host.data_dir.clone();
        *HOST.write() = host;
        let (engines, initial_profiles) = if let Some(startup) = first.startup.take() {
            proxyfilter_engine::seed_host_compat(startup.host_compat);
            super::seed_ui_file("ui_prefs.toml", startup.ui_prefs);
            super::seed_ui_file("profile_order.json", startup.profile_order);
            crate::system::seed_autostart(startup.autostart);
            crate::service::seed_status(&startup.service_status);
            (startup.engines, Some(startup.profiles))
        } else {
            (ask("engines", Value::Null)?, None)
        };
        let rule_engine = LiveRules::new(&config);
        *rule_engine.hits.write() = (first.hits.clone(), first.default_hits);
        let telemetry = Arc::new(Telemetry {
            seen: RwLock::new(first.telemetry.clone()),
            logs: MemLogs(logs),
            conn_history: Arc::new(ConnectionHistoryRing::default()),
        });
        let held = AtomicU64::new(first.revision);
        let seen = Arc::new(RwLock::new(first));
        Ok(Arc::new_cyclic(|me| Self {
            data_dir,
            config: ConfigView(Arc::new(RwLock::new(config))),
            rule_engine,
            telemetry,
            loop_guard,
            journal: Journal(seen.clone()),
            seen,
            drafts: Arc::default(),
            held,
            held_logs: parking_lot::Mutex::new(Some(held_logs)),
            held_log_seq,
            looks: AtomicU64::new(0),
            initial_profiles: parking_lot::Mutex::new(initial_profiles),
            poll_signal: Arc::new(tokio::sync::Notify::new()),
            engines,
            me: me.clone(),
        }))
    }

    /// The server is already running; there is nothing to unlock from here.
    pub(crate) fn boot_desktop_with_passphrase(_: PathBuf, _: Option<&str>) -> Result<Arc<Self>> {
        Self::connect()
    }

    fn publish(&self, mut next: Mirror) {
        if let Some(text) = next.config.take() {
            let Ok(config) = serde_json::from_str::<AppConfig>(&text) else {
                return;
            };
            // Someone is reading the profile right now: take it next time.
            let Some(mut held) = self.config.0.try_write() else {
                return;
            };
            self.rule_engine.publish(&config);
            *held = config;
            self.held.store(next.revision, Ordering::Release);
        }
        if let Some(host) = next.host.take() {
            *HOST.write() = host;
        }
        *self.rule_engine.hits.write() = (std::mem::take(&mut next.hits), next.default_hits);
        *self.telemetry.seen.write() = next.telemetry.clone();
        if let Some(logs) = next.logs.take() {
            let version = (logs.total_recorded, logs.auto_clear_count, logs.used_bytes);
            self.telemetry.logs.0.mirror(logs);
            self.held_log_seq
                .store(self.telemetry.logs.0.latest_seq(), Ordering::Release);
            *self.held_logs.lock() = Some(version);
        } else if let Some(delta) = next.log_delta.take() {
            let version = (
                delta.total_recorded,
                delta.auto_clear_count,
                delta.used_bytes,
            );
            self.telemetry.logs.0.apply_delta(delta, 2000);
            self.held_log_seq
                .store(self.telemetry.logs.0.latest_seq(), Ordering::Release);
            *self.held_logs.lock() = Some(version);
        }
        mirror_dns_stats(next.dns_stats.as_ref());
        self.loop_guard.mirror(next.loop_diagnostics);
        *self.seen.write() = next;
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

    /// Ask the unified poll loop to fetch immediately (e.g. tab switch or focus).
    pub(crate) fn request_poll(&self) {
        self.poll_signal.notify_one();
    }

    /// Shared notifier waited on by the unified poll loop in `lib.rs`.
    pub(crate) fn poll_signal(&self) -> Arc<tokio::sync::Notify> {
        self.poll_signal.clone()
    }

    /// Look again now, after a change that callers read synchronously right after.
    pub(crate) fn refresh(&self) {
        self.looks.fetch_add(1, Ordering::AcqRel);
        if let Ok(next) = ask("mirror", self.mirror_params(false, false)) {
            self.publish(next);
        }
    }

    /// Async refresh used by non-blocking command completions.
    pub(crate) async fn refresh_async(self: &Arc<Self>, want_connections: bool) {
        let asked = self.looks.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        if let Ok(next) =
            remote::later::<Mirror>("mirror", self.mirror_params(want_connections, false)).await
        {
            if asked == self.looks.load(Ordering::Acquire) {
                self.publish(next);
            }
        }
    }

    /// The timer's look, which does not hold the page up.
    pub(crate) fn poll_with(
        self: &Arc<Self>,
        want_connections: bool,
        after: impl FnOnce() + 'static,
    ) {
        let asked = self.looks.load(Ordering::Acquire);
        let core = self.clone();
        remote::then::<Mirror>(
            "mirror",
            self.mirror_params(want_connections, false),
            move |answer| {
                if let Ok(next) = answer {
                    if asked == core.looks.load(Ordering::Acquire) {
                        core.publish(next);
                    }
                }
                after();
            },
        );
    }

    /// Make a change, then look at what it did.
    fn change<T: DeserializeOwned>(&self, method: &str, params: Value) -> Result<T> {
        let result = remote::call(method, params);
        self.refresh();
        result
    }

    /// Make a change and trigger an asynchronous poll instead of a second blocking XHR.
    fn change_then_poll<T: DeserializeOwned>(&self, method: &str, params: Value) -> Result<T> {
        let result = remote::call(method, params);
        self.request_poll();
        result
    }

    pub(crate) fn take_initial_profiles(&self) -> Option<Vec<ProfileInfo>> {
        self.initial_profiles.lock().take()
    }

    pub(crate) fn list_profiles_async(
        &self,
    ) -> impl Future<Output = Result<Vec<ProfileInfo>>> + Send + 'static {
        remote::later("list_profiles", Value::Null)
    }

    pub(crate) fn journal(&self) -> &Journal {
        &self.journal
    }

    pub fn config_revision(&self) -> u64 {
        self.held.load(Ordering::Acquire)
    }

    pub fn config_snapshot(&self) -> (u64, AppConfig) {
        (self.config_revision(), self.config.read().clone())
    }

    pub fn engine_status(&self) -> EngineStatus {
        self.seen.read().engine_status.clone()
    }

    pub(crate) fn display_status(&self) -> EngineStatus {
        self.seen.read().display_status.clone()
    }

    pub fn command_state(&self) -> CommandState {
        self.seen.read().command_state
    }

    pub(crate) fn main_address(&self, _: &AppConfig) -> String {
        self.seen.read().main_address.clone()
    }

    pub(crate) fn main_listener_running(&self) -> bool {
        self.seen.read().main_listener_running
    }

    pub fn active_profile(&self) -> Option<String> {
        self.seen.read().active_profile.clone()
    }

    pub(crate) fn system_port_id(&self) -> Option<String> {
        self.seen.read().system_port.clone()
    }

    pub fn is_os_system_proxy_applied(&self) -> bool {
        self.seen.read().system_proxy_applied
    }

    pub(crate) fn running_ports(&self) -> usize {
        self.seen.read().running_ports
    }

    pub(crate) fn port_stats(&self, id: &str) -> PortStats {
        self.seen
            .read()
            .port_stats
            .get(id)
            .cloned()
            .unwrap_or_default()
    }

    pub(crate) fn forward_stats(&self, id: &str) -> PortStats {
        self.seen
            .read()
            .forward_stats
            .get(id)
            .copied()
            .unwrap_or_default()
    }

    pub(crate) fn strict_status(&self) -> StrictStatus {
        self.seen.read().strict.clone()
    }

    pub fn has_recovery_notice(&self) -> bool {
        self.seen.read().recovery_notice
    }

    pub fn diagnostic(&self) -> Option<String> {
        self.seen.read().diagnostic.clone()
    }

    pub fn is_encrypted(&self) -> bool {
        self.seen.read().encrypted
    }

    pub fn preferences(&self) -> Preferences {
        self.seen.read().preferences
    }

    pub fn engine_descriptors(&self) -> Vec<EngineDescriptor> {
        self.engines.clone()
    }

    pub fn any_probe_running(&self) -> bool {
        self.seen.read().probe_running
    }

    pub fn probe_status(&self, id: &str) -> Option<String> {
        self.seen.read().probe_status.get(id).cloned()
    }

    pub fn udp_probe_state(&self, id: &str) -> Option<crate::core::shared::UdpProbeState> {
        self.seen.read().udp_probe.get(id).copied()
    }

    pub fn node_server_ips(&self, id: &str) -> (Option<Ipv4Addr>, Option<Ipv6Addr>) {
        self.seen
            .read()
            .node_server_ips
            .get(id)
            .copied()
            .unwrap_or_default()
    }

    pub(crate) fn node_ips(&self, id: &str) -> NodeIps {
        self.seen
            .read()
            .node_ips
            .get(id)
            .copied()
            .unwrap_or_default()
    }

    pub(crate) fn node_ip_problem(&self, id: &str) -> Option<Problem> {
        self.seen.read().node_ip_problems.get(id).cloned()
    }

    /// The place the server has already answered with, if any.
    pub(crate) fn known_place(&self, ip: IpAddr) -> Option<Place> {
        match self.ip_place(ip) {
            Place::Pending => None,
            place => Some(place),
        }
    }

    pub(crate) fn ip_place(&self, ip: IpAddr) -> Place {
        if let Some(place) = self.seen.read().places.get(&ip) {
            return place.clone();
        }
        let drafts = self.drafts.lock();
        drafts
            .view
            .places
            .iter()
            .find(|(address, _)| *address == ip)
            .map_or(Place::Pending, |(_, place)| place.clone())
    }

    /// The last answer about `hops`, asking again about once a second.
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
            let kept = self.drafts.clone();
            let hops = hops.to_vec();
            remote::then::<DraftView>("draft_view", json!([hops]), move |answer| {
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

    /// A change to the drafted hops' tests, then a fresh answer about them.
    fn change_draft(&self, hops: &[String], method: &str, params: Value) -> Result<()> {
        let result = self.change(method, params);
        let view = ask::<DraftView>("draft_view", json!([hops]));
        let mut drafts = self.drafts.lock();
        drafts.hops = hops.to_vec();
        drafts.view = view.unwrap_or_default();
        drafts.asked = Some(Instant::now());
        result
    }

    pub(crate) fn trial_chain(&self, hops: &[String], only: Option<usize>) -> Result<()> {
        self.change_draft(hops, "trial_chain", json!([hops, only]))
    }

    pub(crate) fn chain_trial(&self, hops: &[String]) -> Vec<Layer> {
        let mut layers = self.draft(hops).layers;
        // One entry per hop: the editor draws its cards from this list.
        layers.resize(hops.len(), Layer::Untested);
        layers
    }

    pub(crate) fn refresh_draft_exit(&self, hops: &[String]) -> Result<()> {
        self.change_draft(hops, "refresh_draft_exit", json!([hops]))
    }

    pub(crate) fn draft_exit(&self, hops: &[String]) -> (NodeIps, Option<Problem>) {
        let view = self.draft(hops);
        (view.exit, view.problem)
    }

    pub(crate) fn relocate_servers(&self, ids: &[String]) -> Result<()> {
        self.change_then_poll("relocate_servers", json!([ids]))
    }

    pub(crate) fn own_ips(&self) -> OwnIps {
        self.seen.read().own_ips.clone()
    }

    pub(crate) fn ip_lookup(&self) -> LookupState {
        self.seen.read().ip_lookup.clone()
    }

    pub(crate) fn exit_ip(&self) -> Option<ExitCheck> {
        self.seen.read().exit_check.clone()
    }

    pub(crate) fn web_settings(&self) -> WebSettings {
        self.seen.read().web_settings.clone()
    }

    pub(crate) fn web_status(&self) -> WebStatus {
        self.seen.read().web_status.clone()
    }

    pub(crate) fn set_web_password(
        self: &Arc<Self>,
        current: Option<String>,
        new: String,
    ) -> Result<WebStatus, WebError> {
        let params = json!([current.unwrap_or_default(), new]);
        self.change::<Result<WebStatus, WebError>>("set_web_password", params)
            .unwrap_or_else(|error| Err(WebError::Start(error.to_string())))
    }

    pub(crate) fn save_web_settings(
        self: &Arc<Self>,
        settings: WebSettings,
    ) -> Result<WebStatus, WebError> {
        self.change::<Result<WebStatus, WebError>>("save_web_settings", json!([settings]))
            .unwrap_or_else(|error| Err(WebError::Start(error.to_string())))
    }

    pub fn try_submit(
        &self,
        command: AppCommand,
        expected_config_revision: u64,
    ) -> Result<impl Future<Output = Result<u64>> + Send + 'static> {
        let state = command.state();
        let params = match command {
            AppCommand::Apply(config) => json!([
                "apply",
                expected_config_revision,
                serde_json::to_string(&config)?
            ]),
            AppCommand::Switch(mode) => json!(["switch", expected_config_revision, mode]),
            AppCommand::Start => json!(["start", expected_config_revision]),
            AppCommand::Stop => json!(["stop", expected_config_revision]),
        };
        self.seen.write().command_state = state;
        let answer = remote::later::<u64>("submit", params);
        let me = self.me.clone();
        Ok(async move {
            let answer = answer.await;
            if let Some(core) = me.upgrade() {
                core.refresh_async(false).await;
            }
            answer
        })
    }

    pub fn start_engine(&self) -> Result<()> {
        self.change("start_engine", Value::Null)
    }

    pub fn switch_engine(&self, mode: EngineMode) -> Result<()> {
        self.change("switch_engine", json!([mode]))
    }

    pub(crate) fn set_strict(&self, on: bool) -> Result<()> {
        self.change("set_strict", json!([on]))
    }

    pub(crate) fn select_system_proxy(
        &self,
        id: Option<String>,
        enabled: bool,
        expected: u64,
    ) -> Result<()> {
        self.change("select_system_proxy", json!([id, enabled, expected]))
    }

    pub fn save_preferences(&self, preferences: Preferences) -> Result<()> {
        self.change("save_preferences", json!([preferences]))
    }

    pub fn clear_logs(&self) -> Result<()> {
        self.change_then_poll("clear_logs", Value::Null)
    }

    pub fn dismiss_recovery_notice(&self) {
        let _ = self.change_then_poll::<()>("dismiss_recovery_notice", Value::Null);
    }

    pub fn read_profile_toml(&self, id: Option<&str>) -> Result<String> {
        ask("read_profile_toml", json!([id]))
    }

    pub fn list_profiles(&self) -> Result<Vec<ProfileInfo>> {
        ask("list_profiles", Value::Null)
    }

    pub fn switch_profile(&self, id: &str) -> Result<SwitchReport> {
        let backup_name = self.change("switch_profile", json!([id]))?;
        Ok(SwitchReport { backup_name })
    }

    pub fn rename_profile(&self, id: &str, name: &str) -> Result<()> {
        self.change("rename_profile", json!([id, name]))
    }

    pub fn duplicate_profile(&self, id: &str, name: &str) -> Result<String> {
        self.change("duplicate_profile", json!([id, name]))
    }

    pub fn delete_profile(&self, id: &str) -> Result<()> {
        self.change("delete_profile", json!([id]))
    }

    pub fn save_profile_as(&self, name: &str) -> Result<String> {
        self.change("save_profile_as", json!([name]))
    }

    pub fn save_profile_toml(&self, id: &str, raw: &str) -> Result<RoutingProfile> {
        self.change("save_profile_toml", json!([id, raw]))
    }

    pub fn apply_profile_toml(&self, raw: &str) -> Result<RoutingProfile> {
        self.change("apply_profile_toml", json!([raw]))
    }

    pub fn create_profile_from_toml(
        &self,
        raw: &str,
        name_hint: &str,
    ) -> Result<(String, RoutingProfile)> {
        self.change("create_profile_from_toml", json!([raw, name_hint]))
    }

    pub fn import_profile(&self, name: &str, profile: RoutingProfile) -> Result<String> {
        self.change("import_profile", json!([name, profile]))
    }

    pub fn import_bundle(&self, bundle: ConfigBundle) -> Result<()> {
        let text = proxyfilter_core::encode_bundle(&bundle)?;
        self.change("import_bundle", json!([text]))
    }

    pub fn export_bundle(&self, ui_prefs: String) -> Result<String> {
        ask("export_bundle", json!([ui_prefs]))
    }

    pub fn enable_encryption(&self, passphrase: &str) -> Result<()> {
        self.change("enable_encryption", json!([passphrase]))
    }

    pub fn disable_encryption(&self, current_passphrase: &str) -> Result<()> {
        self.change("disable_encryption", json!([current_passphrase]))
    }

    pub fn change_passphrase(&self, current: &str, new: &str) -> Result<()> {
        self.change("change_passphrase", json!([current, new]))
    }

    pub fn probe_all_nodes(&self, ids: &[String]) -> Result<usize> {
        self.change_then_poll("probe_all_nodes", json!([ids]))
    }

    pub fn probe_nodes_udp(&self, ids: &[String]) -> Result<usize> {
        self.change_then_poll("probe_nodes_udp", json!([ids]))
    }

    pub(crate) fn refresh_node_ips(&self, ids: &[String]) -> Result<usize> {
        self.change_then_poll("refresh_node_ips", json!([ids]))
    }

    pub(crate) fn refresh_own_ips(&self) -> Result<()> {
        self.change_then_poll("refresh_own_ips", Value::Null)
    }

    pub(crate) fn lookup_ip(&self, raw: &str) -> Result<()> {
        self.change_then_poll("lookup_ip", json!([raw]))
    }

    pub(crate) fn check_exit_ip(&self) -> Result<()> {
        self.change_then_poll("check_exit_ip", Value::Null)
    }

    pub(crate) fn resolve_host(&self, host: String) -> Result<Task<Result<Resolved, Problem>>> {
        let answer = remote::later("resolve_host", json!([host]));
        Ok(Task::new(async move { flatten(answer.await) }))
    }

    pub(crate) fn check_port(
        &self,
        host: String,
        port: u16,
    ) -> Result<Task<Result<Reached, Problem>>> {
        let answer = remote::later("check_port", json!([host, port]));
        Ok(Task::new(async move { flatten(answer.await) }))
    }

    pub(crate) fn check_release(&self, proxy: String) -> Task<Checked> {
        let answer =
            remote::later::<std::result::Result<_, String>>("check_release", json!([proxy]));
        Task::new(async move {
            match answer.await {
                Ok(found) => found.map_err(|code| update::fault(&code)),
                Err(_) => Err(Fault::Network),
            }
        })
    }

    /// The server downloads what it offered; the asset named here is not sent.
    pub(crate) fn download_release(
        &self,
        proxy: String,
        _: Asset,
        preferred: Option<UpdateRoute>,
        transfer: Arc<Transfer>,
    ) -> Task<std::result::Result<(Download, UpdateRoute), Fault>> {
        update::download(proxy, preferred, transfer)
    }

    pub(crate) fn kept_release(&self, _: Asset) -> Task<Option<Download>> {
        let answer = remote::later::<bool>("kept_release", json!([]));
        Task::new(async move { matches!(answer.await, Ok(true)).then_some(Download) })
    }

    pub(crate) fn install_release(
        &self,
        _: Download,
        engine_running: Option<bool>,
    ) -> Task<std::result::Result<(), Fault>> {
        let answer = remote::later::<std::result::Result<(), String>>(
            "install_release",
            json!([engine_running.unwrap_or(false)]),
        );
        Task::new(async move {
            match answer.await {
                Ok(installed) => installed.map_err(|code| update::fault(&code)),
                Err(_) => Err(Fault::Install),
            }
        })
    }

    pub(crate) fn start_elevation(&self, target: &str) -> Task<Result<u64>> {
        let answer = remote::later::<u64>("start_elevation", json!([target]));
        Task::new(async move { answer.await })
    }

    pub(crate) fn poll_elevation(&self) -> Task<Result<Value>> {
        let answer = remote::later::<Value>("poll_elevation", Value::Null);
        Task::new(async move { answer.await })
    }
}

/// A failed call reads like a failed check.
fn flatten<T>(answer: Result<std::result::Result<T, Problem>>) -> std::result::Result<T, Problem> {
    answer.unwrap_or_else(|error| Err(Problem::from_error(&error)))
}
