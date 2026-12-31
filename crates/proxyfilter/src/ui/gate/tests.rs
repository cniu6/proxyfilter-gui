use super::Gate;
use crate::core::AppCommand;
use crate::core::CommandState::{Applying, Closing, Idle, Starting, Stopping, Switching};

#[test]
fn every_transition_blocks_the_normal_header_page_and_snapshot() {
    let gate = Gate::default();
    for state in [Applying, Switching, Starting, Stopping, Closing] {
        assert_eq!(gate.busy(state), Some(state));
        assert!(!gate.allows(gate.frame(7), state, 7));
    }
    assert!(gate.busy(Idle).is_none());
    assert!(gate.allows(gate.frame(7), Idle, 7));
}

#[test]
fn double_click_and_replayed_callbacks_do_not_submit_or_consume_new_work() {
    let mut gate = Gate::default();
    let start = gate.frame(7);
    let (first, ()) = gate
        .submit(start, Idle, 7, AppCommand::Start, |_, rev| {
            assert_eq!(rev, 7);
            Ok(())
        })
        .unwrap()
        .unwrap();
    let again = |_, _| -> anyhow::Result<()> { panic!("replayed an obsolete action") };
    assert!(gate
        .submit(start, Idle, 7, AppCommand::Start, again)
        .unwrap()
        .is_none());
    let result = gate.finish(first, Idle, 7, Ok(7)).unwrap();
    assert!(result.same_visit && result.result.is_ok() && !result.changed);
    assert!(gate
        .submit(start, Idle, 7, AppCommand::Start, again)
        .unwrap()
        .is_none());
    let (second, ()) = gate
        .submit(gate.frame(7), Idle, 7, AppCommand::Stop, |_, _| Ok(()))
        .unwrap()
        .unwrap();
    assert!(gate.finish(first, Idle, 7, Ok(7)).is_none());
    assert_eq!(gate.busy(Idle), Some(Stopping));
    assert!(gate.finish(second, Closing, 7, Ok(7)).is_none());
    assert!(gate.busy(Idle).is_none());
}

#[test]
fn only_a_current_revision_and_origin_can_receive_a_success_notice() {
    use proxyfilter_core::EngineMode::MixedInbound;
    let mut gate = Gate::default();
    for (current, returned, valid) in [(8, 8, true), (9, 8, false), (7, 7, false), (9, 9, false)] {
        let (id, ()) = gate
            .submit(
                gate.frame(7),
                Idle,
                7,
                AppCommand::Switch(MixedInbound),
                |_, _| Ok(()),
            )
            .unwrap()
            .unwrap();
        gate.navigate();
        gate.navigate();
        let delivery = gate.finish(id, Idle, current, Ok(returned)).unwrap();
        assert!(!delivery.same_visit);
        assert_eq!(delivery.result.is_ok(), valid);
        assert_eq!(delivery.changed, current != 7);
    }
}

#[test]
fn rejection_does_not_create_pending_and_same_version_failures_do_not_publish() {
    let mut gate = Gate::default();
    let rejected: anyhow::Result<Option<(u64, ())>> =
        gate.submit(gate.frame(5), Idle, 5, AppCommand::Start, |_, _| {
            anyhow::bail!("busy")
        });
    assert!(rejected.is_err() && gate.busy(Idle).is_none());
    let (id, ()) = gate
        .submit(
            gate.frame(5),
            Idle,
            5,
            AppCommand::Apply(Box::default()),
            |_, _| Ok(()),
        )
        .unwrap()
        .unwrap();
    let result = gate
        .finish(id, Idle, 5, Err(anyhow::anyhow!("failed")))
        .unwrap();
    assert!(!result.changed && result.same_visit);
    assert_eq!(result.result.unwrap_err().to_string(), "failed");
}

#[test]
fn busy_until_delivery_even_after_the_worker_releases_its_permit() {
    let mut gate = Gate::default();
    let frame = gate.frame(7);
    gate.submit(frame, Idle, 7, AppCommand::Start, |_, _| Ok(()))
        .unwrap()
        .unwrap();
    assert_eq!(gate.busy(Idle), Some(Starting));
    assert_eq!(gate.busy(Closing), Some(Closing));
    assert!(!gate.allows(frame, Idle, 7));
}

#[test]
fn returning_to_a_tab_or_replaying_a_same_revision_frame_is_not_a_new_click() {
    let mut gate = Gate::default();
    let old = gate.frame(7);
    gate.navigate();
    gate.navigate();
    assert!(!gate.allows(old, Idle, 7));
    let current = gate.frame(7);
    assert!(!gate.allows(current, Idle, 8));
    gate.invalidate();
    assert!(!gate.allows(current, Idle, 7));
    assert!(gate.allows(gate.frame(7), Idle, 7));
}

#[test]
fn only_an_edit_that_leaves_the_engines_alone_keeps_the_page() {
    use super::engines_stay;
    use proxyfilter_core::{AppConfig, EngineMode, RoutingRule};

    let old = AppConfig::default();
    let mut new = old.clone();
    new.rules.push(RoutingRule::default());
    assert!(engines_stay(&old, &new));
    new.active_engine = EngineMode::Tun;
    new.stacked_engines.clear();
    assert!(!engines_stay(&old, &new));
    let mut moved = old.clone();
    moved.mixed_listen_addr = "127.0.0.1:1".into();
    assert!(!engines_stay(&old, &moved));

    let mut gate = Gate::default();
    let (id, ()) = gate
        .submit(
            gate.frame(7),
            Idle,
            7,
            AppCommand::Apply(Box::default()),
            |_, _| Ok(()),
        )
        .unwrap()
        .unwrap();
    assert!(
        gate.swaps_engines(),
        "a new operation covers the page by default"
    );
    gate.keep_page();
    assert!(!gate.swaps_engines());
    // Controls stay shut while the page is up.
    assert!(!gate.allows(gate.frame(7), Idle, 7));
    gate.finish(id, Idle, 8, Ok(8)).unwrap();
    assert!(!gate.swaps_engines());
}
