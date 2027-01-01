//! Batch selection for the connection table, plus a clipboard-safe summary.
//!
//! Connection records are a live snapshot: selection is keyed by record ID and
//! only acts on currently visible rows. Ticks feed a redacted clipboard
//! summary, rule creation, or disconnecting active flows. The clipboard
//! summary reuses the same presentation helpers as the table and deliberately
//! omits process paths, source addresses, interface IDs and raw error text.

use super::display;
use proxyfilter_core::ConnectionRecord;
use std::collections::BTreeSet;

/// Selection and shift-anchor for the connections page.
#[derive(Debug, Clone, Default)]
pub(in crate::ui) struct BatchState {
    pub(in crate::ui) selected: BTreeSet<u64>,
    anchor: Option<u64>,
}

impl BatchState {
    /// Plain click toggles one record and moves the anchor; shift-click selects
    /// the contiguous range in the displayed order and keeps the anchor.
    pub(in crate::ui) fn toggle(&mut self, id: u64, shift: bool, ordered: &[u64]) {
        if shift {
            if let Some(anchor) = self.anchor {
                if let (Some(a), Some(b)) = (
                    ordered.iter().position(|k| *k == anchor),
                    ordered.iter().position(|k| *k == id),
                ) {
                    let (start, end) = if a <= b { (a, b) } else { (b, a) };
                    for key in &ordered[start..=end] {
                        self.selected.insert(*key);
                    }
                    return;
                }
            }
        }
        if !self.selected.remove(&id) {
            self.selected.insert(id);
        }
        self.anchor = Some(id);
    }

    pub(in crate::ui) fn select_visible(&mut self, ordered: &[u64]) {
        self.selected.extend(ordered.iter().copied());
    }

    /// Tick one record without touching the rest.
    pub(in crate::ui) fn tick(&mut self, id: u64) {
        self.selected.insert(id);
        self.anchor.get_or_insert(id);
    }

    /// Where the next shift-click starts from.
    pub(in crate::ui) fn start_at(&mut self, id: u64) {
        self.anchor = Some(id);
    }

    pub(in crate::ui) fn clear_visible(&mut self, ordered: &[u64]) {
        for id in ordered {
            self.selected.remove(id);
        }
        if self.anchor.is_some_and(|a| ordered.contains(&a)) {
            self.anchor = None;
        }
    }

    /// Recompute the header checkbox after a filter, sort or live refresh.
    pub(in crate::ui) fn retain_visible(&mut self, ordered: &[u64]) {
        self.selected.retain(|id| ordered.contains(id));
        if self.anchor.is_some_and(|a| !ordered.contains(&a)) {
            self.anchor = None;
        }
    }

    pub(in crate::ui) fn clear(&mut self) {
        *self = Self::default();
    }

    #[cfg(test)]
    pub(in crate::ui) fn selected_ids(&self) -> Vec<u64> {
        self.selected.iter().copied().collect()
    }

    pub(in crate::ui) fn is_selected(&self, id: u64) -> bool {
        self.selected.contains(&id)
    }

    pub(in crate::ui) fn len(&self) -> usize {
        self.selected.len()
    }

    pub(in crate::ui) fn is_empty(&self) -> bool {
        self.selected.is_empty()
    }

    #[cfg(test)]
    pub(in crate::ui) fn anchor(&self) -> Option<u64> {
        self.anchor
    }
}

/// Remove action detail after the arrow: `Proxy → id` and `DirectNic(id)`
/// carry node or interface identifiers that must not enter the clipboard.
fn redacted_action(row: &ConnectionRecord) -> String {
    use proxyfilter_core::RuleAction;
    let label = &row.action_label;
    let group_prefix = RuleAction::AdaptiveGroup {
        candidates: Vec::new(),
        fallback_direct: false,
        max_latency_ms: 0,
    }
    .summary()
    .split_once('0')
    .map_or(String::new(), |(prefix, _)| prefix.to_owned());
    if label.starts_with(&RuleAction::Proxy(String::new()).summary()) {
        crate::i18n::connections::via_proxy("…")
    } else if label == &RuleAction::Block.summary()
        || label == &RuleAction::Direct.summary()
        || label.starts_with(&RuleAction::DirectNic(String::new()).summary())
        || (!group_prefix.is_empty() && label.starts_with(&group_prefix))
    {
        display::action(row)
    } else {
        super::tr::not_recorded().to_owned()
    }
}

/// One short line per selected record, in visible order. Only fields already
/// shown in the table are included; no rule IDs, node IDs or adapter IDs.
pub(in crate::ui) fn summary(rows: &[&ConnectionRecord]) -> String {
    rows.iter()
        .map(|row| {
            [
                display::process_name(row).to_owned(),
                display::endpoint(&row.dst_host, row.dst_port),
                crate::i18n::common::transport(row.protocol).to_owned(),
                redacted_action(row),
            ]
            .join(" \u{b7} ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}
