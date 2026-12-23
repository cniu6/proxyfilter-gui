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

mod planner;
mod store;

use planner::plan_reconnects;
#[cfg(test)]
use proxyfilter_engine::wifi::SavedNetwork;
pub use store::{SaveError, WifiConfig};

use parking_lot::Mutex;
pub use proxyfilter_engine::wifi::ActionOutcome;
use proxyfilter_engine::wifi::{
    disconnect, reconnect, snapshot, AdapterState, BackendCapabilities, UnavailableReason,
    WifiBackend, WifiSnapshot,
};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Runtime status reported to the view. Errors are stable reason codes, never
/// raw OS strings, command output, profile names or paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiStatus {
    pub enabled: bool,
    pub poll_secs: u16,
    pub pending: bool,
    pub last_outcome: Option<ActionOutcome>,
    pub last_error: Option<UnavailableReason>,
    pub capabilities: BackendCapabilities,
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
    action_threads: AtomicU64,
    generation: AtomicU64,
    backend: Arc<dyn WifiBackend>,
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

    fn invalidate(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.actions.lock().pending.clear();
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
    fn begin_action(&self, adapter: String, target: String, kind: ActionKind, gen: u64) -> bool {
        if self.invalidated(gen) || !self.is_enabled() {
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
                // Record the submission outcome for the status line while the
                // request stays pending until a matching snapshot (or timeout).
                drop(actions);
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
                            && a.connected_ssid.as_ref().is_some_and(|ssid| {
                                a.networks
                                    .iter()
                                    .any(|n| n.id == *target && n.ssid == *ssid)
                            })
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
    pub fn new(data_dir: &Path) -> Self {
        let store = store::WifiStore::new(data_dir);
        let config = store.load();
        let backend = proxyfilter_engine::wifi::backend();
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
                action_threads: AtomicU64::new(0),
                generation: AtomicU64::new(0),
                backend,
            }),
        }
    }

    /// Current status for the view. Non-blocking: short locks only.
    pub fn status(&self) -> WifiStatus {
        let cfg = self.inner.config.lock();
        let extra = self.inner.status.lock();
        WifiStatus {
            enabled: cfg.enabled,
            poll_secs: cfg.poll_secs,
            pending: self.inner.poll_in_flight.load(Ordering::Acquire)
                || !self.inner.actions.lock().pending.is_empty(),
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
        *self.inner.last_poll.lock() = None;
        Ok(())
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
    /// the configured interval; otherwise do nothing here. All OS work is on
    /// background threads and this returns immediately.
    pub fn tick(&self) {
        if !self.inner.is_enabled() {
            return;
        }
        let mut poll_secs = self.inner.config.lock().poll_secs;
        if !self.inner.actions.lock().pending.is_empty() {
            poll_secs = poll_secs.min(5);
        }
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
                guard.done = true;
                worker.finish_poll(gen, result);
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

    /// Manual reconnect to a saved network id previously seen in a snapshot.
    pub fn connect(&self, adapter_id: String, network_id: String) {
        let inner = Arc::clone(&self.inner);
        let gen = inner.gen();
        if !inner.begin_action(
            adapter_id.clone(),
            network_id.clone(),
            ActionKind::Connect,
            gen,
        ) {
            return;
        }
        let worker = Arc::clone(&inner);
        let finish_adapter = adapter_id.clone();
        if std::thread::Builder::new()
            .name("wifi-action".into())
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
                    adapter: adapter_id.clone(),
                    gen,
                    done: false,
                };
                let outcome = if worker.invalidated(gen) || !worker.is_enabled() {
                    ActionOutcome::NoOp
                } else {
                    worker.paused.lock().remove(&adapter_id);
                    reconnect(worker.backend.as_ref(), &adapter_id, &network_id)
                };
                guard.done = true;
                worker.finish_action(&adapter_id, gen, outcome);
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

    /// Manual disconnect of one adapter (does not forget saved profiles).
    pub fn disconnect(&self, adapter_id: String) {
        let inner = Arc::clone(&self.inner);
        let gen = inner.gen();
        if !inner.begin_action(
            adapter_id.clone(),
            String::new(),
            ActionKind::Disconnect,
            gen,
        ) {
            return;
        }
        let worker = Arc::clone(&inner);
        let finish_adapter = adapter_id.clone();
        if std::thread::Builder::new()
            .name("wifi-action".into())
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
                    adapter: adapter_id.clone(),
                    gen,
                    done: false,
                };
                let outcome = if worker.invalidated(gen) || !worker.is_enabled() {
                    ActionOutcome::NoOp
                } else {
                    let outcome = disconnect(worker.backend.as_ref(), &adapter_id);
                    if matches!(outcome, ActionOutcome::Accepted) && !worker.invalidated(gen) {
                        worker.paused.lock().insert(adapter_id.clone());
                    }
                    outcome
                };
                guard.done = true;
                worker.finish_action(&adapter_id, gen, outcome);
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

    fn spawn_auto(inner: Arc<Inner>, adapter: String, id: String, gen: u64) {
        if !inner.begin_action(adapter.clone(), id.clone(), ActionKind::AutoReconnect, gen) {
            return;
        }
        let worker = Arc::clone(&inner);
        let finish_adapter = adapter.clone();
        if std::thread::Builder::new()
            .name("wifi-reconnect".into())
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
                let eligible = !worker.invalidated(gen)
                    && worker.is_enabled()
                    && !worker.paused.lock().contains(&adapter)
                    && worker
                        .config
                        .lock()
                        .candidates(&adapter)
                        .iter()
                        .any(|n| n.network_id == id);
                let outcome = if eligible {
                    reconnect(worker.backend.as_ref(), &adapter, &id)
                } else {
                    ActionOutcome::NoOp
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
}

impl Inner {
    fn finish_poll(
        self: Arc<Self>,
        generation: u64,
        result: Result<WifiSnapshot, UnavailableReason>,
    ) {
        struct PollSlot<'a>(&'a AtomicBool);
        impl Drop for PollSlot<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _slot = PollSlot(&self.poll_in_flight);
        if self.invalidated(generation) {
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
                let plan = plan_reconnects(&snap, &cfg, &self.retry_gate());
                *self.snapshot.lock() = snap;
                for (adapter, id) in plan {
                    if !self.paused.lock().contains(&adapter) {
                        WifiController::spawn_auto(self.clone(), adapter, id, generation);
                    }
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
