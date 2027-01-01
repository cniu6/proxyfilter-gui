//! Pure view model for one saved rule: evaluation order, action labels that
//! never leak node or adapter identifiers, and host-condition chips.
use crate::i18n::rules as tr;
use crate::ui::widgets::egress_picker::nic_set_name;
mod action;
mod hosts;

pub use action::{describe_action_with_groups, ActionKind, ActionView};
pub use hosts::{classify_host, HostItem, HostKind};

use proxyfilter_core::{
    NetworkInterfaceInfo, ProxyChain, ProxyGroup, ProxyNode, RoutingRule, RuleAction,
    TransportProtocol,
};
use std::collections::HashMap;

/// How the domain/address conditions combine for this rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostLogic {
    /// Neither domains nor cidrs are set.
    None,
    /// Exactly one of the two lists is set.
    Single,
    /// Both set, legacy AND semantics.
    And,
    /// Both set with `match_any_host` (OR semantics).
    Or,
}

/// Everything a list row or detail bar needs, precomputed without GPUI.
#[derive(Debug, Clone)]
pub struct RuleRow {
    pub id: String,
    pub is_default: bool,
    pub name: String,
    pub group: Option<String>,
    pub tags: Vec<String>,
    pub enabled: bool,
    /// 1-based position in evaluation order (highest priority first).
    pub position: usize,
    pub shadowed_by: Option<usize>,
    pub action: ActionView,
    pub host_logic: HostLogic,
    /// Every domain and CIDR entry, in stored order; renderers decide how
    /// many to show and fold the rest into "+N".
    pub hosts: Vec<HostItem>,
    /// Every process pattern, in stored order.
    pub apps: Vec<String>,
    /// Every port expression, in stored order.
    pub ports: Vec<String>,
    pub protocol: TransportProtocol,
    pub hit_count: u64,
    /// `hit_count` against the busiest rule, clamped to 0..=1; 0 when nothing hit.
    pub hit_ratio: f32,
}

/// Build display rows in evaluation order. `order` comes from
/// `proxyfilter_core::evaluation_order`; `hits` maps rule id to hit count.
#[cfg(test)]
pub fn build_rows(
    rules: &[RoutingRule],
    order: &[usize],
    nodes: &[ProxyNode],
    hits: &HashMap<String, u64>,
    nics: &HashMap<String, String>,
) -> Vec<RuleRow> {
    let picks: Vec<(usize, usize)> = order.iter().enumerate().map(|(pos, &i)| (pos, i)).collect();
    rows_at(rules, &picks, nodes, hits, nics)
}

/// Friendly names for adapter ids, keyed by `NetworkInterfaceInfo::id`.
/// Only `is_up` interfaces are offered; an unread list yields an empty map.
#[cfg(test)]
pub fn nic_names(interfaces: &[NetworkInterfaceInfo]) -> HashMap<String, String> {
    interfaces
        .iter()
        .filter(|info| info.is_up)
        .map(|info| {
            let name = if info.friendly_name.is_empty() {
                info.name.as_str()
            } else {
                info.friendly_name.as_str()
            };
            (info.id.clone(), name.to_owned())
        })
        .collect()
}

/// Friendly names for every enumerated adapter (including offline ones), so
/// rules bound to a disconnected NIC still show its name with an offline hint.
pub fn all_nic_names(interfaces: &[NetworkInterfaceInfo]) -> HashMap<String, String> {
    interfaces
        .iter()
        .map(|info| {
            let name = if info.friendly_name.is_empty() {
                info.name.as_str()
            } else {
                info.friendly_name.as_str()
            };
            (info.id.clone(), name.to_owned())
        })
        .collect()
}

#[cfg(test)]
pub fn rows_at(
    rules: &[RoutingRule],
    picks: &[(usize, usize)],
    nodes: &[ProxyNode],
    hits: &HashMap<String, u64>,
    nics: &HashMap<String, String>,
) -> Vec<RuleRow> {
    rows_at_with_groups(rules, picks, nodes, &[], hits, nics)
}

/// Build rows for explicit `(evaluation_position, rule_index)` picks cleanly.
#[cfg(test)]
pub fn rows_at_with_groups(
    rules: &[RoutingRule],
    picks: &[(usize, usize)],
    nodes: &[ProxyNode],
    groups: &[ProxyGroup],
    hits: &HashMap<String, u64>,
    nics: &HashMap<String, String>,
) -> Vec<RuleRow> {
    // The busiest rule fills the bar; the denominator uses the same per-rule
    // resolution as the rows themselves.
    let top_hits: u64 = rules
        .iter()
        .map(|r| hits.get(&r.id).copied().unwrap_or(r.hit_count))
        .max()
        .unwrap_or(0);
    let shadows = proxyfilter_core::shadowed_by_with_default(rules, false, None);
    picks
        .iter()
        .filter_map(|&(pos, i)| {
            rules.get(i).map(|r| {
                row_of(
                    r,
                    pos + 1,
                    shadows.get(&r.id).copied(),
                    nodes,
                    groups,
                    &[],
                    hits,
                    top_hits,
                    nics,
                )
            })
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn row_of(
    rule: &RoutingRule,
    position: usize,
    shadowed_by: Option<usize>,
    nodes: &[ProxyNode],
    groups: &[ProxyGroup],
    chains: &[ProxyChain],
    hits: &HashMap<String, u64>,
    top_hits: u64,
    nics: &HashMap<String, String>,
) -> RuleRow {
    let hit_count = hits.get(&rule.id).copied().unwrap_or(rule.hit_count);
    let hit_ratio = if top_hits == 0 {
        0.0
    } else {
        (hit_count as f64 / top_hits as f64).clamp(0.0, 1.0) as f32
    };
    let (host_logic, hosts) = hosts_of(rule);
    RuleRow {
        id: rule.id.clone(),
        is_default: false,
        name: if rule.name.is_empty() {
            rule.id.clone()
        } else {
            rule.name.clone()
        },
        group: rule.group.clone(),
        tags: rule.tags.clone(),
        enabled: rule.enabled,
        position,
        shadowed_by,
        action: action_of(rule, nodes, groups, chains, nics),
        host_logic,
        hosts,
        apps: rule.processes.clone(),
        ports: rule.ports.clone(),
        protocol: rule.protocol,
        hit_count,
        hit_ratio,
    }
}

/// Build the unified `RuleRow` view model for the built-in Default fallback rule.
pub(super) fn default_row_view(
    cfg: &proxyfilter_core::AppConfig,
    position: usize,
    hit_count: u64,
    top_hits: u64,
    nics: &HashMap<String, String>,
) -> RuleRow {
    let (kind, label) = describe_action_with_groups(
        &cfg.default_action,
        &cfg.proxies,
        &cfg.proxy_groups,
        &cfg.proxy_chains,
    );
    let nic_label = match &cfg.default_action {
        RuleAction::DirectNic(id) => Some(
            nic_set_name(id, |id| nics.get(id).cloned())
                .unwrap_or_else(|| tr::select_adapter().to_owned()),
        ),
        _ => None,
    };
    let hit_ratio = if top_hits == 0 {
        0.0
    } else {
        (hit_count as f64 / top_hits as f64).clamp(0.0, 1.0) as f32
    };
    RuleRow {
        id: proxyfilter_core::DEFAULT_RULE_ID.to_owned(),
        is_default: true,
        name: crate::i18n::rules::list::default_rule_title().to_owned(),
        group: None,
        tags: Vec::new(),
        enabled: cfg.default_rule_enabled,
        position,
        shadowed_by: None,
        action: ActionView {
            kind,
            label,
            udp_label: None,
            udp_kind: None,
            via_nic: false,
            nic_id: match &cfg.default_action {
                RuleAction::DirectNic(id) => Some(id.clone()),
                _ => None,
            },
            nic_missing_policy: proxyfilter_core::NicMissingPolicy::FallbackDirect,
            proxy_id: match &cfg.default_action {
                RuleAction::Proxy(id) => Some(id.clone()),
                _ => None,
            },
            nic_label,
        },
        host_logic: HostLogic::None,
        hosts: Vec::new(),
        apps: Vec::new(),
        ports: Vec::new(),
        protocol: TransportProtocol::Any,
        hit_count,
        hit_ratio,
    }
}

fn hosts_of(rule: &RoutingRule) -> (HostLogic, Vec<HostItem>) {
    let domains = rule.domains.len();
    let cidrs = rule.cidrs.len();
    let logic = match (domains > 0, cidrs > 0, rule.match_any_host) {
        (false, false, _) => HostLogic::None,
        (true, false, _) | (false, true, _) => HostLogic::Single,
        (true, true, false) => HostLogic::And,
        (true, true, true) => HostLogic::Or,
    };
    let mut hosts = Vec::with_capacity(rule.domains.len() + rule.cidrs.len());
    for text in &rule.domains {
        hosts.push(HostItem {
            kind: classify_host(text),
            is_domain: true,
            text: text.clone(),
        });
    }
    for text in &rule.cidrs {
        hosts.push(HostItem {
            kind: classify_host(text),
            is_domain: false,
            text: text.clone(),
        });
    }
    (logic, hosts)
}

/// Resolve an action to a safe label. `Proxy` shows the node *name*; a
/// missing node or adapter is reported without echoing identifiers.
fn action_of(
    rule: &RoutingRule,
    nodes: &[ProxyNode],
    groups: &[ProxyGroup],
    chains: &[ProxyChain],
    nics: &HashMap<String, String>,
) -> ActionView {
    let describe = |action: &RuleAction| describe_action_with_groups(action, nodes, groups, chains);
    let (kind, label) = describe(&rule.action);
    // The adapter each protocol leaves by: the action's own, else the rule's.
    let adapter = |action: &RuleAction, via: Option<&str>| match action {
        RuleAction::DirectNic(id) => Some(id.clone()),
        RuleAction::Proxy(_) | RuleAction::AdaptiveGroup { .. } => via.map(str::to_owned),
        _ => None,
    };
    let nic_name = |id: &String| {
        nic_set_name(id, |id| nics.get(id).cloned())
            .unwrap_or_else(|| tr::select_adapter().to_owned())
    };
    let tcp_adapter = adapter(&rule.action, rule.via_nic.as_deref());
    let (udp_label, udp_kind) = rule
        .udp_action
        .as_ref()
        .map(|udp| {
            let (kind, label) = describe(udp);
            let udp_adapter = adapter(udp, rule.via_nic_for(TransportProtocol::Udp));
            // Named only when UDP leaves differently from TCP.
            let egress = match &udp_adapter {
                _ if matches!(udp, RuleAction::Block) || rule.action == RuleAction::Block => None,
                Some(id) if udp_adapter != tcp_adapter => Some(nic_name(id)),
                None if tcp_adapter.is_some() => Some(tr::udp_system_route().to_owned()),
                _ => None,
            };
            let label = match egress {
                Some(egress) => format!("UDP: {label} · {egress}"),
                None => format!("UDP: {label}"),
            };
            (Some(label), Some(kind))
        })
        .unwrap_or((None, None));
    // Adapter identifiers never reach the label: a known id resolves to the
    // friendly name, anything else collapses to the fixed masked text.
    let nic_id = match &rule.action {
        RuleAction::DirectNic(id) => Some(id.as_str()),
        _ => rule.via_nic.as_deref(),
    };
    let nic_label = nic_id.map(|id| nic_name(&id.to_owned()));
    let proxy_id = match &rule.action {
        RuleAction::Proxy(id) => Some(id.clone()),
        _ => None,
    };
    ActionView {
        kind,
        label,
        udp_label,
        udp_kind,
        via_nic: rule.via_nic.is_some(),
        nic_label,
        nic_id: nic_id.map(str::to_owned),
        nic_missing_policy: rule.nic_missing_policy,
        proxy_id,
    }
}

#[cfg(test)]
mod tests;

/// Clone a rule for duplication: fresh id, "副本" name suffix bounded by the
/// profile name limit, all match/action fields preserved verbatim.
pub fn clone_spec(rule: &RoutingRule, new_id: String) -> RoutingRule {
    let mut clone = rule.clone();
    clone.id = new_id;
    clone.name = tr::clone_suffix(&rule.name);
    let limit = proxyfilter_core::profiles::MAX_PROFILE_NAME_CHARS;
    if clone.name.chars().count() > limit {
        clone.name = clone.name.chars().take(limit).collect();
    }
    clone.hit_count = 0;
    clone
}
