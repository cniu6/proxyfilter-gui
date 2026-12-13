use super::Gate;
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
fn busy_until_delivery_even_after_the_worker_releases_its_permit() {
    let mut gate = Gate::default();
    let frame = gate.frame(7);
    gate.pending = Some(Starting);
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
