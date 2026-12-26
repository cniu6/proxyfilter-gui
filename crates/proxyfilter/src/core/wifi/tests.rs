use super::*;
use proxyfilter_engine::wifi::{AdapterSnapshot, AdapterState, BackendCapabilities, SignalQuality};
use std::sync::atomic::AtomicUsize;
use tempfile::TempDir;

struct FakeBackend {
    snap: Mutex<Result<WifiSnapshot, UnavailableReason>>,
    connects: Mutex<Vec<(String, String)>>,
    disconnects: Mutex<Vec<String>>,
}

impl FakeBackend {
    fn new(snap: WifiSnapshot) -> Self {
        Self {
            snap: Mutex::new(Ok(snap)),
            connects: Mutex::new(Vec::new()),
            disconnects: Mutex::new(Vec::new()),
        }
    }
}

impl WifiBackend for FakeBackend {
    fn capabilities(&self) -> BackendCapabilities {
        BackendCapabilities {
            list: true,
            connect_saved: true,
            disconnect: true,
            backend: "fake",
        }
    }

    fn snapshot(&self) -> Result<WifiSnapshot, UnavailableReason> {
        self.snap.lock().clone()
    }

    fn connect_saved(&self, adapter_id: &str, network_id: &str) -> ActionOutcome {
        self.connects
            .lock()
            .push((adapter_id.to_owned(), network_id.to_owned()));
        ActionOutcome::Accepted
    }

    fn disconnect(&self, adapter_id: &str) -> ActionOutcome {
        self.disconnects.lock().push(adapter_id.to_owned());
        ActionOutcome::Accepted
    }
}

struct FakeProbe {
    result: Mutex<Result<u32, ()>>,
    calls: AtomicUsize,
}

impl FakeProbe {
    fn new(result: Result<u32, ()>) -> Self {
        Self {
            result: Mutex::new(result),
            calls: AtomicUsize::new(0),
        }
    }
}

impl ConnectivityProbe for FakeProbe {
    fn probe(&self, _target: &str) -> Result<u32, ()> {
        self.calls.fetch_add(1, Ordering::AcqRel);
        *self.result.lock()
    }
}

fn controller() -> (WifiController, TempDir) {
    let dir = tempfile::tempdir().unwrap();
    (
        WifiController::new(dir.path(), Arc::new(LoopGuard::new())),
        dir,
    )
}

fn controller_with_fakes(
    snap: WifiSnapshot,
    probe_result: Result<u32, ()>,
) -> (WifiController, Arc<FakeBackend>, Arc<FakeProbe>, TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let backend = Arc::new(FakeBackend::new(snap));
    let probe = Arc::new(FakeProbe::new(probe_result));
    let c = WifiController::with_backend_and_probe(
        dir.path(),
        Arc::clone(&backend) as Arc<dyn WifiBackend>,
        Arc::clone(&probe) as Arc<dyn ConnectivityProbe>,
    );
    (c, backend, probe, dir)
}

fn snapshot_with(adapters: Vec<AdapterSnapshot>) -> WifiSnapshot {
    WifiSnapshot {
        adapters,
        reason: None,
    }
}

fn adapter(id: &str, connected: Option<&str>, ids: &[&str]) -> AdapterSnapshot {
    AdapterSnapshot {
        id: id.into(),
        label: id.into(),
        state: if connected.is_some() {
            AdapterState::Connected
        } else {
            AdapterState::Disconnected
        },
        connected_ssid: connected.map(str::to_owned),
        networks: ids
            .iter()
            .map(|n| SavedNetwork {
                id: (*n).into(),
                ssid: (*n).into(),
                signal: SignalQuality::new(50),
                visible: true,
            })
            .collect(),
        visible_networks: Vec::new(),
        scan_restricted: None,
    }
}

#[test]
fn accepted_action_stays_pending_until_a_snapshot_confirms() {
    let (c, _dir) = controller();
    c.set_enabled(true).unwrap();
    let gen = c.inner.gen();
    assert!(c
        .inner
        .begin_action("en0".into(), "Home".into(), ActionKind::Connect, gen));
    assert!(c.status().pending);
    assert_eq!(c.status().last_outcome, None);
    // A stale result cannot clear the pending state.
    c.inner
        .finish_action("en0", gen + 1, ActionOutcome::Accepted);
    assert!(c.status().pending);
    // Submission alone does not prove association.
    c.inner.finish_action("en0", gen, ActionOutcome::Accepted);
    assert!(c.status().pending);
    c.inner.resolve_pending(&snapshot_with(vec![adapter(
        "en0",
        Some("Home"),
        &["Home"],
    )]));
    assert!(!c.status().pending);
    assert_eq!(c.status().last_outcome, Some(ActionOutcome::Accepted));
}

#[test]
fn disable_invalidates_queued_actions_and_polls() {
    let (c, _dir) = controller();
    c.set_enabled(true).unwrap();
    let gen = c.inner.gen();
    assert!(c
        .inner
        .begin_action("en0".into(), "Home".into(), ActionKind::AutoReconnect, gen));
    c.set_enabled(false).unwrap();
    assert!(c.inner.invalidated(gen));
    assert!(!c.inner.begin_action(
        "en1".into(),
        "Work".into(),
        ActionKind::AutoReconnect,
        c.inner.gen()
    ));
    // Manual actions remain allowed while auto-reconnect is disabled.
    assert!(c.inner.begin_action(
        "en1".into(),
        "Work".into(),
        ActionKind::Connect,
        c.inner.gen()
    ));
    assert!(c.inner.begin_action(
        "en2".into(),
        String::new(),
        ActionKind::Disconnect,
        c.inner.gen()
    ));
    Arc::clone(&c.inner).finish_poll(gen, Ok(snapshot_with(vec![])), None);
    assert_eq!(c.snapshot().adapters.len(), 0);
}

#[test]
fn one_action_per_adapter_and_bounded_threads() {
    let (c, _dir) = controller();
    c.set_enabled(true).unwrap();
    let gen = c.inner.gen();
    assert!(c
        .inner
        .begin_action("en0".into(), "Home".into(), ActionKind::Connect, gen));
    assert!(!c
        .inner
        .begin_action("en0".into(), "Work".into(), ActionKind::Connect, gen));
    assert!(c
        .inner
        .begin_action("en1".into(), "Work".into(), ActionKind::Connect, gen));
    // Saturate the thread budget; any further action must be rejected
    // rather than queued indefinitely. The final slot is the limit itself.
    c.inner
        .action_threads
        .store(Inner::MAX_ACTION_THREADS, Ordering::Release);
    assert!(!c.inner.begin_action(
        "x-saturated".into(),
        String::new(),
        ActionKind::Connect,
        gen
    ));
}

#[test]
fn polling_plans_per_adapter_and_skips_failed_networks() {
    let (c, _dir) = controller();
    c.set_enabled(true).unwrap();
    c.set_networks("en0", vec!["Home".into(), "Work".into()])
        .unwrap();
    c.set_networks("en1", vec!["Home".into()]).unwrap();
    c.inner.note_failure("en0", "Home");
    let snap = snapshot_with(vec![
        adapter("en0", None, &["Home", "Work"]),
        adapter("en1", None, &["Home"]),
    ]);
    let plan = {
        let cfg = c.inner.config.lock();
        let gate = c.inner.retry_gate();
        planner::plan_reconnects(&snap, &cfg, &gate, false)
    };
    assert_eq!(
        plan,
        vec![("en0".into(), "Work".into()), ("en1".into(), "Home".into())]
    );
}

#[test]
fn repeated_failures_extend_but_cap_the_cooldown() {
    let (c, _dir) = controller();
    c.inner.note_failure("en0", "Home");
    let first = c
        .inner
        .excluded
        .lock()
        .get(&("en0".into(), "Home".into()))
        .unwrap()
        .0;
    c.inner.note_failure("en0", "Home");
    let second = c
        .inner
        .excluded
        .lock()
        .get(&("en0".into(), "Home".into()))
        .unwrap()
        .0;
    assert!(second > first);
    for _ in 0..12 {
        c.inner.note_failure("en0", "Home");
    }
    let capped = c
        .inner
        .excluded
        .lock()
        .get(&("en0".into(), "Home".into()))
        .unwrap()
        .0;
    assert!(capped <= Instant::now() + Duration::from_secs(901));
}

#[test]
fn failed_write_leaves_in_memory_config_unchanged() {
    let (c, path) = controller();
    let bad = path.path().join("wifi.toml");
    std::fs::create_dir_all(&bad).unwrap();
    let cfg = WifiConfig {
        enabled: true,
        ..Default::default()
    };
    assert!(c.set_enabled(true).is_err());
    assert!(!c.config().enabled);
    let _ = cfg;
}

#[test]
fn pending_target_is_excluded_from_retry_gate() {
    let (c, _dir) = controller();
    c.set_enabled(true).unwrap();
    let gen = c.inner.gen();
    // An in-flight association must not be planned again by the next poll.
    assert!(c
        .inner
        .begin_action("en0".into(), "Home".into(), ActionKind::AutoReconnect, gen));
    let gate = c.inner.retry_gate();
    assert!(gate.contains(&("en0".into(), "Home".into())));
}

#[test]
fn disconnect_confirmation_clears_pending_and_records_success() {
    let (c, _dir) = controller();
    c.set_enabled(true).unwrap();
    let gen = c.inner.gen();
    assert!(c
        .inner
        .begin_action("en0".into(), String::new(), ActionKind::Disconnect, gen));
    c.inner.finish_action("en0", gen, ActionOutcome::Accepted);
    assert!(c.status().pending);
    c.inner
        .resolve_pending(&snapshot_with(vec![adapter("en0", None, &[])]));
    assert!(!c.status().pending);
    assert_eq!(c.status().last_outcome, Some(ActionOutcome::Accepted));
}

#[test]
fn confirmation_deadline_drops_stale_pending() {
    let (c, _dir) = controller();
    c.set_enabled(true).unwrap();
    let gen = c.inner.gen();
    assert!(c
        .inner
        .begin_action("en0".into(), "Home".into(), ActionKind::Connect, gen));
    c.inner.finish_action("en0", gen, ActionOutcome::Accepted);
    // A snapshot that does not show the target keeps the request pending;
    // an unrelated adapter state never clears it.
    c.inner
        .resolve_pending(&snapshot_with(vec![adapter("other", None, &[])]));
    assert!(c.status().pending);
}

#[test]
fn disabled_manual_refresh_displays_networks_without_connecting() {
    let (c, _dir) = controller();
    let snap = snapshot_with(vec![adapter("en0", None, &["Home"])]);
    c.inner
        .clone()
        .finish_poll(c.inner.gen(), Ok(snap.clone()), None);
    assert_eq!(c.snapshot(), snap);
    assert_eq!(c.inner.action_threads.load(Ordering::Acquire), 0);
}

#[test]
fn accepted_but_unconfirmed_profile_yields_to_next_priority() {
    let (c, _dir) = controller();
    c.set_networks("en0", vec!["primary".into(), "other".into()])
        .unwrap();
    c.set_enabled(true).unwrap();
    let gen = c.inner.gen();
    assert!(c.inner.begin_action(
        "en0".into(),
        "primary".into(),
        ActionKind::AutoReconnect,
        gen
    ));
    c.inner.finish_action("en0", gen, ActionOutcome::Accepted);
    c.inner.actions.lock().pending.get_mut("en0").unwrap().3 =
        Instant::now() - Duration::from_secs(31);
    let snap = snapshot_with(vec![adapter("en0", None, &["primary", "other"])]);
    c.inner.resolve_pending(&snap);
    assert_eq!(
        planner::plan_reconnects(&snap, &c.config(), &c.inner.retry_gate(), false),
        [("en0".into(), "other".into())]
    );
}

#[test]
fn ssid_and_saved_profile_id_may_differ() {
    let (c, _dir) = controller();
    c.set_enabled(true).unwrap();
    let mut a = adapter("en0", Some("Office"), &["profile-uuid"]);
    a.networks[0].ssid = "Office".into();
    let gen = c.inner.gen();
    assert!(c.inner.begin_action(
        "en0".into(),
        "profile-uuid".into(),
        ActionKind::AutoReconnect,
        gen
    ));
    c.inner.finish_action("en0", gen, ActionOutcome::Accepted);
    c.inner.resolve_pending(&snapshot_with(vec![a]));
    assert!(!c.status().pending);
}

#[test]
fn connectivity_failover_waits_for_two_failures_and_resets_on_recovery() {
    let snap = snapshot_with(vec![adapter("en0", Some("Home"), &["Home", "Work"])]);
    let (c, backend, _probe, _dir) = controller_with_fakes(snap.clone(), Err(()));
    c.set_networks("en0", vec!["Home".into(), "Work".into()])
        .unwrap();
    c.set_enabled(true).unwrap();

    // 1st failure: mark Unreachable(1), no failover yet.
    Arc::clone(&c.inner).finish_poll(c.inner.gen(), Ok(snap.clone()), Some(Err(())));
    assert_eq!(c.status().connectivity, ConnectivityState::Unreachable(1));
    assert_eq!(c.inner.consecutive_failures.load(Ordering::Acquire), 1);
    assert!(backend.connects.lock().is_empty());

    // Recovery resets failure count before failover happens.
    Arc::clone(&c.inner).finish_poll(c.inner.gen(), Ok(snap.clone()), Some(Ok(23)));
    assert_eq!(c.status().connectivity, ConnectivityState::Reachable(23));
    assert_eq!(c.inner.consecutive_failures.load(Ordering::Acquire), 0);

    // 1st failure again -> still no failover.
    Arc::clone(&c.inner).finish_poll(c.inner.gen(), Ok(snap.clone()), Some(Err(())));
    assert_eq!(c.status().connectivity, ConnectivityState::Unreachable(1));
    assert!(backend.connects.lock().is_empty());

    // 2nd consecutive failure -> exclude Home, dispatch Work, reset counter.
    Arc::clone(&c.inner).finish_poll(c.inner.gen(), Ok(snap), Some(Err(())));
    assert_eq!(c.inner.consecutive_failures.load(Ordering::Acquire), 0);
    assert!(c
        .inner
        .excluded
        .lock()
        .contains_key(&("en0".into(), "Home".into())));
    for _ in 0..50 {
        if !backend.connects.lock().is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        *backend.connects.lock(),
        vec![("en0".to_owned(), "Work".to_owned())]
    );
}

#[test]
fn manual_test_connectivity_works_when_disabled_and_auto_never_probes_when_disabled() {
    let snap = snapshot_with(vec![adapter("en0", Some("Home"), &["Home"])]);
    let (c, _backend, probe, _dir) = controller_with_fakes(snap, Ok(12));
    assert!(!c.config().enabled);
    c.refresh();
    for _ in 0..50 {
        if !c.inner.poll_in_flight.load(Ordering::Acquire) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(probe.calls.load(Ordering::Acquire), 0);

    c.test_connectivity();
    for _ in 0..50 {
        if !c.inner.probe_in_flight.load(Ordering::Acquire) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(probe.calls.load(Ordering::Acquire), 1);
    assert_eq!(c.status().connectivity, ConnectivityState::Reachable(12));
    assert_eq!(c.inner.consecutive_failures.load(Ordering::Acquire), 0);
}

#[test]
fn sole_visible_saved_candidate_reconnects_once_and_respects_cooldown() {
    let snap = snapshot_with(vec![adapter("en0", Some("Home"), &["Home"])]);
    let (c, backend, _probe, _dir) = controller_with_fakes(snap.clone(), Err(()));
    c.set_networks("en0", vec!["Home".into()]).unwrap();
    c.set_enabled(true).unwrap();

    Arc::clone(&c.inner).finish_poll(c.inner.gen(), Ok(snap.clone()), Some(Err(())));
    Arc::clone(&c.inner).finish_poll(c.inner.gen(), Ok(snap.clone()), Some(Err(())));
    for _ in 0..50 {
        if !backend.connects.lock().is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        *backend.connects.lock(),
        vec![("en0".to_owned(), "Home".to_owned())]
    );
    // Clear pending so we can simulate another double failure while Home is in cooldown.
    c.inner.actions.lock().pending.clear();
    Arc::clone(&c.inner).finish_poll(c.inner.gen(), Ok(snap.clone()), Some(Err(())));
    Arc::clone(&c.inner).finish_poll(c.inner.gen(), Ok(snap), Some(Err(())));
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(backend.connects.lock().len(), 1);
}

#[test]
fn invalidate_and_stale_poll_clear_stuck_checking_state() {
    let snap = snapshot_with(vec![adapter("en0", Some("Home"), &["Home"])]);
    let (c, _backend, _probe, _dir) = controller_with_fakes(snap.clone(), Ok(10));
    c.set_enabled(true).unwrap();

    // Case 1: invalidate() / set_enabled(false) while wifi-poll is inside probe.
    let gen = c.inner.gen();
    *c.inner.connectivity.lock() = ConnectivityState::Checking;
    c.set_enabled(false).unwrap();
    assert_eq!(c.status().connectivity, ConnectivityState::Idle);

    // Case 2: wifi-poll raced past invalidation, set Checking, then finished stale.
    *c.inner.connectivity.lock() = ConnectivityState::Checking;
    Arc::clone(&c.inner).finish_poll(gen, Ok(snap), Some(Ok(10)));
    assert_eq!(c.status().connectivity, ConnectivityState::Idle);

    // Case 3: an active manual probe must not be clobbered by invalidate().
    c.inner.probe_in_flight.store(true, Ordering::Release);
    *c.inner.connectivity.lock() = ConnectivityState::Checking;
    c.invalidate();
    assert_eq!(c.status().connectivity, ConnectivityState::Checking);
    c.inner.probe_in_flight.store(false, Ordering::Release);
    c.invalidate();
    assert_eq!(c.status().connectivity, ConnectivityState::Idle);
}
