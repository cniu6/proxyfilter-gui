//! Shared enable/disable decision for every row and toolbar action, so the
//! list rows and the toolbar can never disagree about why a button is off.
use super::filter;
use crate::i18n::rules::list as tr;

/// Stable selection id for the built-in Default fallback rule row.
pub(super) use proxyfilter_core::DEFAULT_RULE_ID;

/// Row-level actions that need only a selection (no reorder context).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RowAction {
    Clone,
    Edit,
    Remove,
    Top,
    Up,
    Down,
    Bottom,
}

/// Inputs shared by the toolbar and the in-row reorder buttons.
#[derive(Debug, Clone, Copy)]
pub(super) struct ActionState {
    pub selected: bool,
    pub draft: bool,
    /// Full unfiltered order: no status filter, protocol filter or search.
    pub reorder_ok: bool,
    /// Selected rule sits at an evaluation-order boundary.
    pub first: bool,
    pub last: bool,
}

impl ActionState {
    /// Build the state for the currently selected rule on the visible list.
    pub(super) fn for_selection(
        app: &crate::ui::ProxyFilterApp,
        position: Option<usize>,
        total: usize,
        search: &str,
    ) -> Self {
        Self {
            selected: position.is_some(),
            draft: app.rule.is_some(),
            reorder_ok: filter::reorder_enabled(app.rule_filter, app.rule_screen.proto, search),
            first: position == Some(0),
            last: position.is_some_and(|pos| pos + 1 == total),
        }
    }
}

/// `None` = enabled; `Some(reason)` = disabled with this tooltip text.
pub(super) fn disabled_reason(state: &ActionState, action: RowAction) -> Option<&'static str> {
    if state.draft {
        return Some(tr::need_draft());
    }
    if !state.selected {
        return Some(tr::select_rule());
    }
    match action {
        RowAction::Clone | RowAction::Edit | RowAction::Remove => None,
        RowAction::Top | RowAction::Up | RowAction::Down | RowAction::Bottom => {
            if !state.reorder_ok {
                return Some(tr::clear_filter());
            }
            match action {
                RowAction::Top | RowAction::Up if state.first => Some(tr::first()),
                RowAction::Down | RowAction::Bottom if state.last => Some(tr::last()),
                _ => None,
            }
        }
    }
}

pub(super) fn disabled_reason_for(
    state: &ActionState,
    is_default: bool,
    action: RowAction,
) -> Option<&'static str> {
    if is_default && matches!(action, RowAction::Clone | RowAction::Remove) {
        return Some(tr::default_immutable());
    }
    disabled_reason(state, action)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::RuleFilter;
    use proxyfilter_core::TransportProtocol;

    fn state(selected: bool, first: bool, last: bool) -> ActionState {
        ActionState {
            selected,
            draft: false,
            reorder_ok: true,
            first,
            last,
        }
    }

    #[test]
    fn selection_and_draft_gate_every_action() {
        let none = state(false, false, false);
        for action in [
            RowAction::Clone,
            RowAction::Edit,
            RowAction::Remove,
            RowAction::Top,
            RowAction::Up,
            RowAction::Down,
            RowAction::Bottom,
        ] {
            assert_eq!(disabled_reason(&none, action), Some("请先选中一条规则"));
        }
        let draft = ActionState {
            draft: true,
            ..state(true, false, false)
        };
        assert_eq!(
            disabled_reason(&draft, RowAction::Edit),
            Some("请先保存或放弃当前草稿")
        );
        assert_eq!(
            disabled_reason(&draft, RowAction::Up),
            Some("请先保存或放弃当前草稿")
        );
    }

    #[test]
    fn boundary_rules_disable_the_matching_moves() {
        let first = state(true, true, false);
        assert_eq!(disabled_reason(&first, RowAction::Top), Some(tr::first()));
        assert_eq!(disabled_reason(&first, RowAction::Up), Some(tr::first()));
        assert_eq!(disabled_reason(&first, RowAction::Down), None);
        assert_eq!(disabled_reason(&first, RowAction::Bottom), None);
        let last = state(true, false, true);
        assert_eq!(disabled_reason(&last, RowAction::Down), Some(tr::last()));
        assert_eq!(disabled_reason(&last, RowAction::Bottom), Some(tr::last()));
        assert_eq!(disabled_reason(&last, RowAction::Top), None);
        assert_eq!(disabled_reason(&last, RowAction::Up), None);
        // A single rule is both boundaries at once.
        let only = state(true, true, true);
        for action in [
            RowAction::Top,
            RowAction::Up,
            RowAction::Down,
            RowAction::Bottom,
        ] {
            assert!(disabled_reason(&only, action).is_some());
        }
        // Middle rule: everything enabled.
        let mid = state(true, false, false);
        for action in [
            RowAction::Top,
            RowAction::Up,
            RowAction::Down,
            RowAction::Bottom,
        ] {
            assert_eq!(disabled_reason(&mid, action), None);
        }
    }

    #[test]
    fn filtering_blocks_reorder_but_not_row_actions() {
        let filtered = ActionState {
            reorder_ok: false,
            ..state(true, false, false)
        };
        assert_eq!(
            disabled_reason(&filtered, RowAction::Up),
            Some("请清除筛选与搜索后调序")
        );
        assert_eq!(disabled_reason(&filtered, RowAction::Clone), None);
        assert_eq!(disabled_reason(&filtered, RowAction::Remove), None);
    }

    #[test]
    fn reorder_enabled_covers_filter_proto_and_search() {
        assert!(filter::reorder_enabled(
            RuleFilter::All,
            TransportProtocol::Any,
            ""
        ));
        assert!(!filter::reorder_enabled(
            RuleFilter::Proxy,
            TransportProtocol::Any,
            ""
        ));
        assert!(!filter::reorder_enabled(
            RuleFilter::All,
            TransportProtocol::Tcp,
            ""
        ));
        assert!(!filter::reorder_enabled(
            RuleFilter::All,
            TransportProtocol::Any,
            " x "
        ));
    }

    #[test]
    fn default_rule_can_edit_and_reorder_but_cannot_clone_or_remove() {
        let mid = state(true, false, false);
        for allowed in [
            RowAction::Edit,
            RowAction::Top,
            RowAction::Up,
            RowAction::Down,
            RowAction::Bottom,
        ] {
            assert_eq!(disabled_reason_for(&mid, true, allowed), None);
        }
        assert_eq!(
            disabled_reason_for(&mid, true, RowAction::Clone),
            Some(tr::default_immutable())
        );
        assert_eq!(
            disabled_reason_for(&mid, true, RowAction::Remove),
            Some(tr::default_immutable())
        );
    }
}
