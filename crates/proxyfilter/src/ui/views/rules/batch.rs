//! Batch selection for the rules table.
//!
//! Selection is keyed by stable rule IDs, never by row indexes: filters,
//! sorting and live hit counts may reorder or hide rows at any time. Actions
//! only touch rules the user can currently see, and the built-in Default
//! rule may be reordered but never removed as if it were a saved rule.

use proxyfilter_core::{
    model::{normalize_tags, valid_group, valid_tags},
    AppConfig, Move, RuleAction, TransportProtocol, DEFAULT_RULE_ID,
};
use std::collections::{BTreeSet, HashSet};

/// Selection and shift-anchor for batch actions on the rules page.
#[derive(Debug, Clone, Default)]
pub(in crate::ui) struct BatchState {
    pub(in crate::ui) selected: BTreeSet<String>,
    anchor: Option<String>,
    pub(super) revision: u64,
    /// Pending batch delete: a second confirmation is required before any
    /// config transaction. IDs are captured at confirm time and rechecked.
    pending_delete: Option<Vec<String>>,
}

impl BatchState {
    pub(in crate::ui) fn revision_mismatch(&self, revision: u64) -> bool {
        self.revision != revision
    }

    /// Plain click toggles one rule and moves the anchor; shift-click selects
    /// the contiguous range in the currently displayed order, keeping the
    /// original anchor so repeated ranges grow from the same starting point.
    pub(in crate::ui) fn toggle(&mut self, id: &str, shift: bool, ordered: &[&str], revision: u64) {
        if self.revision != revision {
            self.clear();
            self.revision = revision;
        }
        self.cancel_delete();
        if shift {
            if let Some(anchor) = self.anchor.as_deref() {
                if let (Some(a), Some(b)) = (
                    ordered.iter().position(|k| *k == anchor),
                    ordered.iter().position(|k| *k == id),
                ) {
                    let (start, end) = if a <= b { (a, b) } else { (b, a) };
                    for key in &ordered[start..=end] {
                        if *key != DEFAULT_RULE_ID {
                            self.selected.insert((*key).to_owned());
                        }
                    }
                    return;
                }
            }
        }
        if id == DEFAULT_RULE_ID {
            return;
        }
        if !self.selected.remove(id) {
            self.selected.insert(id.to_owned());
        }
        self.anchor = Some(id.to_owned());
    }

    /// Union the currently listed IDs into the selection (全选筛选结果).
    pub(in crate::ui) fn select_visible(&mut self, ordered: &[&str], revision: u64) {
        if self.revision != revision {
            self.clear();
            self.revision = revision;
        }
        self.cancel_delete();
        self.selected.extend(
            ordered
                .iter()
                .filter(|id| **id != DEFAULT_RULE_ID)
                .map(|id| (*id).to_owned()),
        );
    }

    /// Remove the currently listed IDs from the selection.
    pub(in crate::ui) fn clear_visible(&mut self, ordered: &[&str]) {
        for id in ordered {
            self.selected.remove(*id);
        }
        if self.anchor.as_deref().is_some_and(|a| ordered.contains(&a)) {
            self.anchor = None;
        }
        self.cancel_delete();
    }

    /// Flip selection state for every visible non-default rule.
    pub(in crate::ui) fn invert_visible(&mut self, ordered: &[&str], revision: u64) {
        if self.revision != revision {
            self.clear();
            self.revision = revision;
        }
        self.cancel_delete();
        for id in ordered {
            if *id == DEFAULT_RULE_ID {
                continue;
            }
            if !self.selected.remove(*id) {
                self.selected.insert((*id).to_owned());
            }
        }
        if self
            .anchor
            .as_deref()
            .is_some_and(|a| !self.selected.contains(a))
        {
            self.anchor = None;
        }
    }

    /// After a filter change or a config save, act only on still-visible rows.
    pub(in crate::ui) fn retain_visible(&mut self, ordered: &[&str]) {
        let visible: std::collections::HashSet<_> = ordered.iter().copied().collect();
        self.selected.retain(|id| visible.contains(id.as_str()));
        if self
            .anchor
            .as_deref()
            .is_some_and(|a| !ordered.contains(&a))
        {
            self.anchor = None;
        }
        if self.pending_delete.as_ref().is_some_and(|ids| {
            ids.len() != self.selected.len() || !ids.iter().all(|id| self.selected.contains(id))
        }) {
            self.cancel_delete();
        }
    }

    /// Leaving the page or switching profiles forgets everything.
    pub(in crate::ui) fn clear(&mut self) {
        self.clear_selection();
        self.revision = 0;
    }

    /// Keep the pinned revision while forgetting the selection, e.g. after a
    /// successful publication that only invalidates row ids, not the session.
    pub(in crate::ui) fn clear_selection(&mut self) {
        self.selected.clear();
        self.anchor = None;
        self.pending_delete = None;
    }

    pub(in crate::ui) fn selected_ids(&self) -> Vec<String> {
        self.selected.iter().cloned().collect()
    }

    pub(in crate::ui) fn is_selected(&self, id: &str) -> bool {
        self.selected.contains(id)
    }

    pub(in crate::ui) fn len(&self) -> usize {
        self.selected.len()
    }

    pub(in crate::ui) fn is_empty(&self) -> bool {
        self.selected.is_empty()
    }

    #[cfg(test)]
    pub(in crate::ui) fn anchor(&self) -> Option<&str> {
        self.anchor.as_deref()
    }

    pub(in crate::ui) fn pending_delete(&self) -> Option<&[String]> {
        self.pending_delete.as_deref()
    }

    pub(in crate::ui) fn request_delete(&mut self) {
        if !self.selected.is_empty() {
            self.pending_delete = Some(self.selected_ids());
        }
    }

    pub(in crate::ui) fn cancel_delete(&mut self) {
        self.pending_delete = None;
    }

    pub(in crate::ui) fn take_delete(&mut self) -> Option<Vec<String>> {
        self.pending_delete.take()
    }
}

/// Assign or clear the visual `group` on every listed non-default rule.
/// Invalid non-empty group names leave the configuration untouched.
pub(in crate::ui) fn apply_assign_group(
    cfg: &mut AppConfig,
    ids: &[String],
    group: Option<String>,
) -> usize {
    let normalized = match group {
        Some(raw) => {
            let trimmed = raw.trim().to_owned();
            if trimmed.is_empty() {
                None
            } else if !valid_group(&trimmed) {
                return 0;
            } else {
                Some(trimmed)
            }
        }
        None => None,
    };
    let selected: HashSet<_> = ids.iter().collect();
    let mut changed = 0;
    for rule in &mut cfg.rules {
        if rule.id != DEFAULT_RULE_ID && selected.contains(&rule.id) && rule.group != normalized {
            rule.group.clone_from(&normalized);
            changed += 1;
        }
    }
    changed
}

fn is_proxied(action: &RuleAction) -> bool {
    matches!(
        action,
        RuleAction::Proxy(_) | RuleAction::AdaptiveGroup { .. }
    )
}

/// Whether either side still dials a proxy through `via_nic`.
fn uses_via_nic(rule: &proxyfilter_core::RoutingRule) -> bool {
    is_proxied(&rule.action)
        || (rule.udp_egress.is_none() && rule.udp_action.as_ref().is_some_and(is_proxied))
}

/// Apply a primary exit action to every listed non-default rule, clearing
/// `via_nic` whenever neither TCP nor UDP action remains proxied so the
/// resulting profile stays valid.
pub(in crate::ui) fn apply_action(
    cfg: &mut AppConfig,
    ids: &[String],
    action: &RuleAction,
) -> usize {
    let selected: HashSet<_> = ids.iter().collect();
    let mut changed = 0;
    for rule in &mut cfg.rules {
        if rule.id == DEFAULT_RULE_ID || !selected.contains(&rule.id) {
            continue;
        }
        let mut updated = false;
        if &rule.action != action {
            rule.action = action.clone();
            updated = true;
        }
        rule.prune_udp_egress();
        if rule.via_nic.is_some() && !uses_via_nic(rule) {
            rule.via_nic = None;
            updated = true;
        }
        if updated {
            changed += 1;
        }
    }
    changed
}

/// Apply or clear `udp_action` on every listed non-default rule that uses
/// `TransportProtocol::Any`. Returns `(changed, skipped_non_any)`.
#[cfg_attr(not(test), allow(dead_code))]
pub(in crate::ui) fn apply_udp_action(
    cfg: &mut AppConfig,
    ids: &[String],
    udp_action: Option<&RuleAction>,
) -> (usize, usize) {
    let selected: HashSet<_> = ids.iter().collect();
    let mut changed = 0;
    let mut skipped = 0;
    for rule in &mut cfg.rules {
        if rule.id == DEFAULT_RULE_ID || !selected.contains(&rule.id) {
            continue;
        }
        if rule.protocol != TransportProtocol::Any {
            skipped += 1;
            continue;
        }
        let mut updated = false;
        if rule.udp_action.as_ref() != udp_action {
            rule.udp_action = udp_action.cloned();
            updated = true;
        }
        rule.prune_udp_egress();
        if rule.via_nic.is_some() && !uses_via_nic(rule) {
            rule.via_nic = None;
            updated = true;
        }
        if updated {
            changed += 1;
        }
    }
    (changed, skipped)
}

/// Change transport protocol across selected non-default rules. Switching away
/// from `Any` clears any per-rule `udp_action` (and dangling `via_nic`) so the
/// config invariant holds.
pub(in crate::ui) fn apply_protocol(
    cfg: &mut AppConfig,
    ids: &[String],
    protocol: TransportProtocol,
) -> usize {
    let selected: HashSet<_> = ids.iter().collect();
    let mut changed = 0;
    for rule in &mut cfg.rules {
        if rule.id == DEFAULT_RULE_ID || !selected.contains(&rule.id) {
            continue;
        }
        let mut updated = false;
        if rule.protocol != protocol {
            rule.protocol = protocol;
            updated = true;
        }
        if protocol != TransportProtocol::Any && rule.udp_action.is_some() {
            rule.udp_action = None;
            updated = true;
        }
        rule.prune_udp_egress();
        if rule.via_nic.is_some() && !uses_via_nic(rule) {
            rule.via_nic = None;
            updated = true;
        }
        if updated {
            changed += 1;
        }
    }
    changed
}

/// Add and/or remove tags across selected non-default rules, normalizing and
/// keeping case-insensitive uniqueness. Returns `(changed, skipped_invalid)`.
pub(in crate::ui) fn apply_tags_edit(
    cfg: &mut AppConfig,
    ids: &[String],
    add: &[String],
    remove: &[String],
) -> (usize, usize) {
    let selected: HashSet<_> = ids.iter().collect();
    let add_norm = normalize_tags(add.iter().cloned());
    let remove_keys: HashSet<String> = remove
        .iter()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let mut changed = 0;
    let mut skipped = 0;
    for rule in &mut cfg.rules {
        if rule.id == DEFAULT_RULE_ID || !selected.contains(&rule.id) {
            continue;
        }
        let mut next: Vec<String> = rule
            .tags
            .iter()
            .filter(|t| !remove_keys.contains(&t.to_lowercase()))
            .cloned()
            .collect();
        next.extend(add_norm.iter().cloned());
        let next = normalize_tags(next);
        if !valid_tags(&next) {
            skipped += 1;
            continue;
        }
        if next != rule.tags {
            rule.tags = next;
            changed += 1;
        }
    }
    (changed, skipped)
}

/// Rename a group across all rules belonging to `old_name`.
pub(in crate::ui) fn apply_rename_group(
    cfg: &mut AppConfig,
    old_name: &str,
    new_name: &str,
) -> usize {
    let target = new_name.trim();
    if old_name == target || !valid_group(target) {
        return 0;
    }
    let mut changed = 0;
    for rule in &mut cfg.rules {
        if rule.id != DEFAULT_RULE_ID && rule.group.as_deref() == Some(old_name) {
            rule.group = Some(target.to_owned());
            changed += 1;
        }
    }
    changed
}

/// Remove the group label from all rules belonging to `group_name` without
/// deleting any rule.
pub(in crate::ui) fn apply_dissolve_group(cfg: &mut AppConfig, group_name: &str) -> usize {
    let mut changed = 0;
    for rule in &mut cfg.rules {
        if rule.id != DEFAULT_RULE_ID && rule.group.as_deref() == Some(group_name) {
            rule.group = None;
            changed += 1;
        }
    }
    changed
}

/// Set `enabled` on every listed ID that is a real rule. Returns how many
/// rules actually changed; unknown IDs and the Default rule are ignored.
pub(in crate::ui) fn apply_enabled(cfg: &mut AppConfig, ids: &[String], enabled: bool) -> usize {
    let selected: std::collections::HashSet<_> = ids.iter().collect();
    let mut changed = 0;
    for rule in &mut cfg.rules {
        if selected.contains(&rule.id) && rule.enabled != enabled {
            rule.enabled = enabled;
            changed += 1;
        }
    }
    changed
}

/// Remove only selected real rules. The built-in Default row is never removed.
pub(in crate::ui) fn apply_remove(cfg: &mut AppConfig, ids: &[String]) -> usize {
    let selected: std::collections::HashSet<_> = ids.iter().collect();
    let before = cfg.rules.len();
    cfg.rules
        .retain(|rule| rule.id == DEFAULT_RULE_ID || !selected.contains(&rule.id));
    before - cfg.rules.len()
}

pub(in crate::ui) fn apply_move(cfg: &mut AppConfig, ids: &[String], how: Move) -> usize {
    proxyfilter_core::move_selection(&mut cfg.rules, &mut cfg.default_rule_priority, ids, Ok(how))
}

pub(in crate::ui) fn apply_move_to(cfg: &mut AppConfig, ids: &[String], to_id: &str) -> usize {
    proxyfilter_core::move_selection(
        &mut cfg.rules,
        &mut cfg.default_rule_priority,
        ids,
        Err(to_id),
    )
}

/// Drop a dragged selection right below `to_id`, where the line is drawn; a
/// trailing fallback stays last.
pub(in crate::ui) fn apply_drag_move_to(
    cfg: &mut AppConfig,
    dragged: &str,
    to_id: &str,
    ids: &[String],
) -> usize {
    if dragged == to_id || ids.iter().any(|id| id == to_id) {
        return 0;
    }
    apply_gather_after(cfg, to_id, ids)
}

/// Drop one entry, a rule or the fallback, right below `to_id`.
pub(in crate::ui) fn apply_drop_below(
    cfg: &mut AppConfig,
    dragged: &str,
    to_id: &str,
) -> anyhow::Result<bool> {
    use proxyfilter_core::{evaluation_order_with_default, OrderEntry};
    let order: Vec<String> = evaluation_order_with_default(&cfg.rules, cfg.default_rule_priority)
        .iter()
        .map(|entry| match entry {
            OrderEntry::Default => DEFAULT_RULE_ID.to_owned(),
            OrderEntry::Rule(idx) => cfg.rules[*idx].id.clone(),
        })
        .collect();
    let at = |id: &str| order.iter().position(|x| x == id);
    // `move_entry_to` takes the slot of its target: going down that is below
    // `to_id`, going up it is the slot of the entry after `to_id`. An id that
    // is gone is passed through, for the core to report.
    let target = match (at(dragged), at(to_id)) {
        (Some(from), Some(to)) if from > to => order[to + 1].as_str(),
        _ => to_id,
    };
    proxyfilter_core::move_entry_to(
        &mut cfg.rules,
        &mut cfg.default_rule_priority,
        dragged,
        target,
    )
}

/// Bring `ids` together right behind `anchor` in evaluation order, keeping
/// their order; `anchor` may be one of them. The trailing fallback stays last.
pub(in crate::ui) fn apply_gather_after(
    cfg: &mut AppConfig,
    anchor: &str,
    ids: &[String],
) -> usize {
    use proxyfilter_core::{evaluation_order_with_default, OrderEntry};
    let selected: std::collections::HashSet<&str> = ids.iter().map(String::as_str).collect();
    let order = evaluation_order_with_default(&cfg.rules, cfg.default_rule_priority);
    let entry_id = |entry: &OrderEntry| -> &str {
        match entry {
            OrderEntry::Default => DEFAULT_RULE_ID,
            OrderEntry::Rule(idx) => cfg.rules[*idx].id.as_str(),
        }
    };
    let Some(at) = order.iter().position(|e| entry_id(e) == anchor) else {
        return 0;
    };
    let end = order.len() - usize::from(order.last() == Some(&OrderEntry::Default));
    let next_unselected = order[(at + 1).min(end)..end]
        .iter()
        .map(entry_id)
        .find(|id| !selected.contains(*id))
        .map(str::to_owned);
    match next_unselected {
        Some(before) => apply_move_to(cfg, ids, &before),
        None => apply_move(cfg, ids, Move::Bottom),
    }
}

/// Keyboard intent for a focused rule row. Mouse-free users get the same
/// selection and single-step reordering as the grip and row controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum RowKey {
    Toggle,
    ClearFilterAndMove(Move),
    None,
}

/// `Space` toggles the focused row; `Ctrl + ↑/↓` moves it one step after
/// clearing filters so the move acts on the full evaluation order. Other keys
/// (including plain arrows used by the virtual list) are left untouched.
pub(in crate::ui) fn row_key(key: &str, control: bool, shift: bool) -> RowKey {
    match key {
        "space" | " " if !control && !shift => RowKey::Toggle,
        "up" if control && !shift => RowKey::ClearFilterAndMove(Move::Up),
        "down" if control && !shift => RowKey::ClearFilterAndMove(Move::Down),
        _ => RowKey::None,
    }
}
