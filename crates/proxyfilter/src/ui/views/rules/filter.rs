//! List narrowing for the rules page: status chips, protocol chips and the
//! search box. Pure predicates so the toolbar and tests share one source.
#[cfg(test)]
use super::rows::rows_at_with_groups;
use super::rows::{default_row_view, row_of, RuleRow};
use crate::ui::widgets::egress_picker::nic_set_name;
use crate::ui::RuleFilter;
#[cfg(test)]
use proxyfilter_core::{evaluation_order, ProxyGroup, ProxyNode};
use proxyfilter_core::{
    evaluation_order_with_default, shadowed_by_with_default, AppConfig, OrderEntry, ProxyChain,
    ProxyGroup as CoreProxyGroup, ProxyNode as CoreProxyNode, RoutingRule, RuleAction,
    TransportProtocol,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Special `target_filter` sentinel matching rules referencing a deleted node/group/chain.
pub const TARGET_FILTER_MISSING: &str = "__missing__";
/// Special `target_filter` sentinel matching adaptive latency-group rules.
pub const TARGET_FILTER_ADAPTIVE: &str = "__adaptive__";

/// Optional secondary filters applied alongside status, protocol, group and search.
#[derive(Debug, Clone, Copy, Default)]
pub struct ExtraFilters<'a> {
    pub target: Option<&'a str>,
    pub tag: Option<&'a str>,
}

/// Counts for populating the exit/target filter picker.
#[derive(Debug, Clone, Default)]
pub struct TargetFilterSummary {
    pub missing: usize,
    pub adaptive: usize,
    pub targets: HashMap<String, usize>,
}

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
    let mut groups: BTreeSet<String> = BTreeSet::new();
    for rule in rules {
        if let Some(group) = &rule.group {
            groups.insert(group.clone());
        }
    }
    groups.into_iter().collect()
}

/// Group counts across saved rules (plus Default counted under ungrouped).
pub fn group_counts(cfg: &AppConfig) -> (usize, Vec<(String, usize)>) {
    let mut ungrouped = 1usize; // built-in Default rule has no group
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for rule in &cfg.rules {
        if let Some(group) = &rule.group {
            *counts.entry(group.clone()).or_insert(0) += 1;
        } else {
            ungrouped += 1;
        }
    }
    (ungrouped, counts.into_iter().collect())
}

/// Canonical unique tags with occurrence counts (case-insensitive dedup, sorted).
pub fn tag_counts(rules: &[RoutingRule]) -> (usize, Vec<(String, usize)>) {
    let mut untagged = 0usize;
    let mut map: BTreeMap<String, (String, usize)> = BTreeMap::new();
    for rule in rules {
        if rule.tags.is_empty() {
            untagged += 1;
            continue;
        }
        let mut seen = HashSet::new();
        for tag in &rule.tags {
            let key = tag.to_lowercase();
            if seen.insert(key.clone()) {
                map.entry(key)
                    .and_modify(|(_, count)| *count += 1)
                    .or_insert_with(|| (tag.clone(), 1));
            }
        }
    }
    let mut list: Vec<(String, usize)> = map.into_values().collect();
    list.sort_by(|a, b| {
        a.0.to_lowercase()
            .cmp(&b.0.to_lowercase())
            .then(a.0.cmp(&b.0))
    });
    (untagged, list)
}

fn known_ids(cfg: &AppConfig) -> (HashSet<&str>, HashSet<&str>) {
    let nodes: HashSet<&str> = cfg.proxies.iter().map(|p| p.id.as_str()).collect();
    let mut targets = nodes.clone();
    for g in &cfg.proxy_groups {
        targets.insert(g.id.as_str());
    }
    for c in &cfg.proxy_chains {
        targets.insert(c.id.as_str());
    }
    (nodes, targets)
}

fn action_has_missing(action: &RuleAction, nodes: &HashSet<&str>, targets: &HashSet<&str>) -> bool {
    match action {
        RuleAction::Proxy(id) => !targets.contains(id.as_str()),
        RuleAction::AdaptiveGroup { candidates, .. } => {
            candidates.iter().any(|id| !nodes.contains(id.as_str()))
        }
        RuleAction::Direct | RuleAction::DirectNic(_) | RuleAction::Block => false,
    }
}

fn action_target_ids<'a>(action: &'a RuleAction, out: &mut Vec<&'a str>) {
    match action {
        RuleAction::Proxy(id) => out.push(id.as_str()),
        RuleAction::AdaptiveGroup { candidates, .. } => {
            for id in candidates {
                out.push(id.as_str());
            }
        }
        RuleAction::Direct | RuleAction::DirectNic(_) | RuleAction::Block => {}
    }
}

fn action_is_adaptive(action: &RuleAction) -> bool {
    matches!(action, RuleAction::AdaptiveGroup { .. })
}

/// Usage counts for every exit target (plus missing/adaptive sentinels).
pub fn target_summary(cfg: &AppConfig) -> TargetFilterSummary {
    let (nodes, targets) = known_ids(cfg);
    let mut summary = TargetFilterSummary::default();
    let mut bump = |action: &RuleAction, udp: Option<&RuleAction>| {
        let missing = action_has_missing(action, &nodes, &targets)
            || udp.is_some_and(|u| action_has_missing(u, &nodes, &targets));
        if missing {
            summary.missing += 1;
        }
        if action_is_adaptive(action) || udp.is_some_and(action_is_adaptive) {
            summary.adaptive += 1;
        }
        let mut refs = Vec::new();
        action_target_ids(action, &mut refs);
        if let Some(u) = udp {
            action_target_ids(u, &mut refs);
        }
        let unique: HashSet<&str> = refs.into_iter().collect();
        for id in unique {
            *summary.targets.entry(id.to_owned()).or_insert(0) += 1;
        }
    };
    for rule in &cfg.rules {
        bump(&rule.action, rule.udp_action.as_ref());
    }
    bump(&cfg.default_action, None);
    summary
}

fn group_matches(group_filter: Option<&str>, rule_group: Option<&str>) -> bool {
    match group_filter {
        None => true,
        Some("") => rule_group.is_none(),
        Some(target) => rule_group == Some(target),
    }
}

fn tag_matches(tag_filter: Option<&str>, tags: &[String]) -> bool {
    match tag_filter {
        None => true,
        Some("") => tags.is_empty(),
        Some(target) => {
            let needle = target.to_lowercase();
            tags.iter().any(|t| t.to_lowercase() == needle)
        }
    }
}

fn target_matches(
    target_filter: Option<&str>,
    action: &RuleAction,
    udp_action: Option<&RuleAction>,
    nodes: &HashSet<&str>,
    targets: &HashSet<&str>,
) -> bool {
    let Some(wanted) = target_filter else {
        return true;
    };
    if wanted == TARGET_FILTER_MISSING {
        return action_has_missing(action, nodes, targets)
            || udp_action.is_some_and(|u| action_has_missing(u, nodes, targets));
    }
    if wanted == TARGET_FILTER_ADAPTIVE {
        return action_is_adaptive(action) || udp_action.is_some_and(action_is_adaptive);
    }
    let mut refs = Vec::new();
    action_target_ids(action, &mut refs);
    if let Some(u) = udp_action {
        action_target_ids(u, &mut refs);
    }
    refs.contains(&wanted)
}

/// Unified visible rows combining user rules and the built-in Default rule
/// at its actual evaluation priority position.
#[cfg(test)]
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
    visible_rows_with_extra(
        cfg,
        filter,
        group_filter,
        ExtraFilters::default(),
        proto,
        search,
        hits,
        default_hits,
        nics,
    )
}

/// Unified visible rows with optional exit-target and tag filters in addition
/// to status, group, protocol and multi-term free-text search.
#[allow(clippy::too_many_arguments)]
pub fn visible_rows_with_extra(
    cfg: &AppConfig,
    filter: RuleFilter,
    group_filter: Option<&str>,
    extra: ExtraFilters<'_>,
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
    let (known_nodes, known_targets) = known_ids(cfg);
    let mut out = Vec::with_capacity(order.len());
    for (pos, entry) in order.into_iter().enumerate() {
        match entry {
            OrderEntry::Rule(i) => {
                if let Some(rule) = cfg.rules.get(i) {
                    if status_matches(filter, rule)
                        && group_matches(group_filter, rule.group.as_deref())
                        && tag_matches(extra.tag, &rule.tags)
                        && target_matches(
                            extra.target,
                            &rule.action,
                            rule.udp_action.as_ref(),
                            &known_nodes,
                            &known_targets,
                        )
                        && proto_matches(proto, rule)
                        && search_matches_rule_resolved(
                            rule,
                            search,
                            &cfg.proxies,
                            &cfg.proxy_groups,
                            &cfg.proxy_chains,
                            nics,
                        )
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
                    && extra.tag != Some("")
                    && tag_matches(extra.tag, &[])
                    && target_matches(
                        extra.target,
                        &cfg.default_action,
                        None,
                        &known_nodes,
                        &known_targets,
                    )
                    && search_matches_default_resolved(cfg, search, nics)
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
        RuleFilter::Enabled => cfg.default_rule_enabled,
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

fn push_action_search_terms(
    hay: &mut String,
    action: &RuleAction,
    nodes: &[CoreProxyNode],
    groups: &[CoreProxyGroup],
    chains: &[ProxyChain],
    nics: &HashMap<String, String>,
) {
    let (_, label) = super::rows::describe_action_with_groups(action, nodes, groups, chains);
    hay.push(' ');
    hay.push_str(&label);
    match action {
        RuleAction::Direct => hay.push_str(" direct"),
        RuleAction::Block => hay.push_str(" block"),
        RuleAction::DirectNic(id) => {
            hay.push_str(" direct_nic nic");
            if let Some(name) = nic_set_name(id, |id| nics.get(id).cloned()) {
                hay.push(' ');
                hay.push_str(&name);
            }
        }
        RuleAction::Proxy(id) => {
            hay.push_str(" proxy");
            if let Some(g) = groups.iter().find(|g| &g.id == id) {
                hay.push(' ');
                hay.push_str(&g.name);
            } else if let Some(c) = chains.iter().find(|c| &c.id == id) {
                hay.push(' ');
                hay.push_str(&c.name);
            } else if let Some(n) = nodes.iter().find(|n| &n.id == id) {
                hay.push(' ');
                hay.push_str(&n.name);
            }
        }
        RuleAction::AdaptiveGroup { candidates, .. } => {
            hay.push_str(" adaptive");
            for id in candidates {
                if let Some(n) = nodes.iter().find(|n| &n.id == id) {
                    hay.push(' ');
                    hay.push_str(&n.name);
                }
            }
        }
    }
}

fn terms_match(hay: &str, query: &str) -> bool {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lowered = hay.to_lowercase();
    trimmed
        .split_whitespace()
        .all(|token| lowered.contains(&token.to_lowercase()))
}

fn search_matches_default_resolved(
    cfg: &AppConfig,
    query: &str,
    nics: &HashMap<String, String>,
) -> bool {
    if query.trim().is_empty() {
        return true;
    }
    let mut hay = format!(
        "{} {} default",
        crate::i18n::rules::list::default(),
        crate::i18n::rules::list::default_rule_title()
    );
    push_action_search_terms(
        &mut hay,
        &cfg.default_action,
        &cfg.proxies,
        &cfg.proxy_groups,
        &cfg.proxy_chains,
        nics,
    );
    terms_match(&hay, query)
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
        RuleFilter::Enabled => rule.enabled,
        RuleFilter::Disabled => !rule.enabled,
    }
}

fn proto_matches(proto: TransportProtocol, rule: &RoutingRule) -> bool {
    proto == TransportProtocol::Any
        || rule.protocol == TransportProtocol::Any
        || rule.protocol == proto
}

#[cfg(test)]
fn search_matches_rule(rule: &RoutingRule, query: &str) -> bool {
    search_matches_rule_resolved(rule, query, &[], &[], &[], &HashMap::new())
}

/// Case-insensitive multi-term AND substring match across every user-visible
/// field including group, tags, hosts, processes, ports, action label, and
/// resolved proxy node/group/chain/adapter names.
fn search_matches_rule_resolved(
    rule: &RoutingRule,
    query: &str,
    nodes: &[CoreProxyNode],
    groups: &[CoreProxyGroup],
    chains: &[ProxyChain],
    nics: &HashMap<String, String>,
) -> bool {
    if query.trim().is_empty() {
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
    push_action_search_terms(&mut hay, &rule.action, nodes, groups, chains, nics);
    if let Some(udp) = &rule.udp_action {
        hay.push_str(" udp");
        push_action_search_terms(&mut hay, udp, nodes, groups, chains, nics);
    }
    for nic_id in [
        rule.via_nic.as_deref(),
        rule.via_nic_for(TransportProtocol::Udp),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(name) = nic_set_name(nic_id, |id| nics.get(id).cloned()) {
            hay.push(' ');
            hay.push_str(&name);
        }
    }
    terms_match(&hay, query)
}

/// True when any filter or search narrows the list away from the full policy.
pub fn has_active_filter(
    filter: RuleFilter,
    group_filter: Option<&str>,
    extra: ExtraFilters<'_>,
    proto: TransportProtocol,
    search: &str,
) -> bool {
    filter != RuleFilter::All
        || group_filter.is_some()
        || extra.target.is_some()
        || extra.tag.is_some()
        || proto != TransportProtocol::Any
        || !search.trim().is_empty()
}

/// Reordering is only safe on the full, unfiltered evaluation order.
pub fn reorder_enabled_with(
    filter: RuleFilter,
    group_filter: Option<&str>,
    extra: ExtraFilters<'_>,
    proto: TransportProtocol,
    search: &str,
) -> bool {
    !has_active_filter(filter, group_filter, extra, proto, search)
}

/// Reordering helper retained for narrow call sites and tests without extra filters.
#[cfg(test)]
pub fn reorder_enabled(
    filter: RuleFilter,
    group_filter: Option<&str>,
    proto: TransportProtocol,
    search: &str,
) -> bool {
    reorder_enabled_with(filter, group_filter, ExtraFilters::default(), proto, search)
}

#[cfg(test)]
mod tests;
