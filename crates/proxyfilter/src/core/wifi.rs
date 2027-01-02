//! Application-layer Wi-Fi controller: persistence, scheduling and commands.
//!
//! The engine owns the platform call; this module owns *when* it happens.
//! Queries and actions run on bounded background threads, never on the UI
//! thread. A single generation counter invalidates both polls and actions on
//! disable, while separate poll/action gates prevent overlapping work. Late
//! results are dropped and never update state or trigger a reconnect.
//!
//! `ActionOutcome::Accepted` only means the OS accepted the association
//! request; this module records it as pending and requires a subsequent
//! snapshot showing the target SSID before treating it as connected.

pub use super::shared::{ConnectivityState, WifiStatus};
mod planner;
mod store;

use planner::plan_reconnects;
#[cfg(test)]
use proxyfilter_engine::wifi::SavedNetwork;
pub use store::{SaveError, WifiConfig};

use crate::core::net_check::{parse_host_port, probe_tcp_blocking};
use parking_lot::Mutex;
pub use proxyfilter_engine::wifi::ActionOutcome;
use proxyfilter_engine::wifi::{
    disconnect, reconnect, snapshot, AdapterState, UnavailableReason, WifiBackend, WifiSnapshot,
};
use proxyfilter_engine::LoopGuard;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Direct TCP reachability probe injected into [`WifiController`] so tests
/// never touch the network.
pub trait ConnectivityProbe: Send + Sync {
    fn probe(&self, target: &str) -> Result<u32, ()>;
}

struct NetCheckProbe {
    guard: Arc<LoopGuard>,
}

impl ConnectivityProbe for NetCheckProbe {
    fn probe(&self, target: &str) -> Result<u32, ()> {
        probe_tcp_blocking(target, &self.guard)
    }
}

#[derive(Default)]
struct StatusExtra {
    last_outcome: Option<ActionOutcome>,
    last_error: Option<UnavailableReason>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActionKind {
    Connect,
    Disconnect,
    AutoReconnect,
}

#[derive(Default)]
struct ActionState {
    /// Pending requests, keyed by adapter: (target, kind, generation, started).
    /// An in-flight action stays pending after acceptance until a later
    /// snapshot confirms the requested state, or the confirmation times out.
    pending: HashMap<String, (String, ActionKind, u64, Instant)>,
}

struct Inner {
    store: store::WifiStore,
    config_write: Mutex<()>,
    config: Mutex<WifiConfig>,
    snapshot: Mutex<WifiSnapshot>,
    /// Per-adapter cooldown after a failed association, monotonic instant.
    excluded: Mutex<HashMap<(String, String), (Instant, Duration)>>,
    paused: Mutex<std::collections::HashSet<String>>,
    status: Mutex<StatusExtra>,
    actions: Mutex<ActionState>,
    last_poll: Mutex<Option<Instant>>,
    first_entry_pending: AtomicBool,
    poll_in_flight: AtomicBool,
    probe_in_flight: AtomicBool,
    connectivity: Mutex<ConnectivityState>,
    consecutive_failures: AtomicU8,
    action_threads: AtomicU64,
    generation: AtomicU64,
    backend: Arc<dyn WifiBackend>,
    probe: Arc<dyn ConnectivityProbe>,
}

impl Inner {
    const MAX_ACTION_THREADS: u64 = 16;
    /// Failed networks are skipped for 60 s; repeated failures double that
    /// delay up to 15 minutes so a broken profile cannot spin. A failed
    /// association keeps its cooldown even when the network stays visible.
    const RETRY_BACKOFF: Duration = Duration::from_secs(60);

    fn is_enabled(&self) -> bool {
        self.config.lock().enabled
    }

    fn gen(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    fn invalidated(&self, gen: u64) -> bool {
        gen != self.gen()
    }

    fn clear_checking(&self) {
        let mut state = self.connectivity.lock();
        if !self.probe_in_flight.load(Ordering::Acquire) && *state == ConnectivityState::Checking {
            *state = ConnectivityState::Idle;
        }
    }

    fn invalidate(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.actions.lock().pending.clear();
        self.clear_checking();
    }

    fn note_outcome(&self, outcome: ActionOutcome) {
        let mut extra = self.status.lock();
        match outcome {
            ActionOutcome::Failed(reason) => {
                extra.last_error = Some(reason);
                extra.last_outcome = None;
            }
            other => {
                extra.last_outcome = Some(other);
                extra.last_error = None;
            }
        }
    }

    /// Track one requested action. A request is pending until a later snapshot
    /// confirms the target state; it never becomes "connected" on submission.
    /// Only automatic reconnects require `enabled`; manual actions always run.
    fn begin_action(&self, adapter: String, target: String, kind: ActionKind, gen: u64) -> bool {
        if self.invalidated(gen) || (kind == ActionKind::AutoReconnect && !self.is_enabled()) {
            return false;
        }
        let mut actions = self.actions.lock();
        if actions.pending.contains_key(&adapter) || self.invalidated(gen) {
            return false;
        }
        if self.action_threads.load(Ordering::Acquire) >= Self::MAX_ACTION_THREADS {
            drop(actions);
            self.note_outcome(ActionOutcome::Failed(UnavailableReason::Timeout));
            return false;
        }
        actions
            .pending
            .insert(adapter, (target, kind, gen, Instant::now()));
        self.action_threads.fetch_add(1, Ordering::AcqRel);
        true
    }

    fn finish_action(&self, adapter: &str, gen: u64, outcome: ActionOutcome) {
        let _ = self
            .action_threads
            .try_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                count.checked_sub(1)
            });
        if self.invalidated(gen) {
            return;
        }
        let mut actions = self.actions.lock();
        if actions.pending.get(adapter).map(|entry| entry.2) != Some(gen) {
            return;
        }
        match outcome {
            ActionOutcome::Failed(_) | ActionOutcome::NoOp => {
                let entry = actions.pending.remove(adapter);
                drop(actions);
                if let Some((id, kind, _, _)) = entry {
                    if matches!(outcome, ActionOutcome::Failed(_)) && kind != ActionKind::Disconnect
                    {
                        self.note_failure(adapter, &id);
                    }
                }
                self.note_outcome(outcome);
            }
            ActionOutcome::Accepted => {
                // The OS accepted the request but association is not proven yet.
                // Clear `last_poll` so the next 1 s tick queries a fresh snapshot
                // right away instead of making the user wait for a 30 s interval.
                drop(actions);
                *self.last_poll.lock() = None;
                self.note_outcome(ActionOutcome::Accepted);
            }
        }
    }

    /// Resolve pending actions against a fresh snapshot. A successful OS
    /// submission is not treated as a successful connection: only a concrete
    /// matching adapter state clears a pending request as a success.
    fn resolve_pending(&self, snap: &WifiSnapshot) {
        let now = Instant::now();
        let mut expired = Vec::new();
        let mut confirmed = Vec::new();
        self.actions
            .lock()
            .pending
            .retain(|adapter, (target, kind, gen, started)| {
                if self.invalidated(*gen) {
                    return false;
                }
                let current = snap.adapters.iter().find(|a| a.id == *adapter);
                let reached = current.is_some_and(|a| match kind {
                    ActionKind::Disconnect => a.state == AdapterState::Disconnected,
                    _ => {
                        a.state == AdapterState::Connected
                            && (a.connected_ssid.as_ref().is_some_and(|ssid| {
                                a.networks.iter().any(|n| {
                                    n.id == *target
                                        && (n.ssid == *ssid
                                            || n.id == *ssid
                                            || n.ssid.eq_ignore_ascii_case(ssid)
                                            || n.id.eq_ignore_ascii_case(ssid))
                                })
                            }) || (a.scan_restricted.is_some() && a.connected_ssid.is_none()))
                    }
                });
                if reached {
                    confirmed.push((adapter.clone(), target.clone()));
                    return false;
                }
                if now.saturating_duration_since(*started) >= Duration::from_secs(30) {
                    expired.push((adapter.clone(), target.clone()));
                    return false;
                }
                true
            });
        for pair in confirmed {
            self.excluded.lock().remove(&pair);
            self.note_outcome(ActionOutcome::Accepted);
        }
        for (adapter, id) in expired {
            if !id.is_empty() {
                self.note_failure(&adapter, &id);
            }
            self.note_outcome(ActionOutcome::Failed(UnavailableReason::Timeout));
        }
    }

    fn note_failure(&self, adapter: &str, id: &str) {
        let mut excluded = self.excluded.lock();
        let key = (adapter.to_owned(), id.to_owned());
        let delay = excluded
            .get(&key)
            .map(|(_, delay)| (*delay * 2).min(Duration::from_secs(900)))
            .unwrap_or(Self::RETRY_BACKOFF);
        excluded.insert(key, (Instant::now() + delay, delay));
    }
}

/// Cheap clone handle safe to pass to the UI and to workers.
#[derive(Clone)]
pub struct WifiController {
    inner: Arc<Inner>,
}

impl WifiController {
    /// Load persisted choices (disabled by default) and the real backend.
    pub fn new(data_dir: &Path, loop_guard: Arc<LoopGuard>) -> Self {
        Self::with_backend_and_probe(
            data_dir,
            proxyfilter_engine::wifi::backend(),
            Arc::new(NetCheckProbe { guard: loop_guard }),
        )
    }

    fn with_backend_and_probe(
        data_dir: &Path,
        backend: Arc<dyn WifiBackend>,
        probe: Arc<dyn ConnectivityProbe>,
    ) -> Self {
        let store = store::WifiStore::new(data_dir);
        let config = store.load();
        Self {
            inner: Arc::new(Inner {
                store,
                config_write: Mutex::new(()),
                config: Mutex::new(config),
                snapshot: Mutex::new(WifiSnapshot::default()),
                excluded: Mutex::new(HashMap::new()),
                paused: Mutex::default(),
                status: Mutex::new(StatusExtra::default()),
                actions: Mutex::new(ActionState::default()),
                last_poll: Mutex::new(None),
                first_entry_pending: AtomicBool::new(true),
                poll_in_flight: AtomicBool::new(false),
                probe_in_flight: AtomicBool::new(false),
                connectivity: Mutex::new(ConnectivityState::Idle),
                consecutive_failures: AtomicU8::new(0),
                action_threads: AtomicU64::new(0),
                generation: AtomicU64::new(0),
                backend,
                probe,
            }),
        }
    }

    /// Current status for the view. Non-blocking: short locks only.
    pub fn status(&self) -> WifiStatus {
        let cfg = self.inner.config.lock();
        let extra = self.inner.status.lock();
        let pending_map = &self.inner.actions.lock().pending;
        let pending_targets: HashMap<String, Option<String>> = pending_map
            .iter()
            .map(|(adapter, (target, kind, _, _))| {
                let net = match kind {
                    ActionKind::Disconnect => None,
                    _ => Some(target.clone()),
                };
                (adapter.clone(), net)
            })
            .collect();
        WifiStatus {
            enabled: cfg.enabled,
            poll_secs: cfg.poll_secs,
            check_connectivity: cfg.check_connectivity,
            check_target: cfg.check_target.clone(),
            connectivity: *self.inner.connectivity.lock(),
            pending: self.inner.poll_in_flight.load(Ordering::Acquire)
                || !pending_targets.is_empty(),
            pending_targets,
            last_outcome: extra.last_outcome,
            last_error: extra.last_error,
            capabilities: self.inner.backend.capabilities(),
        }
    }

    /// Last observation snapshot, ready to render without any OS call.
    pub fn snapshot(&self) -> WifiSnapshot {
        self.inner.snapshot.lock().clone()
    }

    /// Copy of the persisted choices, for rendering priority order.
    pub fn config(&self) -> WifiConfig {
        self.inner.config.lock().clone()
    }

    /// Persist a full config. `false` means the caller must show a failure; the
    /// in-memory config is only updated after the atomic write succeeds.
    fn persist(&self, cfg: &WifiConfig) -> Result<(), SaveError> {
        self.inner.store.save(cfg)?;
        *self.inner.config.lock() = cfg.clone();
        Ok(())
    }

    /// Enable or disable the monitor. Disabling invalidates all in-flight work
    /// and stops future reconnects; saved networks and OS policy are untouched.
    pub fn set_enabled(&self, enabled: bool) -> Result<(), SaveError> {
        let _write = self.inner.config_write.lock();
        let mut cfg = self.inner.config.lock().clone();
        cfg.enabled = enabled;
        self.persist(&cfg)?;
        self.invalidate();
        self.inner.paused.lock().clear();
        self.inner.consecutive_failures.store(0, Ordering::Release);
        *self.inner.last_poll.lock() = None;
        Ok(())
    }

    /// Enable or disable the direct TCP connectivity probe used for failover.
    pub fn set_check_connectivity(&self, enabled: bool) -> Result<(), SaveError> {
        let _write = self.inner.config_write.lock();
        let mut cfg = self.inner.config.lock().clone();
        cfg.check_connectivity = enabled;
        self.persist(&cfg)?;
        if !enabled {
            self.inner.consecutive_failures.store(0, Ordering::Release);
            *self.inner.connectivity.lock() = ConnectivityState::Idle;
        }
        Ok(())
    }

    /// Update the `host:port` (or `[ipv6]:port`) target for connectivity probing.
    pub fn set_check_target(&self, target: String) -> Result<(), SaveError> {
        let trimmed = target.trim();
        if parse_host_port(trimmed).is_none() {
            return Err(SaveError::Encode);
        }
        let _write = self.inner.config_write.lock();
        let mut cfg = self.inner.config.lock().clone();
        cfg.check_target = trimmed.to_owned();
        cfg.normalize();
        self.persist(&cfg)?;
        self.inner.consecutive_failures.store(0, Ordering::Release);
        *self.inner.connectivity.lock() = ConnectivityState::Idle;
        Ok(())
    }

    /// Run an on-demand direct TCP reachability check and update `connectivity`
    /// without triggering auto-reconnect (safe even when disabled).
    pub fn test_connectivity(&self) {
        if self
            .inner
            .probe_in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
            .is_err()
        {
            return;
        }
        let target = self.inner.config.lock().check_target.clone();
        *self.inner.connectivity.lock() = ConnectivityState::Checking;
        let worker = Arc::clone(&self.inner);
        if std::thread::Builder::new()
            .name("wifi-probe".into())
            .spawn(move || {
                struct ProbeGuard(Arc<Inner>);
                impl Drop for ProbeGuard {
                    fn drop(&mut self) {
                        self.0.probe_in_flight.store(false, Ordering::Release);
                    }
                }
                let _guard = ProbeGuard(Arc::clone(&worker));
                let result = worker.probe.probe(&target);
                let mut state = worker.connectivity.lock();
                *state = match result {
                    Ok(ms) => ConnectivityState::Reachable(ms),
                    Err(()) => ConnectivityState::Unreachable(1),
                };
            })
            .is_err()
        {
            self.inner.probe_in_flight.store(false, Ordering::Release);
            *self.inner.connectivity.lock() = ConnectivityState::Unreachable(1);
        }
    }

    /// Adjust the poll period within [MIN_POLL_SECS, MAX_POLL_SECS].
    pub fn set_poll_secs(&self, secs: u16) -> Result<(), SaveError> {
        let _write = self.inner.config_write.lock();
        let mut cfg = self.inner.config.lock().clone();
        cfg.poll_secs = secs;
        cfg.normalize();
        self.persist(&cfg)
    }

    /// Reorder saved networks (earlier = higher priority) for one adapter.
    pub fn set_networks(&self, adapter_id: &str, networks: Vec<String>) -> Result<(), SaveError> {
        let _write = self.inner.config_write.lock();
        let mut cfg = self.inner.config.lock().clone();
        cfg.set_networks(adapter_id, networks);
        self.persist(&cfg)?;
        self.inner.paused.lock().remove(adapter_id);
        *self.inner.last_poll.lock() = None;
        Ok(())
    }

    /// Called each second from any page or tray state. When enabled, poll on
    /// the configured interval; while disabled, only poll quickly (<= 3 s) if a
    /// manual Connect/Disconnect action is awaiting snapshot confirmation.
    pub fn tick(&self) {
        let has_pending = !self.inner.actions.lock().pending.is_empty();
        let poll_secs = if has_pending {
            1
        } else if self.inner.is_enabled() {
            let mut secs = self.inner.config.lock().poll_secs;
            if self.inner.consecutive_failures.load(Ordering::Acquire) > 0 {
                secs = secs.min(5);
            }
            secs
        } else {
            return;
        };
        let now = Instant::now();
        let due = self
            .inner
            .last_poll
            .lock()
            .map(|t| now.duration_since(t) >= Duration::from_secs(poll_secs as u64))
            .unwrap_or(true);
        if due {
            self.refresh();
        }
    }

    /// Consume the one-time "page first shown" request. While disabled this
    /// produces one read-only snapshot; while enabled the timer covers it.
    pub fn take_first_entry(&self) {
        if !self.inner.first_entry_pending.swap(false, Ordering::AcqRel) {
            return;
        }
        if !self.inner.is_enabled() {
            self.refresh();
        }
    }

    /// Force a fresh query now (Refresh button). Still honours one in-flight slot.
    pub fn refresh(&self) {
        if self
            .inner
            .poll_in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
            .is_err()
        {
            return;
        }
        *self.inner.last_poll.lock() = Some(Instant::now());
        let gen = self.inner.gen();
        let inner = Arc::clone(&self.inner);
        let worker = Arc::clone(&inner);
        if std::thread::Builder::new()
            .name("wifi-poll".into())
            .spawn(move || {
                struct PollGuard {
                    inner: Arc<Inner>,
                    done: bool,
                }
                impl Drop for PollGuard {
                    fn drop(&mut self) {
                        if !self.done {
                            self.inner.poll_in_flight.store(false, Ordering::Release);
                        }
                    }
                }
                let mut guard = PollGuard {
                    inner: Arc::clone(&worker),
                    done: false,
                };
                let result = snapshot(worker.backend.as_ref());
                let probe_result = match &result {
                    Ok(snap) => {
                        let cfg = worker.config.lock().clone();
                        let any_connected = snap
                            .adapters
                            .iter()
                            .any(|a| a.state == AdapterState::Connected);
                        let no_pending = worker.actions.lock().pending.is_empty();
                        if !worker.invalidated(gen)
                            && cfg.enabled
                            && cfg.check_connectivity
                            && any_connected
                            && no_pending
                        {
                            *worker.connectivity.lock() = ConnectivityState::Checking;
                            Some(worker.probe.probe(&cfg.check_target))
                        } else {
                            None
                        }
                    }
                    Err(_) => None,
                };
                guard.done = true;
                worker.finish_poll(gen, result, probe_result);
            })
            .is_err()
        {
            inner.poll_in_flight.store(false, Ordering::Release);
            inner.note_outcome(ActionOutcome::Failed(UnavailableReason::Timeout));
        }
    }

    /// Invalidate in-flight polls and actions (disable/stop). Late results are
    /// dropped before they can update state or trigger a reconnect.
    pub fn invalidate(&self) {
        self.inner.invalidate();
    }

    fn spawn_action(
        inner: Arc<Inner>,
        adapter: String,
        target: String,
        kind: ActionKind,
        gen: u64,
        thread_name: &'static str,
        run: impl FnOnce(&Inner, &str, &str, u64) -> ActionOutcome + Send + 'static,
    ) {
        if !inner.begin_action(adapter.clone(), target.clone(), kind, gen) {
            return;
        }
        let worker = Arc::clone(&inner);
        let finish_adapter = adapter.clone();
        if std::thread::Builder::new()
            .name(thread_name.into())
            .spawn(move || {
                struct ActionGuard {
                    inner: Arc<Inner>,
                    adapter: String,
                    gen: u64,
                    done: bool,
                }
                impl Drop for ActionGuard {
                    fn drop(&mut self) {
                        if !self.done {
                            self.inner.finish_action(
                                &self.adapter,
                                self.gen,
                                ActionOutcome::Failed(UnavailableReason::Timeout),
                            );
                        }
                    }
                }
                let mut guard = ActionGuard {
                    inner: Arc::clone(&worker),
                    adapter: adapter.clone(),
                    gen,
                    done: false,
                };
                let outcome = if worker.invalidated(gen) {
                    ActionOutcome::NoOp
                } else {
                    run(&worker, &adapter, &target, gen)
                };
                guard.done = true;
                worker.finish_action(&adapter, gen, outcome);
            })
            .is_err()
        {
            inner.finish_action(
                &finish_adapter,
                gen,
                ActionOutcome::Failed(UnavailableReason::Timeout),
            );
        }
    }

    /// Manual reconnect to a saved network id previously seen in a snapshot.
    /// Decoupled from `enabled` so users can connect manually at any time.
    pub fn connect(&self, adapter_id: String, network_id: String) {
        let gen = self.inner.gen();
        Self::spawn_action(
            Arc::clone(&self.inner),
            adapter_id,
            network_id,
            ActionKind::Connect,
            gen,
            "wifi-action",
            |worker, adapter, target, _gen| {
                worker.consecutive_failures.store(0, Ordering::Release);
                worker.paused.lock().remove(adapter);
                reconnect(worker.backend.as_ref(), adapter, target)
            },
        );
    }

    /// Manual disconnect of one adapter (does not forget saved profiles).
    /// Decoupled from `enabled` so users can disconnect manually at any time.
    /// Only adapters present in the current Wi-Fi snapshot may be disconnected.
    pub fn disconnect(&self, adapter_id: String) {
        let known = self
            .inner
            .snapshot
            .lock()
            .adapters
            .iter()
            .any(|a| a.id == adapter_id);
        if !known {
            self.inner
                .note_outcome(ActionOutcome::Failed(UnavailableReason::NoAdapter));
            return;
        }
        let gen = self.inner.gen();
        Self::spawn_action(
            Arc::clone(&self.inner),
            adapter_id,
            String::new(),
            ActionKind::Disconnect,
            gen,
            "wifi-action",
            |worker, adapter, _target, gen| {
                worker.consecutive_failures.store(0, Ordering::Release);
                let outcome = disconnect(worker.backend.as_ref(), adapter);
                if matches!(outcome, ActionOutcome::Accepted) && !worker.invalidated(gen) {
                    worker.paused.lock().insert(adapter.to_owned());
                }
                outcome
            },
        );
    }

    fn spawn_auto(inner: Arc<Inner>, adapter: String, id: String, gen: u64) {
        Self::spawn_action(
            inner,
            adapter,
            id,
            ActionKind::AutoReconnect,
            gen,
            "wifi-reconnect",
            |worker, adapter, target, _gen| {
                let eligible = worker.is_enabled()
                    && !worker.paused.lock().contains(adapter)
                    && worker
                        .config
                        .lock()
                        .candidates(adapter)
                        .iter()
                        .any(|n| n.network_id == target);
                if eligible {
                    reconnect(worker.backend.as_ref(), adapter, target)
                } else {
                    ActionOutcome::NoOp
                }
            },
        );
    }
}

impl Inner {
    fn finish_poll(
        self: Arc<Self>,
        generation: u64,
        result: Result<WifiSnapshot, UnavailableReason>,
        probe_result: Option<Result<u32, ()>>,
    ) {
        struct PollSlot<'a>(&'a AtomicBool);
        impl Drop for PollSlot<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _slot = PollSlot(&self.poll_in_flight);
        if self.invalidated(generation) {
            if probe_result.is_some() {
                self.clear_checking();
            }
            return;
        }
        match result {
            Ok(snap) => {
                let cfg = self.config.lock().clone();
                self.status.lock().last_error = None;
                self.resolve_pending(&snap);
                self.excluded.lock().retain(|(id, network), _| {
                    cfg.adapters
                        .iter()
                        .any(|a| a.id == *id && a.networks.contains(network))
                });
                let mut force_failover = false;
                match probe_result {
                    Some(Ok(ms)) => {
                        *self.connectivity.lock() = ConnectivityState::Reachable(ms);
                        self.consecutive_failures.store(0, Ordering::Release);
                    }
                    Some(Err(())) => {
                        let count = match self.consecutive_failures.try_update(
                            Ordering::AcqRel,
                            Ordering::Acquire,
                            |c| c.checked_add(1),
                        ) {
                            Ok(prev) | Err(prev) => prev.saturating_add(1),
                        };
                        *self.connectivity.lock() = ConnectivityState::Unreachable(count);
                        force_failover = count >= 2;
                    }
                    None => {
                        if !snap
                            .adapters
                            .iter()
                            .any(|a| a.state == AdapterState::Connected)
                        {
                            self.consecutive_failures.store(0, Ordering::Release);
                        }
                    }
                }
                let plan = if force_failover {
                    let base_gate = self.retry_gate();
                    let mut failover_gate = base_gate.clone();
                    let paused = self.paused.lock().clone();
                    let mut connected_candidates = Vec::new();
                    for adapter in &snap.adapters {
                        if adapter.state != AdapterState::Connected || paused.contains(&adapter.id)
                        {
                            continue;
                        }
                        let Some(ssid) = adapter.connected_ssid.as_deref() else {
                            continue;
                        };
                        let cands = cfg.candidates(&adapter.id);
                        if let Some(cand) = cands.iter().find(|c| {
                            adapter.networks.iter().any(|n| {
                                n.id == c.network_id
                                    && (n.ssid == ssid
                                        || n.id == ssid
                                        || n.ssid.eq_ignore_ascii_case(ssid)
                                        || n.id.eq_ignore_ascii_case(ssid))
                            })
                        }) {
                            failover_gate.insert((adapter.id.clone(), cand.network_id.clone()));
                            connected_candidates
                                .push((adapter.id.clone(), cand.network_id.clone()));
                        }
                    }
                    let mut plan = plan_reconnects(&snap, &cfg, &failover_gate, true);
                    for (adapter_id, net_id) in &connected_candidates {
                        let has_alt = plan.iter().any(|(a, _)| a == adapter_id);
                        if !has_alt && !base_gate.contains(&(adapter_id.clone(), net_id.clone())) {
                            plan.push((adapter_id.clone(), net_id.clone()));
                        }
                        if plan.iter().any(|(a, _)| a == adapter_id) {
                            self.note_failure(adapter_id, net_id);
                        }
                    }
                    plan
                } else {
                    plan_reconnects(&snap, &cfg, &self.retry_gate(), false)
                };
                *self.snapshot.lock() = snap;
                let mut dispatched = false;
                for (adapter, id) in plan {
                    if !self.paused.lock().contains(&adapter) {
                        dispatched = true;
                        WifiController::spawn_auto(self.clone(), adapter, id, generation);
                    }
                }
                if force_failover && dispatched {
                    self.consecutive_failures.store(0, Ordering::Release);
                }
            }
            Err(reason) => {
                *self.snapshot.lock() = WifiSnapshot::failed(reason);
                self.status.lock().last_error = Some(reason);
            }
        }
    }

    fn retry_gate(&self) -> std::collections::HashSet<(String, String)> {
        let now = Instant::now();
        let mut all: std::collections::HashSet<_> = self
            .excluded
            .lock()
            .iter()
            .filter(|(_, (until, _))| now < *until)
            .map(|(key, _)| key.clone())
            .collect();
        for (adapter, (target, _, _, _)) in &self.actions.lock().pending {
            if !target.is_empty() {
                all.insert((adapter.clone(), target.clone()));
            }
        }
        all
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod regression_tests {
    use super::*;
    use proxyfilter_engine::wifi::{AdapterSnapshot, BackendCapabilities, SignalQuality};

    struct RecordingBackend {
        snap: Mutex<WifiSnapshot>,
        disconnects: Mutex<Vec<String>>,
    }

    impl WifiBackend for RecordingBackend {
        fn capabilities(&self) -> BackendCapabilities {
            BackendCapabilities {
                list: true,
                connect_saved: true,
                disconnect: true,
                backend: "recording-fake",
            }
        }

        fn snapshot(&self) -> Result<WifiSnapshot, UnavailableReason> {
            Ok(self.snap.lock().clone())
        }

        fn connect_saved(&self, _adapter_id: &str, _network_id: &str) -> ActionOutcome {
            ActionOutcome::Accepted
        }

        fn disconnect(&self, adapter_id: &str) -> ActionOutcome {
            self.disconnects.lock().push(adapter_id.to_owned());
            ActionOutcome::Accepted
        }
    }

    struct AlwaysFailProbe;

    impl ConnectivityProbe for AlwaysFailProbe {
        fn probe(&self, _target: &str) -> Result<u32, ()> {
            Err(())
        }
    }

    fn connected_adapter(id: &str, ssid: &str) -> AdapterSnapshot {
        AdapterSnapshot {
            id: id.into(),
            label: id.into(),
            state: AdapterState::Connected,
            connected_ssid: Some(ssid.into()),
            networks: vec![SavedNetwork {
                id: ssid.into(),
                ssid: ssid.into(),
                signal: SignalQuality::new(70),
                visible: true,
            }],
            visible_networks: Vec::new(),
            scan_restricted: None,
        }
    }

    #[test]
    fn disconnect_rejects_adapters_not_in_current_wifi_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let snap = WifiSnapshot {
            adapters: vec![connected_adapter("wlan0", "Home")],
            reason: None,
        };
        let backend = Arc::new(RecordingBackend {
            snap: Mutex::new(snap.clone()),
            disconnects: Mutex::new(Vec::new()),
        });
        let controller = WifiController::with_backend_and_probe(
            dir.path(),
            Arc::clone(&backend) as Arc<dyn WifiBackend>,
            Arc::new(AlwaysFailProbe),
        );

        // Before any snapshot exists, non-Wi-Fi ids are rejected immediately.
        controller.disconnect("eth0".into());
        assert_eq!(
            controller.status().last_error,
            Some(UnavailableReason::NoAdapter)
        );
        assert!(backend.disconnects.lock().is_empty());

        // Populate current Wi-Fi snapshot with `wlan0`.
        Arc::clone(&controller.inner).finish_poll(controller.inner.gen(), Ok(snap), None);
        for forbidden in ["eth0", "wg0", "tun0", "help"] {
            controller.disconnect(forbidden.into());
            assert_eq!(
                controller.status().last_error,
                Some(UnavailableReason::NoAdapter),
                "{forbidden}"
            );
        }
        assert!(backend.disconnects.lock().is_empty());

        // A known Wi-Fi adapter from the snapshot is forwarded to the backend.
        controller.disconnect("wlan0".into());
        for _ in 0..50 {
            if !backend.disconnects.lock().is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(*backend.disconnects.lock(), vec!["wlan0".to_owned()]);
    }

    #[test]
    fn consecutive_failures_saturates_at_u8_max_without_wrapping() {
        let dir = tempfile::tempdir().unwrap();
        let snap = WifiSnapshot {
            adapters: vec![connected_adapter("wlan0", "Home")],
            reason: None,
        };
        let backend = Arc::new(RecordingBackend {
            snap: Mutex::new(snap.clone()),
            disconnects: Mutex::new(Vec::new()),
        });
        let controller = WifiController::with_backend_and_probe(
            dir.path(),
            Arc::clone(&backend) as Arc<dyn WifiBackend>,
            Arc::new(AlwaysFailProbe),
        );
        controller.set_enabled(true).unwrap();

        controller
            .inner
            .consecutive_failures
            .store(u8::MAX - 1, Ordering::Release);
        Arc::clone(&controller.inner).finish_poll(
            controller.inner.gen(),
            Ok(snap.clone()),
            Some(Err(())),
        );
        assert_eq!(
            controller
                .inner
                .consecutive_failures
                .load(Ordering::Acquire),
            u8::MAX
        );
        assert_eq!(
            controller.status().connectivity,
            ConnectivityState::Unreachable(u8::MAX)
        );

        // Additional failures past 255 must stay saturated instead of wrapping to 0.
        Arc::clone(&controller.inner).finish_poll(controller.inner.gen(), Ok(snap), Some(Err(())));
        assert_eq!(
            controller
                .inner
                .consecutive_failures
                .load(Ordering::Acquire),
            u8::MAX
        );
        assert_eq!(
            controller.status().connectivity,
            ConnectivityState::Unreachable(u8::MAX)
        );
    }
}
