//! Switch pre-check shared by the quick bar and the profiles page.

/// Profiles may only be switched while no editor draft or import preview is
/// open; returns the rejection reason, `None` when the switch may proceed.
pub(in crate::ui) fn switch_blocker(
    has_rule_draft: bool,
    has_node_draft: bool,
    has_pending_import: bool,
) -> Option<&'static str> {
    if has_rule_draft || has_node_draft || has_pending_import {
        Some("请先保存或放弃未完成的编辑或导入预览，再切换配置档案")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_blocker_rejects_drafts_and_pending_import() {
        assert_eq!(switch_blocker(false, false, false), None);
        assert!(switch_blocker(true, false, false).is_some());
        assert!(switch_blocker(false, true, false).is_some());
        assert!(switch_blocker(false, false, true).is_some());
        assert!(switch_blocker(true, true, true).is_some());
    }
}
