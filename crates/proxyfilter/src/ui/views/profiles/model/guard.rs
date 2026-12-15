//! Switch pre-check shared by the quick bar and the profiles page. The
//! rejection reason is a stable catalog key, never inferred from text.

/// Profiles may only be switched while no editor draft or import preview is
/// open; returns `true` when the switch must be refused.
pub(in crate::ui) fn switch_blocker(
    has_rule_draft: bool,
    has_node_draft: bool,
    has_pending_import: bool,
) -> bool {
    has_rule_draft || has_node_draft || has_pending_import
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_blocker_rejects_drafts_and_pending_import() {
        assert!(!switch_blocker(false, false, false));
        assert!(switch_blocker(true, false, false));
        assert!(switch_blocker(false, true, false));
        assert!(switch_blocker(false, false, true));
        assert!(switch_blocker(true, true, true));
    }
}
