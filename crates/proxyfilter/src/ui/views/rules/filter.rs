//! List narrowing for the rules page: status chips, protocol chips and the
//! search box. Pure predicates so the toolbar and tests share one source.
#[cfg(test)]
use super::rows::rows_at_with_groups;
use super::rows::{default_row_view, row_of, RuleRow};
use crate::ui::RuleFilter;
#[cfg(test)]
use proxyfilter_core::{evaluation_order, ProxyGroup, ProxyNode};
use proxyfilter_core::{
    evaluation_order_with_default, shadowed_by_with_default, AppConfig, OrderEntry, RoutingRule,
    RuleAction, TransportProtocol,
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

#[cfg(test)]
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

/// Sorted unique group names defined across saved rules.
pub fn existing_groups(rules: &[RoutingRule]) -> Vec<String> {
    let mut groups: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for rule in rules {
        if let Some(group) = &rule.group {
            groups.insert(group.clone());
        }
    }
    groups.into_iter().collect()
}

fn group_matches(group_filter: Option<&str>, rule_group: Option<&str>) -> bool {
    match group_filter {
        None => true,
        Some("") => rule_group.is_none(),
        Some(target) => rule_group == Some(target),
    }
}

/// Unified visible rows combining user rules and the built-in Default rule
/// at its actual evaluation priority position.
#[allow(clippy::too_many_arguments)]
pub fn visible_rows_with_default(
    cfg: &AppConfig,
    filter: RuleFilter,
    group_filter: Option<&str>,
    proto: TransportProtocol,
    search: &str,
    hits: &HashMap<String, u64>,
    default_hits: u64,
    nics: &HashMap<String, String>,
) -> Vec<RuleRow> {
    let top_hits: u64 = cfg
        .rules
        .iter()
        .map(|r| hits.get(&r.id).copied().unwrap_or(r.hit_count))
        .chain(std::iter::once(default_hits))
        .max()
        .unwrap_or(0);
    let shadows = shadowed_by_with_default(
        &cfg.rules,
        cfg.default_rule_enabled,
        cfg.default_rule_priority,
    );
    let order = evaluation_order_with_default(&cfg.rules, cfg.default_rule_priority);
    let mut out = Vec::with_capacity(order.len());
    for (pos, entry) in order.into_iter().enumerate() {
        match entry {
            OrderEntry::Rule(i) => {
                if let Some(rule) = cfg.rules.get(i) {
                    if status_matches(filter, rule)
                        && group_matches(group_filter, rule.group.as_deref())
                        && proto_matches(proto, rule)
                        && search_matches_rule(rule, search)
                    {
                        out.push(row_of(
                            rule,
                            pos + 1,
                            shadows.get(&rule.id).copied(),
                            &cfg.proxies,
                            &cfg.proxy_groups,
                            &cfg.proxy_chains,
                            hits,
                            top_hits,
                            nics,
                        ));
                    }
                }
            }
            OrderEntry::Default => {
                if default_matches_filter(filter, cfg)
                    && group_matches(group_filter, None)
                    && search_matches_default(search)
                {
                    out.push(default_row_view(cfg, pos + 1, default_hits, top_hits, nics));
                }
            }
        }
    }
    out
}

fn default_matches_filter(filter: RuleFilter, cfg: &AppConfig) -> bool {
    match filter {
        RuleFilter::All => true,
        RuleFilter::Disabled => !cfg.default_rule_enabled,
        RuleFilter::Proxy => matches!(
            cfg.default_action,
            RuleAction::Proxy(_) | RuleAction::AdaptiveGroup { .. }
        ),
        RuleFilter::Direct => {
            matches!(
                cfg.default_action,
                RuleAction::Direct | RuleAction::DirectNic(_)
            )
        }
        RuleFilter::DirectNic => matches!(cfg.default_action, RuleAction::DirectNic(_)),
        RuleFilter::Block => matches!(cfg.default_action, RuleAction::Block),
    }
}

fn search_matches_default(query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    let hay = format!(
        "{} {} default",
        crate::i18n::rules::list::default(),
        crate::i18n::rules::list::default_rule_title()
    );
    hay.to_lowercase().contains(&q)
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
    if let Some(group) = &rule.group {
        hay.push(' ');
        hay.push_str(group);
    }
    for list in [
        &rule.tags,
        &rule.processes,
        &rule.domains,
        &rule.cidrs,
        &rule.ports,
    ] {
        for item in list {
            hay.push(' ');
            hay.push_str(item);
        }
    }
    hay.to_lowercase().contains(&q)
}

/// Reordering is only safe on the full, unfiltered evaluation order.
pub fn reorder_enabled(
    filter: RuleFilter,
    group_filter: Option<&str>,
    proto: TransportProtocol,
    search: &str,
) -> bool {
    filter == RuleFilter::All
        && group_filter.is_none()
        && proto == TransportProtocol::Any
        && search.trim().is_empty()
}

#[cfg(test)]
mod tests;
