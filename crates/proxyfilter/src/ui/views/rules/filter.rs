//! List narrowing for the rules page: status chips, protocol chips and the
//! search box. Pure predicates so the toolbar and tests share one source.
use super::rows::{rows_at_with_groups, RuleRow};
use crate::ui::RuleFilter;
use proxyfilter_core::{
    evaluation_order, ProxyGroup, ProxyNode, RoutingRule, RuleAction, TransportProtocol,
};
use std::collections::HashMap;

/// Rows after status + protocol + free-text filtering.
#[cfg(test)]
pub fn visible_rows(
    rules: &[RoutingRule],
    nodes: &[ProxyNode],
    filter: RuleFilter,
    proto: TransportProtocol,
    search: &str,
    hits: &HashMap<String, u64>,
    nics: &HashMap<String, String>,
) -> Vec<RuleRow> {
    visible_rows_with_groups(rules, nodes, &[], filter, proto, search, hits, nics)
}

#[allow(clippy::too_many_arguments)]
pub fn visible_rows_with_groups(
    rules: &[RoutingRule],
    nodes: &[ProxyNode],
    groups: &[ProxyGroup],
    filter: RuleFilter,
    proto: TransportProtocol,
    search: &str,
    hits: &HashMap<String, u64>,
    nics: &HashMap<String, String>,
) -> Vec<RuleRow> {
    let picks: Vec<(usize, usize)> = evaluation_order(rules)
        .iter()
        .enumerate()
        .filter(|(_, &i)| {
            rules.get(i).is_some_and(|rule| {
                status_matches(filter, rule)
                    && proto_matches(proto, rule)
                    && search_matches_rule(rule, search)
            })
        })
        .map(|(pos, &i)| (pos, i))
        .collect();
    rows_at_with_groups(rules, &picks, nodes, groups, hits, nics)
}

fn status_matches(filter: RuleFilter, rule: &RoutingRule) -> bool {
    if filter == RuleFilter::All {
        return true;
    }
    let proxied =
        |a: &RuleAction| matches!(a, RuleAction::Proxy(_) | RuleAction::AdaptiveGroup { .. });
    match filter {
        RuleFilter::All => true,
        RuleFilter::Proxy => proxied(&rule.action) || rule.udp_action.as_ref().is_some_and(proxied),
        RuleFilter::Direct => matches!(rule.action, RuleAction::Direct | RuleAction::DirectNic(_)),
        RuleFilter::DirectNic => matches!(rule.action, RuleAction::DirectNic(_)),
        RuleFilter::Block => matches!(rule.action, RuleAction::Block),
        RuleFilter::Disabled => !rule.enabled,
    }
}

fn proto_matches(proto: TransportProtocol, rule: &RoutingRule) -> bool {
    proto == TransportProtocol::Any
        || rule.protocol == TransportProtocol::Any
        || rule.protocol == proto
}

/// Case-insensitive substring across every user-visible field of the rule.
fn search_matches_rule(rule: &RoutingRule, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    let mut hay = format!("{} {} {}", rule.id, rule.name, rule.protocol.label());
    for list in [&rule.processes, &rule.domains, &rule.cidrs, &rule.ports] {
        for item in list {
            hay.push(' ');
            hay.push_str(item);
        }
    }
    hay.to_lowercase().contains(&q)
}

/// Rows per page for each list style; the pager and page slicing share this.
pub fn page_size(style: super::RuleStyle) -> usize {
    match style {
        super::RuleStyle::Compact => 24,
        super::RuleStyle::Flow => 10,
        _ => crate::ui::controls::PAGE_SIZE,
    }
}

/// Reordering is only safe on the full, unfiltered evaluation order.
pub fn reorder_enabled(filter: RuleFilter, proto: TransportProtocol, search: &str) -> bool {
    filter == RuleFilter::All && proto == TransportProtocol::Any && search.trim().is_empty()
}

/// 0-based page index that keeps `position` (0-based evaluation index, only
/// meaningful on the unfiltered order) visible after a reorder.
pub fn page_for_position(position: usize, page_size: usize) -> usize {
    position / page_size.max(1)
}

#[cfg(test)]
mod tests;
