//! Stable-ID batch selection and configuration helpers for the proxies table.
//!
//! Selection is keyed by node/group IDs, never by row indexes: filtering,
//! sorting and live probe results may reorder or hide rows at any time. Every
//! operation starts from a fresh config snapshot and is submitted through the
//! caller's `change_config` transaction; this module never touches disk or the
//! runtime. A config revision is pinned when a selection starts, so an edit
//! made elsewhere invalidates both the selection and any pending confirmation.

use proxyfilter_core::{AppConfig, RuleAction};
use std::collections::{BTreeSet, HashSet};

/// A reference that makes a delete unsafe: the id to jump to, and the name.
/// Names are user-supplied display data, rendered with localized templates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::ui) enum DeleteBlocker {
    /// A saved rule's TCP action or UDP action points at the id.
    Rule(String, String),
    /// The built-in Default action points at the id.
    DefaultAction,
    /// Another proxy group lists the id as a member or active member.
    Group(String, String),
    /// A fixed proxy port maps to the id.
    Port(String, String),
    /// A proxy chain that is not being deleted uses the id as one of its hops.
    Chain(String, String),
}

impl DeleteBlocker {
    /// Who is still using it, in the interface language.
    pub(in crate::ui) fn text(&self) -> String {
        use crate::i18n::nodes as tr;
        match self {
            Self::Rule(_, name) => tr::blocked_rule(name.clone()),
            Self::DefaultAction => tr::blocked_default().to_owned(),
            Self::Group(_, name) => tr::blocked_group(name.clone()),
            Self::Port(_, name) => tr::blocked_port(name.clone()),
            Self::Chain(_, name) => tr::blocked_chain(name.clone()),
        }
    }
}

/// Where a selected entry moves inside its own list. Groups and nodes never
/// cross lists: their order is a separate policy input for each kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum Move {
    Up,
    Down,
    Top,
    Bottom,
}

/// Selection, shift anchor, config revision guard and pending confirmation for
/// the proxies page. Lives on `ProxyFilterApp` and is cleared when leaving.
#[derive(Debug, Clone, Default)]
pub(in crate::ui) struct BatchState {
    selected: BTreeSet<String>,
    anchor: Option<String>,
    revision: Option<u64>,
    pending_delete: Option<Vec<String>>,
    pending_revision: Option<u64>,
}

impl BatchState {
    /// Plain click toggles one row; shift-click selects the contiguous range
    /// of the currently visible order, keeping the anchor for repeated ranges.
    pub(in crate::ui) fn toggle(
        &mut self,
        id: &str,
        shift: bool,
        ordered: &[String],
        revision: u64,
    ) {
        self.cancel_delete();
        self.pin_revision(revision);
        if shift {
            if let Some(anchor) = self.anchor.as_deref() {
                if let (Some(a), Some(b)) = (
                    ordered.iter().position(|key| key == anchor),
                    ordered.iter().position(|key| key == id),
                ) {
                    let (start, end) = if a <= b { (a, b) } else { (b, a) };
                    for key in &ordered[start..=end] {
                        self.selected.insert(key.clone());
                    }
                    return;
                }
            }
        }
        if !self.selected.remove(id) {
            self.selected.insert(id.to_owned());
        }
        self.anchor = Some(id.to_owned());
    }

    /// Add every currently visible id to the selection without removing any.
    pub(in crate::ui) fn select_visible(&mut self, ordered: &[String], revision: u64) {
        self.cancel_delete();
        self.pin_revision(revision);
        self.selected
            .extend(ordered.iter().map(|id| (*id).to_owned()));
    }

    /// Remove only currently visible ids from the selection.
    pub(in crate::ui) fn clear_visible(&mut self, ordered: &[String]) {
        for id in ordered {
            self.selected.remove(id);
        }
        if self
            .anchor
            .as_deref()
            .is_some_and(|anchor| ordered.iter().any(|id| id == anchor))
        {
            self.anchor = None;
        }
        self.pending_delete = None;
        self.pending_revision = None;
    }

    /// Drop ids that are no longer shown after a filter change. A pending
    /// delete must never outlive the rows it was based on.
    pub(in crate::ui) fn retain_visible(&mut self, ordered: &[String]) {
        self.selected
            .retain(|id| ordered.iter().any(|key| key == id));
        if self
            .anchor
            .as_deref()
            .is_some_and(|anchor| !ordered.iter().any(|key| key == anchor))
        {
            self.anchor = None;
        }
        self.pending_delete = None;
        self.pending_revision = None;
    }

    /// Leaving the page or publishing a config change forgets everything.
    pub(in crate::ui) fn clear(&mut self) {
        *self = Self::default();
    }

    /// Read-only check used while rendering: a selection pinned to another
    /// config revision must not appear as actionable.
    pub(in crate::ui) fn revision_mismatch(&self, revision: u64) -> bool {
        self.revision.is_some_and(|pinned| pinned != revision)
    }

    /// True when the config changed since the selection started. Callers check
    /// this before rendering or acting; stale state is discarded here.
    pub(in crate::ui) fn sync_revision(&mut self, revision: u64) -> bool {
        if self.revision.is_some_and(|pinned| pinned != revision) {
            self.clear();
            return true;
        }
        false
    }

    pub(in crate::ui) fn pinned_revision(&self) -> Option<u64> {
        self.revision
    }

    /// Advance the pinned revision after a batch reorder or add-to-group edit
    /// initiated on this page completes, keeping the selected rows actionable.
    pub(in crate::ui) fn repin_revision(&mut self, revision: u64) {
        self.pending_delete = None;
        self.pending_revision = None;
        if self.selected.is_empty() {
            self.revision = None;
        } else {
            self.revision = Some(revision);
        }
    }

    fn pin_revision(&mut self, revision: u64) {
        self.sync_revision(revision);
        if self.revision.is_none() {
            self.revision = Some(revision);
        }
    }

    pub(in crate::ui) fn is_selected(&self, id: &str) -> bool {
        self.selected.contains(id)
    }

    pub(in crate::ui) fn selected_ids(&self) -> Vec<String> {
        self.selected.iter().cloned().collect()
    }

    pub(in crate::ui) fn len(&self) -> usize {
        self.selected.len()
    }

    pub(in crate::ui) fn is_empty(&self) -> bool {
        self.selected.is_empty()
    }

    /// Read-only anchor accessor used by the behaviour tests to pin down
    /// shift-range semantics; rendering uses `is_selected` instead.
    #[cfg(test)]
    pub(in crate::ui) fn anchor(&self) -> Option<&str> {
        self.anchor.as_deref()
    }

    pub(in crate::ui) fn pending_delete(&self) -> Option<&[String]> {
        self.pending_delete.as_deref()
    }

    pub(in crate::ui) fn pending_delete_revision(&self) -> Option<u64> {
        self.pending_revision
    }

    /// Snapshot the selection for a second confirmation. The ids and revision
    /// are rechecked immediately before any config transaction.
    pub(in crate::ui) fn request_delete(&mut self, revision: u64) {
        if !self.selected.is_empty() {
            self.pending_delete = Some(self.selected_ids());
            self.pending_revision = Some(revision);
        }
    }

    pub(in crate::ui) fn cancel_delete(&mut self) {
        self.pending_delete = None;
        self.pending_revision = None;
    }

    /// Consume the pending deletion as an owned snapshot. The confirmation
    /// banner renders from `pending_delete` directly; this helper is kept for
    /// the behaviour tests that assert a one-shot hand-off.
    #[cfg(test)]
    pub(in crate::ui) fn take_delete(&mut self) -> Option<Vec<String>> {
        self.pending_revision = None;
        self.pending_delete.take()
    }
}

fn action_ids<'a>(action: &'a RuleAction, out: &mut Vec<&'a str>) {
    match action {
        RuleAction::Proxy(id) => out.push(id),
        RuleAction::AdaptiveGroup { candidates, .. } => {
            out.extend(candidates.iter().map(String::as_str));
        }
        RuleAction::Direct | RuleAction::DirectNic(_) | RuleAction::Block => {}
    }
}

/// References that would be broken by deleting `ids`. The caller must show a
/// localized explanation and refuse to open the confirmation dialog while any
/// blocker remains; deleting never silently patches rules or groups.
pub(in crate::ui) fn delete_blockers(cfg: &AppConfig, ids: &[String]) -> Vec<DeleteBlocker> {
    let targets: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let mut blockers = Vec::new();
    let mut default_ids = Vec::new();
    action_ids(&cfg.default_action, &mut default_ids);
    if default_ids.iter().any(|id| targets.contains(id)) {
        blockers.push(DeleteBlocker::DefaultAction);
    }
    for rule in &cfg.rules {
        let mut used = Vec::new();
        action_ids(&rule.action, &mut used);
        if let Some(action) = &rule.udp_action {
            action_ids(action, &mut used);
        }
        if used.iter().any(|id| targets.contains(id)) {
            blockers.push(DeleteBlocker::Rule(rule.id.clone(), rule.name.clone()));
        }
    }
    for group in &cfg.proxy_groups {
        if !targets.contains(group.id.as_str())
            && group
                .members
                .iter()
                .chain(group.selected_member.iter())
                .any(|id| targets.contains(id.as_str()))
        {
            blockers.push(DeleteBlocker::Group(group.id.clone(), group.name.clone()));
        }
    }
    for chain in &cfg.proxy_chains {
        if !targets.contains(chain.id.as_str())
            && chain.hops.iter().any(|id| targets.contains(id.as_str()))
        {
            blockers.push(DeleteBlocker::Chain(chain.id.clone(), chain.name.clone()));
        }
    }
    // Disabled entries still need a valid binding when they are re-enabled.
    for port in &cfg.proxy_ports {
        if port
            .proxy_id
            .as_deref()
            .is_some_and(|id| targets.contains(id))
        {
            blockers.push(DeleteBlocker::Port(port.id.clone(), port.name.clone()));
        }
    }
    blockers
}

/// Move the selected entries inside their own kind, preserving their relative
/// order. Ids that are absent are ignored; the returned count is the number of
/// entries that actually changed position.
pub(in crate::ui) fn apply_move(cfg: &mut AppConfig, ids: &[String], how: Move) -> usize {
    let mut moved = move_in_list(&mut cfg.proxies, ids, how, |node| &node.id);
    moved += move_in_list(&mut cfg.proxy_groups, ids, how, |group| &group.id);
    moved += move_in_list(&mut cfg.proxy_chains, ids, how, |chain| &chain.id);
    moved
}

/// Reorder a member inside a single proxy group's member list.
pub(in crate::ui) fn apply_reorder_member(
    cfg: &mut AppConfig,
    group_id: &str,
    from_id: &str,
    to_id: &str,
) -> bool {
    if from_id == to_id {
        return false;
    }
    let Some(group) = cfg.proxy_groups.iter_mut().find(|g| g.id == group_id) else {
        return false;
    };
    let Some(from) = group.members.iter().position(|id| id == from_id) else {
        return false;
    };
    let Some(to) = group.members.iter().position(|id| id == to_id) else {
        return false;
    };
    let item = group.members.remove(from);
    group.members.insert(to, item);
    true
}

/// Drag reorder: move `dragged` (and, when it is part of `selected`, every
/// selected entry of the same kind) to `target`'s slot. The two ids must be
/// in the same list; anything else is a no-op.
pub(in crate::ui) fn apply_move_to(
    cfg: &mut AppConfig,
    dragged: &str,
    target: &str,
    selected: &[String],
) -> bool {
    drop_in_list(&mut cfg.proxies, dragged, target, selected, |n| &n.id)
        || drop_in_list(&mut cfg.proxy_groups, dragged, target, selected, |g| &g.id)
        || drop_in_list(&mut cfg.proxy_chains, dragged, target, selected, |c| &c.id)
}

fn drop_in_list<T>(
    list: &mut Vec<T>,
    dragged: &str,
    target: &str,
    selected: &[String],
    get_id: impl Fn(&T) -> &str,
) -> bool {
    let Some(from) = list.iter().position(|x| get_id(x) == dragged) else {
        return false;
    };
    let Some(to) = list.iter().position(|x| get_id(x) == target) else {
        return false;
    };
    let chosen: HashSet<&str> = selected.iter().map(String::as_str).collect();
    let moving = |x: &T| {
        let id = get_id(x);
        id == dragged || (chosen.contains(dragged) && chosen.contains(id))
    };
    if from == to || moving(&list[to]) {
        return false;
    }
    // Insert before the target when moving up, after it when moving down,
    // which is where the drop line is drawn.
    let before = list[..to].iter().filter(|x| !moving(x)).count();
    let at = before + usize::from(from < to);
    let mut kept = Vec::with_capacity(list.len());
    let mut block = Vec::new();
    for item in list.drain(..) {
        if moving(&item) {
            block.push(item);
        } else {
            kept.push(item);
        }
    }
    kept.splice(at..at, block);
    *list = kept;
    true
}

fn move_in_list<T>(
    list: &mut [T],
    ids: &[String],
    how: Move,
    get_id: impl Fn(&T) -> &str,
) -> usize {
    let selected: HashSet<_> = ids.iter().map(String::as_str).collect();
    let chosen = |item: &T| selected.contains(get_id(item));
    let mut moved = 0;
    match how {
        Move::Up => {
            for i in 1..list.len() {
                if chosen(&list[i]) && !chosen(&list[i - 1]) {
                    list.swap(i - 1, i);
                    moved += 1;
                }
            }
        }
        Move::Down => {
            for i in (1..list.len()).rev() {
                if chosen(&list[i - 1]) && !chosen(&list[i]) {
                    list.swap(i - 1, i);
                    moved += 1;
                }
            }
        }
        Move::Top | Move::Bottom => {
            let fixed = if how == Move::Top {
                list.iter().take_while(|x| chosen(x)).count()
            } else {
                list.iter().rev().take_while(|x| chosen(x)).count()
            };
            moved = list.iter().filter(|x| chosen(x)).count() - fixed;
            list.sort_by_key(|x| chosen(x) == (how == Move::Bottom));
        }
    }
    moved
}

fn expand_reached<'a>(cfg: &'a AppConfig, ids: &'a [String]) -> HashSet<&'a str> {
    let groups: std::collections::HashMap<_, _> = cfg
        .proxy_groups
        .iter()
        .map(|g| (g.id.as_str(), g))
        .collect();
    let mut seen = HashSet::new();
    let mut todo: Vec<_> = ids.iter().map(String::as_str).collect();
    while let Some(id) = todo.pop() {
        if seen.insert(id) {
            if let Some(group) = groups.get(id) {
                todo.extend(group.members.iter().map(String::as_str));
            }
        }
    }
    seen
}

/// Probe and exit-lookup targets for a mixed selection: every concrete node it
/// reaches, in the displayed order, then every selected or group-member chain,
/// which is asked end to end as one route. An empty selection must never become
/// the runtime's special request for every node.
pub(super) fn expand_probe_targets(cfg: &AppConfig, ids: &[String]) -> Vec<String> {
    let seen = expand_reached(cfg, ids);
    let mut targets: Vec<String> = cfg
        .proxies
        .iter()
        .filter(|node| seen.contains(node.id.as_str()))
        .map(|node| node.id.clone())
        .collect();
    targets.extend(
        cfg.proxy_chains
            .iter()
            .filter(|chain| seen.contains(chain.id.as_str()))
            .map(|chain| chain.id.clone()),
    );
    targets
}

/// Append selected entries to an existing group's member order. A group cannot
/// join itself or a group that already reaches it, which would create a cycle.
pub(in crate::ui) fn apply_add_to_group(
    cfg: &mut AppConfig,
    ids: &[String],
    group_id: &str,
) -> usize {
    if !cfg.proxy_groups.iter().any(|g| g.id == group_id) {
        return 0;
    }
    let mut forbidden = HashSet::from([group_id]);
    // Follow parent links. A new edge to any ancestor would form a cycle.
    let mut parents: std::collections::HashMap<&str, Vec<&str>> = std::collections::HashMap::new();
    for group in &cfg.proxy_groups {
        for member in &group.members {
            parents.entry(member).or_default().push(&group.id);
        }
    }
    // A chain hop can be a group, so a chain that passes through this group
    // must not become one of its members either.
    for chain in &cfg.proxy_chains {
        for hop in &chain.hops {
            parents.entry(hop).or_default().push(&chain.id);
        }
    }
    let mut todo = vec![group_id];
    while let Some(id) = todo.pop() {
        if let Some(edges) = parents.get(id) {
            for &parent in edges {
                if forbidden.insert(parent) {
                    todo.push(parent);
                }
            }
        }
    }
    let requested: HashSet<_> = ids.iter().map(String::as_str).collect();
    let candidates: Vec<_> = cfg
        .proxy_groups
        .iter()
        .map(|g| &g.id)
        .chain(cfg.proxy_chains.iter().map(|c| &c.id))
        .chain(cfg.proxies.iter().map(|n| &n.id))
        .filter(|id| requested.contains(id.as_str()) && !forbidden.contains(id.as_str()))
        .cloned()
        .collect();
    let mut added = 0;
    let group = cfg
        .proxy_groups
        .iter_mut()
        .find(|g| g.id == group_id)
        .expect("group was found above");
    for id in candidates {
        if group.members.contains(&id) {
            continue;
        }
        group.members.push(id.clone());
        if group.selected_member.is_none() {
            group.selected_member = Some(id);
        }
        added += 1;
    }
    added
}

#[cfg(test)]
#[path = "batch_tests.rs"]
mod tests;
