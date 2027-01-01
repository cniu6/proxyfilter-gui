//! Behaviour contracts for the rules-page batch selection helpers.
//!
//! These tests compile against the intended `super::batch` module. The
//! implementation must keep selection keyed by stable rule IDs (never table
//! indexes) and must not mutate config when acting on unknown or absent IDs.

use super::batch::{
    apply_action, apply_assign_group, apply_dissolve_group, apply_drag_move_to, apply_drop_below,
    apply_enabled, apply_gather_after, apply_move, apply_move_to, apply_protocol, apply_remove,
    apply_rename_group, apply_tags_edit, apply_udp_action, row_key, BatchState, RowKey,
};
use proxyfilter_core::{
    evaluation_order_with_default, AppConfig, Move, OrderEntry, RoutingRule, RuleAction,
    TransportProtocol, DEFAULT_RULE_ID,
};
use std::collections::BTreeSet;

/// Stable synthetic IDs used by the existing rules tests. `DEFAULT_RULE_ID`
/// participates in ordering but is never a real removable rule.
const ORDER: [&str; 6] = [
    "rule-browser",
    "rule-editor",
    "rule-media",
    "rule-dns",
    "rule-sync",
    DEFAULT_RULE_ID,
];

fn rule(id: &str) -> RoutingRule {
    RoutingRule {
        id: id.into(),
        name: format!("rule-{id}"),
        priority: 0,
        enabled: true,
        processes: vec![],
        domains: vec![],
        cidrs: vec![],
        ports: vec![],
        protocol: TransportProtocol::Any,
        action: RuleAction::Block,
        via_nic: None,
        nic_missing_policy: Default::default(),
        udp_action: None,
        udp_egress: None,
        match_any_host: false,
        group: None,
        tags: vec![],
        hit_count: 0,
    }
}

fn config() -> AppConfig {
    AppConfig {
        rules: ORDER[..ORDER.len() - 1].iter().map(|id| rule(id)).collect(),
        ..AppConfig::default()
    }
}

const REVISION: u64 = 1;

fn state_with(ids: &[&str]) -> BatchState {
    let mut state = BatchState::default();
    state.revision = REVISION;
    for id in ids {
        state.toggle(id, false, &ORDER, REVISION);
    }
    state
}

fn ids_as_strings(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| (*id).to_owned()).collect()
}

fn evaluation_ids(cfg: &AppConfig) -> Vec<String> {
    evaluation_order_with_default(&cfg.rules, cfg.default_rule_priority)
        .into_iter()
        .map(|entry| match entry {
            OrderEntry::Rule(index) => cfg.rules[index].id.clone(),
            OrderEntry::Default => DEFAULT_RULE_ID.to_owned(),
        })
        .collect()
}

fn assert_selection(state: &BatchState, ids: &[&str]) {
    let mut sorted = ids_as_strings(ids);
    sorted.sort();
    sorted.dedup();
    let expected: BTreeSet<String> = sorted.iter().cloned().collect();
    assert_eq!(state.selected, expected);
    assert_eq!(state.selected_ids(), sorted);
    assert_eq!(state.len(), expected.len());
    assert_eq!(state.is_empty(), expected.is_empty());
}

#[test]
fn shift_selects_contiguous_ranges_in_both_directions_and_repeats() {
    let mut state = state_with(&["rule-editor"]);
    assert_eq!(state.anchor(), Some("rule-editor"));

    state.toggle("rule-dns", true, &ORDER, REVISION);
    assert_selection(&state, &["rule-editor", "rule-media", "rule-dns"]);
    // A repeated shift-click keeps the original anchor and only grows the range.
    state.toggle("rule-sync", true, &ORDER, REVISION);
    assert_selection(
        &state,
        &["rule-editor", "rule-media", "rule-dns", "rule-sync"],
    );

    let mut backward = state_with(&["rule-sync"]);
    backward.toggle("rule-browser", true, &ORDER, REVISION);
    assert_selection(
        &backward,
        &[
            "rule-browser",
            "rule-editor",
            "rule-media",
            "rule-dns",
            "rule-sync",
        ],
    );
    assert_eq!(backward.anchor(), Some("rule-sync"));
}

#[test]
fn plain_click_toggles_idempotently_and_moves_anchor() {
    let mut state = BatchState::default();
    assert!(state.is_empty());
    assert_eq!(state.anchor(), None);

    state.toggle("rule-media", true, &ORDER, REVISION);
    assert_selection(&state, &["rule-media"]);
    assert_eq!(state.anchor(), Some("rule-media"));

    state.toggle("rule-media", false, &ORDER, REVISION);
    assert!(state.is_empty());
    assert_eq!(state.anchor(), Some("rule-media"));

    state.toggle("rule-browser", false, &ORDER, REVISION);
    state.toggle("rule-browser", false, &ORDER, REVISION);
    assert_selection(&state, &[]);
    assert_eq!(state.anchor(), Some("rule-browser"));

    // Shift without a usable anchor behaves like a plain click.
    state.clear();
    assert_eq!(state.anchor(), None);
    state.toggle("rule-dns", true, &ORDER, REVISION);
    assert_selection(&state, &["rule-dns"]);
    state.toggle("rule-sync", true, &[], REVISION);
    assert_selection(&state, &["rule-dns", "rule-sync"]);
}

#[test]
fn select_and_clear_visible_only_affect_the_listed_ids() {
    let mut state = state_with(&["rule-editor", "rule-sync"]);
    let visible = &ORDER[..3];

    state.select_visible(visible, REVISION);
    assert_selection(
        &state,
        &["rule-browser", "rule-editor", "rule-media", "rule-sync"],
    );
    // Union semantics: selecting visible rows does not drop hidden selections.
    state.toggle("rule-sync", false, &ORDER, REVISION);
    state.select_visible(visible, REVISION);
    assert_selection(&state, &["rule-browser", "rule-editor", "rule-media"]);

    state.clear_visible(visible);
    assert_selection(&state, &[]);

    let mut selected = state_with(&["rule-browser", "rule-media", "rule-dns"]);
    selected.clear_visible(&ORDER[1..4]);
    assert_selection(&selected, &["rule-browser"]);
}

#[test]
fn retain_visible_drops_hidden_ids_and_clear_empties_the_selection() {
    let mut state = state_with(&["rule-editor", "rule-media", "rule-sync"]);
    state.retain_visible(&ORDER[1..4]);
    assert_selection(&state, &["rule-editor", "rule-media"]);
    assert!(state.is_selected("rule-editor"));
    assert!(!state.is_selected("rule-sync"));

    state.retain_visible(&[]);
    assert!(state.is_empty());
    assert!(state.selected_ids().is_empty());

    state.toggle("rule-dns", false, &ORDER, REVISION);
    state.clear();
    assert_selection(&state, &[]);
}

#[test]
fn duplicate_and_unknown_ids_are_kept_once_and_toggle_cleanly() {
    let mut state = BatchState::default();
    state.select_visible(&["rule-media", "rule-media"], REVISION);
    assert_selection(&state, &["rule-media"]);

    state.toggle("rule-media", false, &[ORDER[2], ORDER[2]], REVISION);
    assert!(state.is_empty());

    // Plain click tracks the ID even when it is not in the visible order;
    // config actions below verify such IDs never affect saved rules.
    state.toggle("not-a-real-rule", false, &ORDER, REVISION);
    assert_selection(&state, &["not-a-real-rule"]);

    let mut cfg = config();
    assert_eq!(
        apply_enabled(&mut cfg, &ids_as_strings(&["ghost"]), false),
        0
    );
    assert!(cfg.rules.iter().all(|rule| rule.enabled));
    assert_eq!(apply_remove(&mut cfg, &ids_as_strings(&["ghost"])), 0);
    assert_eq!(
        apply_move_to(&mut cfg, &ids_as_strings(&["ghost"]), "rule-media"),
        0
    );
    assert_eq!(cfg.rules.len(), ORDER.len() - 1);
}

#[test]
fn apply_enable_and_disable_only_change_matching_rules() {
    let mut cfg = config();
    let targets = ids_as_strings(&["rule-editor", "rule-dns"]);
    cfg.rules[1].enabled = false;
    cfg.rules[3].enabled = false;

    assert_eq!(apply_enabled(&mut cfg, &targets, true), 2);
    assert!(cfg.rules.iter().all(|rule| rule.enabled));

    assert_eq!(apply_enabled(&mut cfg, &targets, false), 2);
    let enabled: Vec<(&str, bool)> = cfg
        .rules
        .iter()
        .map(|rule| (rule.id.as_str(), rule.enabled))
        .collect();
    assert_eq!(
        enabled,
        [
            ("rule-browser", true),
            ("rule-editor", false),
            ("rule-media", true),
            ("rule-dns", false),
            ("rule-sync", true),
        ]
    );
    // Repeating the same operation is a no-op, not an error or double count.
    assert_eq!(apply_enabled(&mut cfg, &targets, false), 0);
}

#[test]
fn apply_remove_keeps_unselected_rules_and_the_default_rule() {
    let mut cfg = config();
    let targets = ids_as_strings(&["rule-media", DEFAULT_RULE_ID, "rule-sync"]);
    assert_eq!(apply_remove(&mut cfg, &targets), 2);
    let remaining: Vec<&str> = cfg.rules.iter().map(|rule| rule.id.as_str()).collect();
    assert_eq!(remaining, ["rule-browser", "rule-editor", "rule-dns"]);
    // The built-in default is not a real rule and cannot be deleted twice.
    assert_eq!(
        apply_remove(&mut cfg, &ids_as_strings(&[DEFAULT_RULE_ID])),
        0
    );
    assert_eq!(cfg.rules.len(), 3);
}

#[test]
fn apply_move_preserves_relative_order_of_the_selected_group() {
    // Contract: a repeated single-step move keeps the group contiguous and
    // preserves its relative evaluation order.
    let mut cfg = config();
    let targets = ids_as_strings(&["rule-browser", "rule-media", "rule-sync"]);

    assert_eq!(apply_move(&mut cfg, &targets, Move::Bottom), 3);
    assert_eq!(
        evaluation_ids(&cfg),
        [
            "rule-editor",
            "rule-dns",
            "rule-browser",
            "rule-media",
            "rule-sync",
            DEFAULT_RULE_ID,
        ]
    );

    let mut cfg = config();
    assert_eq!(apply_move(&mut cfg, &targets, Move::Top), 3);
    assert_eq!(
        evaluation_ids(&cfg),
        [
            "rule-browser",
            "rule-media",
            "rule-sync",
            "rule-editor",
            "rule-dns",
            DEFAULT_RULE_ID,
        ]
    );
    // At a boundary, nothing moves and no rule is renumbered.
    let before = evaluation_ids(&cfg);
    assert_eq!(apply_move(&mut cfg, &targets, Move::Top), 0);
    assert_eq!(evaluation_ids(&cfg), before);
}

#[test]
fn apply_move_to_targets_a_row_outside_the_group() {
    let mut cfg = config();
    let targets = ids_as_strings(&["rule-browser", "rule-media", "rule-sync"]);

    assert_eq!(apply_move_to(&mut cfg, &targets, "rule-dns"), 3);
    assert_eq!(
        evaluation_ids(&cfg),
        [
            "rule-editor",
            "rule-browser",
            "rule-media",
            "rule-sync",
            "rule-dns",
            DEFAULT_RULE_ID,
        ]
    );

    // A target inside the group would split or duplicate it; refuse it.
    let before = evaluation_ids(&cfg);
    assert_eq!(apply_move_to(&mut cfg, &targets, "rule-media"), 0);
    assert_eq!(evaluation_ids(&cfg), before);
    // A missing target is likewise a no-op.
    assert_eq!(apply_move_to(&mut cfg, &targets, "ghost"), 0);
    assert_eq!(evaluation_ids(&cfg), before);
}

#[test]
fn a_dragged_selection_lands_below_the_row_it_was_dropped_on() {
    let mut cfg = config();
    // Initial: [rule-browser, rule-editor, rule-media, rule-dns, rule-sync, __default__]
    let top_two = ids_as_strings(&["rule-browser", "rule-editor"]);
    // Adjacent downward drag onto `rule-media` must place `[rule-browser, rule-editor]`
    // AFTER `rule-media` (where the bottom drop border renders), not no-op.
    assert_eq!(
        apply_drag_move_to(&mut cfg, "rule-browser", "rule-media", &top_two),
        2
    );
    assert_eq!(
        evaluation_ids(&cfg),
        [
            "rule-media",
            "rule-browser",
            "rule-editor",
            "rule-dns",
            "rule-sync",
            DEFAULT_RULE_ID,
        ]
    );

    // Dragging downward onto the last user rule (`rule-sync`) places them after `rule-sync`
    // while keeping trailing `__default__` at the bottom.
    assert_eq!(
        apply_drag_move_to(&mut cfg, "rule-editor", "rule-sync", &top_two),
        2
    );
    assert_eq!(
        evaluation_ids(&cfg),
        [
            "rule-media",
            "rule-dns",
            "rule-sync",
            "rule-browser",
            "rule-editor",
            DEFAULT_RULE_ID,
        ]
    );

    // Dragging upward onto `rule-dns` also places them BELOW it.
    assert_eq!(
        apply_drag_move_to(&mut cfg, "rule-browser", "rule-dns", &top_two),
        2
    );
    assert_eq!(
        evaluation_ids(&cfg),
        [
            "rule-media",
            "rule-dns",
            "rule-browser",
            "rule-editor",
            "rule-sync",
            DEFAULT_RULE_ID,
        ]
    );
}

#[test]
fn one_step_batch_order_is_stable_and_never_hides_a_rule_below_fallback() {
    let mut cfg = config();
    let ids = ids_as_strings(&["rule-editor", "rule-media"]);
    apply_move(&mut cfg, &ids, Move::Down);
    assert_eq!(
        evaluation_ids(&cfg),
        [
            "rule-browser",
            "rule-dns",
            "rule-editor",
            "rule-media",
            "rule-sync",
            DEFAULT_RULE_ID
        ]
    );
    apply_move(&mut cfg, &ids, Move::Down);
    assert_eq!(apply_move(&mut cfg, &ids, Move::Down), 0);
    assert_eq!(evaluation_ids(&cfg).last().unwrap(), DEFAULT_RULE_ID);
}

#[test]
fn hidden_or_changed_selection_invalidates_pending_delete() {
    let mut state = state_with(&["rule-media", "rule-editor"]);
    state.request_delete();
    state.retain_visible(&["rule-editor"]);
    assert!(state.take_delete().is_none());
    state.request_delete();
    state.toggle("rule-media", false, &ORDER, REVISION);
    assert!(state.take_delete().is_none());

    // Shift-clicking across an elevated Default rule must never select DEFAULT_RULE_ID.
    let with_default = ["rule-browser", DEFAULT_RULE_ID, "rule-editor"];
    let mut range_state = BatchState::default();
    range_state.toggle("rule-browser", false, &with_default, REVISION);
    range_state.toggle("rule-editor", true, &with_default, REVISION);
    assert!(range_state.selected.contains("rule-browser"));
    assert!(range_state.selected.contains("rule-editor"));
    assert!(!range_state.selected.contains(DEFAULT_RULE_ID));
}

#[test]
fn changing_selection_from_pending_delete_to_a_different_id_cancels_confirmation() {
    let mut state = state_with(&["rule-media", "rule-editor"]);
    state.request_delete();
    // Same count, different set: the confirmation must not delete the new row.
    state.toggle("rule-media", false, &ORDER, REVISION);
    state.toggle("rule-dns", false, &ORDER, REVISION);
    assert!(state.pending_delete().is_none());
    assert_eq!(state.selected_ids(), ["rule-dns", "rule-editor"]);
}

#[test]
fn keyboard_row_activation_only_claims_selection_and_modified_move_keys() {
    assert_eq!(row_key("space", false, false), RowKey::Toggle);
    assert_eq!(row_key(" ", false, false), RowKey::Toggle);
    assert_eq!(
        row_key("up", true, false),
        RowKey::ClearFilterAndMove(Move::Up)
    );
    assert_eq!(
        row_key("down", true, false),
        RowKey::ClearFilterAndMove(Move::Down)
    );
    assert_eq!(row_key("up", false, false), RowKey::None);
    assert_eq!(row_key("down", false, true), RowKey::None);
    assert_eq!(row_key("enter", true, false), RowKey::None);
    assert_eq!(row_key("space", true, false), RowKey::None);
}

#[test]
fn selecting_an_id_rejects_selection_from_another_config_revision() {
    let mut state = state_with(&["rule-media"]);
    state.toggle("rule-editor", false, &ORDER, REVISION + 1);
    assert_selection(&state, &["rule-editor"]);
    assert_eq!(state.revision, REVISION + 1);
}

#[test]
fn assign_group_updates_only_selected_real_rules() {
    let mut cfg = config();
    let changed = apply_assign_group(
        &mut cfg,
        &[
            "rule-media".to_owned(),
            proxyfilter_core::DEFAULT_RULE_ID.to_owned(),
        ],
        Some("Media".into()),
    );
    assert_eq!(changed, 1);
    assert_eq!(
        cfg.rules
            .iter()
            .find(|r| r.id == "rule-media")
            .and_then(|r| r.group.as_deref()),
        Some("Media")
    );
    let cleared = apply_assign_group(&mut cfg, &["rule-media".to_owned()], None);
    assert_eq!(cleared, 1);
    assert!(cfg
        .rules
        .iter()
        .find(|r| r.id == "rule-media")
        .unwrap()
        .group
        .is_none());
}

#[test]
fn batch_action_udp_protocol_tags_and_group_ops_preserve_invariants() {
    let mut cfg = config();
    let targets = ids_as_strings(&["rule-browser", "rule-editor", DEFAULT_RULE_ID]);
    // Set via_nic on proxied rule; switching to Block must clear via_nic.
    cfg.rules[0].action = RuleAction::Proxy("n1".into());
    cfg.rules[0].via_nic = Some("nic-1".into());
    cfg.rules[1].action = RuleAction::Proxy("n1".into());
    cfg.rules[1].via_nic = Some("nic-1".into());
    cfg.rules[1].udp_action = Some(RuleAction::Proxy("n2".into()));

    assert_eq!(apply_action(&mut cfg, &targets, &RuleAction::Block), 2);
    assert_eq!(cfg.rules[0].action, RuleAction::Block);
    assert!(cfg.rules[0].via_nic.is_none());
    // rule-editor still has a proxied udp_action, so via_nic stays valid.
    assert_eq!(cfg.rules[1].via_nic.as_deref(), Some("nic-1"));

    // Switching rule-editor to TCP clears udp_action and dangling via_nic.
    assert_eq!(
        apply_protocol(
            &mut cfg,
            &ids_as_strings(&["rule-editor"]),
            TransportProtocol::Tcp
        ),
        1
    );
    assert!(cfg.rules[1].udp_action.is_none());
    assert!(cfg.rules[1].via_nic.is_none());

    // apply_udp_action skips non-Any rules cleanly.
    let (changed, skipped) = apply_udp_action(
        &mut cfg,
        &ids_as_strings(&["rule-browser", "rule-editor"]),
        Some(&RuleAction::Direct),
    );
    assert_eq!((changed, skipped), (1, 1));
    assert_eq!(cfg.rules[0].udp_action, Some(RuleAction::Direct));

    // Tags add/remove deduplicates case-insensitively and preserves existing tags.
    cfg.rules[0].tags = vec!["AI".into(), "Keep".into()];
    let (changed, skipped) = apply_tags_edit(
        &mut cfg,
        &ids_as_strings(&["rule-browser", "rule-media"]),
        &["ai".into(), "Work".into()],
        &["keep".into()],
    );
    assert_eq!((changed, skipped), (2, 0));
    assert_eq!(cfg.rules[0].tags, vec!["AI", "Work"]);
    assert_eq!(cfg.rules[2].tags, vec!["ai", "Work"]);

    // Rename & dissolve group across all matching rules.
    assert_eq!(
        apply_assign_group(
            &mut cfg,
            &ids_as_strings(&["rule-browser", "rule-media"]),
            Some("Old".into())
        ),
        2
    );
    assert_eq!(apply_rename_group(&mut cfg, "Old", " New "), 2);
    assert_eq!(cfg.rules[0].group.as_deref(), Some("New"));
    assert_eq!(cfg.rules[2].group.as_deref(), Some("New"));
    assert_eq!(apply_dissolve_group(&mut cfg, "New"), 2);
    assert!(cfg.rules[0].group.is_none() && cfg.rules[2].group.is_none());

    // invert_visible flips only visible non-default rules.
    let mut state = state_with(&["rule-browser"]);
    state.invert_visible(&ORDER, REVISION);
    assert_selection(
        &state,
        &["rule-editor", "rule-media", "rule-dns", "rule-sync"],
    );
}

#[test]
fn dropping_onto_a_group_header_puts_the_rows_behind_its_last_member() {
    let mut cfg = config();
    // Initial: [rule-browser, rule-editor, rule-media, rule-dns, rule-sync, __default__]
    let picked = ids_as_strings(&["rule-dns", "rule-sync"]);
    assert_eq!(apply_gather_after(&mut cfg, "rule-editor", &picked), 2);
    assert_eq!(
        evaluation_ids(&cfg),
        [
            "rule-browser",
            "rule-editor",
            "rule-dns",
            "rule-sync",
            "rule-media",
            DEFAULT_RULE_ID,
        ]
    );
}

#[test]
fn a_header_drop_gathers_rows_even_when_the_last_member_is_one_of_them() {
    let mut cfg = config();
    // `rule-editor` is the group's last member and is selected together with
    // `rule-sync` further down.
    let picked = ids_as_strings(&["rule-editor", "rule-sync"]);
    apply_gather_after(&mut cfg, "rule-editor", &picked);
    assert_eq!(
        evaluation_ids(&cfg),
        [
            "rule-browser",
            "rule-editor",
            "rule-sync",
            "rule-media",
            "rule-dns",
            DEFAULT_RULE_ID,
        ]
    );
}

#[test]
fn one_dragged_rule_lands_below_its_target_in_both_directions() {
    let mut cfg = config();
    // Initial: [rule-browser, rule-editor, rule-media, rule-dns, rule-sync, __default__]
    assert!(apply_drop_below(&mut cfg, "rule-dns", "rule-browser").unwrap());
    assert_eq!(
        evaluation_ids(&cfg)[..3],
        ["rule-browser", "rule-dns", "rule-editor"]
    );
    assert!(apply_drop_below(&mut cfg, "rule-browser", "rule-editor").unwrap());
    assert_eq!(
        evaluation_ids(&cfg)[..3],
        ["rule-dns", "rule-editor", "rule-browser"]
    );
    // Onto the row right above it: it is there already.
    assert!(!apply_drop_below(&mut cfg, "rule-editor", "rule-dns").unwrap());
}
