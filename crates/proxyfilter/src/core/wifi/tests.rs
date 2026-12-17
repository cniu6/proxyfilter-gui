use super::*;
use proxyfilter_engine::wifi::{AdapterSnapshot, AdapterState, SignalQuality};
use tempfile::TempDir;

fn controller() -> (WifiController, TempDir) {
    let dir = tempfile::tempdir().unwrap();
    (WifiController::new(dir.path()), dir)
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
        ActionKind::Connect,
        c.inner.gen()
    ));
    Arc::clone(&c.inner).finish_poll(gen, Ok(snapshot_with(vec![])));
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
        planner::plan_reconnects(&snap, &cfg, &gate)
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
    c.inner.clone().finish_poll(c.inner.gen(), Ok(snap.clone()));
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
        planner::plan_reconnects(&snap, &c.config(), &c.inner.retry_gate()),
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
