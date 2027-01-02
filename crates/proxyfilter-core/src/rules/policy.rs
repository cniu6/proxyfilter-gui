use super::{
    decode_obs, filters::Filters, DefaultRulePolicy, ProxyGroup, ProxyNode, RoutingRule,
    RuleAction, TransportProtocol,
};
use crate::chain::ProxyChain;
use crate::issue::{Issue, Position};
use crate::model::ProxyGroupStrategy;
use crate::model::UdpEgress;
use anyhow::{ensure, Context, Result};
use std::collections::hash_map::RandomState;
use std::collections::{HashMap, HashSet};
use std::hash::BuildHasher;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

/// A number with no visible pattern for each turn, seeded once per process.
fn scatter(turn: usize) -> usize {
    static SEED: OnceLock<RandomState> = OnceLock::new();
    SEED.get_or_init(RandomState::new).hash_one(turn) as usize
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.trim() == id && !id.chars().any(char::is_control)
}

fn valid_note(text: &str) -> bool {
    !text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
}

fn validate_action(
    action: &RuleAction,
    nodes: &HashSet<&str>,
    targets: &HashSet<&str>,
) -> Result<()> {
    match action {
        RuleAction::Direct | RuleAction::Block => {}
        RuleAction::DirectNic(id) => {
            ensure!(crate::nic_set::valid_nic_spec(id), Issue::InterfaceId)
        }
        RuleAction::Proxy(id) => ensure!(targets.contains(id.as_str()), Issue::MissingProxy),
        RuleAction::AdaptiveGroup {
            candidates,
            max_latency_ms,
            ..
        } => {
            ensure!(!candidates.is_empty(), Issue::NoCandidates);
            ensure!(*max_latency_ms > 0, Issue::LatencyLimit);
            let mut seen = HashSet::new();
            for id in candidates {
                ensure!(nodes.contains(id.as_str()), Issue::MissingCandidate);
                ensure!(seen.insert(id), Issue::DuplicateCandidate);
            }
        }
    }
    Ok(())
}

fn proxied(action: &RuleAction) -> bool {
    matches!(
        action,
        RuleAction::Proxy(_) | RuleAction::AdaptiveGroup { .. }
    )
}

fn validate_extensions(
    rule: &RoutingRule,
    nodes: &HashSet<&str>,
    targets: &HashSet<&str>,
) -> Result<()> {
    if let Some(nic) = &rule.via_nic {
        ensure!(crate::nic_set::valid_nic_spec(nic), Issue::ViaNicId);
        ensure!(
            proxied(&rule.action) || rule.udp_action.as_ref().is_some_and(proxied),
            Issue::ViaNicAction
        );
    }
    if let Some(action) = &rule.udp_action {
        ensure!(
            rule.protocol == TransportProtocol::Any,
            Issue::UdpActionProtocol
        );
        validate_action(action, nodes, targets)?;
    }
    if let Some(egress) = &rule.udp_egress {
        ensure!(
            rule.udp_action.as_ref().is_some_and(proxied),
            Issue::ViaNicAction
        );
        if let UdpEgress::Nic(id) = egress {
            ensure!(crate::nic_set::valid_nic_spec(id), Issue::ViaNicId);
        }
    }
    ensure!(
        !rule.match_any_host || (!rule.domains.is_empty() && !rule.cidrs.is_empty()),
        Issue::AnyHostFields
    );
    Ok(())
}

/// Maximum proxy-group nesting depth matching `resolve_target`'s runtime cap.
const MAX_GROUP_DEPTH: usize = 8;

fn check_group_cycles(groups: &[ProxyGroup], map: &HashMap<&str, usize>) -> Result<()> {
    fn visit(
        idx: usize,
        groups: &[ProxyGroup],
        map: &HashMap<&str, usize>,
        marks: &mut [u8],
        memo_depth: &mut [usize],
    ) -> Result<usize> {
        match marks[idx] {
            2 => return Ok(memo_depth[idx]),
            1 => return Err(Issue::GroupMember.at(Position::Group(idx + 1))),
            _ => {}
        }
        marks[idx] = 1;
        let mut max_child = 0usize;
        for m in &groups[idx].members {
            if let Some(&sub) = map.get(m.as_str()) {
                let d =
                    visit(sub, groups, map, marks, memo_depth).context(Position::Group(idx + 1))?;
                max_child = max_child.max(d + 1);
            }
        }
        if max_child >= MAX_GROUP_DEPTH {
            return Err(Issue::GroupMember.at(Position::Group(idx + 1)));
        }
        marks[idx] = 2;
        memo_depth[idx] = max_child;
        Ok(max_child)
    }
    let mut marks = vec![0u8; groups.len()];
    let mut memo_depth = vec![0usize; groups.len()];
    for i in 0..groups.len() {
        if marks[i] == 0 {
            visit(i, groups, map, &mut marks, &mut memo_depth)?;
        }
    }
    Ok(())
}

pub(super) fn validate_actions(
    rules: &[RoutingRule],
    proxies: &[ProxyNode],
    groups: &[ProxyGroup],
    chains: &[ProxyChain],
    default_action: &RuleAction,
) -> Result<()> {
    let mut nodes = HashSet::with_capacity(proxies.len());
    for (i, proxy) in proxies.iter().enumerate() {
        ensure!(
            valid_id(&proxy.id) && nodes.insert(proxy.id.as_str()),
            Issue::ProxyId.at(Position::Node(i + 1))
        );
    }
    let mut targets = nodes.clone();
    let mut group_idx = HashMap::with_capacity(groups.len());
    for (i, group) in groups.iter().enumerate() {
        ensure!(
            valid_id(&group.id) && targets.insert(group.id.as_str()),
            Issue::GroupId.at(Position::Group(i + 1))
        );
        group_idx.insert(group.id.as_str(), i);
    }
    for (i, chain) in chains.iter().enumerate() {
        ensure!(
            valid_id(&chain.id) && targets.insert(chain.id.as_str()),
            Issue::ChainId.at(Position::Chain(i + 1))
        );
    }
    for (i, group) in groups.iter().enumerate() {
        let pos = Position::Group(i + 1);
        ensure!(
            !group.name.trim().is_empty() && !group.name.chars().any(char::is_control),
            Issue::GroupName.at(pos)
        );
        ensure!(group.max_latency_ms > 0, Issue::LatencyLimit.at(pos));
        ensure!(
            group
                .bind_nic_id
                .as_deref()
                .is_none_or(crate::nic_set::valid_nic_spec),
            Issue::ProxyInterface.at(pos)
        );
        ensure!(valid_note(&group.notes), Issue::InvalidFields.at(pos));
        ensure!(!group.members.is_empty(), Issue::EmptyGroup.at(pos));
        let mut seen = HashSet::with_capacity(group.members.len());
        for member in &group.members {
            ensure!(
                targets.contains(member.as_str()),
                Issue::GroupMember.at(pos)
            );
            ensure!(
                seen.insert(member.as_str()),
                Issue::DuplicateCandidate.at(pos)
            );
        }
        if let Some(selected) = &group.selected_member {
            ensure!(
                seen.contains(selected.as_str()),
                Issue::GroupSelection.at(pos)
            );
        }
    }
    check_group_cycles(groups, &group_idx)?;
    let vpn = proxies
        .iter()
        .filter(|p| p.protocol.is_vpn())
        .map(|p| p.id.as_str())
        .collect();
    super::chains::validate_chains(chains, &nodes, groups, &vpn)?;

    validate_action(default_action, &nodes, &targets).context(Position::Default)?;
    let mut ids = HashSet::with_capacity(rules.len());
    for (i, rule) in rules.iter().enumerate() {
        ensure!(
            valid_id(&rule.id) && ids.insert(&rule.id),
            Issue::RuleId.at(Position::Rule(i + 1))
        );
        ensure!(
            rule.group.as_deref().is_none_or(crate::model::valid_group)
                && crate::model::valid_tags(&rule.tags),
            Issue::InvalidFields.at(Position::Rule(i + 1))
        );
        validate_action(&rule.action, &nodes, &targets).context(Position::Rule(i + 1))?;
        validate_extensions(rule, &nodes, &targets).context(Position::Rule(i + 1))?;
    }
    Ok(())
}

/// Validate all selectors and action references before saving or applying a profile.
/// Errors identify the position without disclosing node credentials or process paths.
pub fn validate_rules(
    rules: &[RoutingRule],
    proxies: &[ProxyNode],
    default_action: &RuleAction,
) -> Result<()> {
    validate_routing(rules, proxies, &[], default_action)
}

/// Validate rules, proxy nodes, logical proxy groups, and default action cleanly.
pub fn validate_routing(
    rules: &[RoutingRule],
    proxies: &[ProxyNode],
    groups: &[ProxyGroup],
    default_action: &RuleAction,
) -> Result<()> {
    validate_routing_with_chains(rules, proxies, groups, &[], default_action)
}

/// Validate rules, nodes, groups, proxy chains and the default action together.
pub fn validate_routing_with_chains(
    rules: &[RoutingRule],
    proxies: &[ProxyNode],
    groups: &[ProxyGroup],
    chains: &[ProxyChain],
    default_action: &RuleAction,
) -> Result<()> {
    validate_actions(rules, proxies, groups, chains, default_action)?;
    for (index, rule) in rules.iter().enumerate() {
        Filters::compile(rule).context(Position::Rule(index + 1))?;
    }
    Ok(())
}

/// Resolution result for display badges and group diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupResolution {
    pub resolved_node_id: Option<String>,
    pub fallback_direct: bool,
    pub latency_ms: Option<u32>,
    pub healthy: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct ResolvedRoute {
    pub action: RuleAction,
    pub via_nic: Option<String>,
    pub latency_ms: Option<u32>,
    pub healthy: bool,
}

pub(super) enum Observations<'a> {
    Static,
    Live {
        nodes: &'a HashMap<String, Arc<AtomicU64>>,
        chains: &'a HashMap<String, Arc<AtomicU64>>,
    },
    Frozen {
        nodes: &'a HashMap<&'a str, (bool, Option<u32>)>,
        chains: &'a HashMap<&'a str, (bool, Option<u32>)>,
        override_obs: (&'a str, bool, (bool, Option<u32>)),
    },
}

impl<'a> Observations<'a> {
    pub(super) fn live(
        nodes: &'a HashMap<String, Arc<AtomicU64>>,
        chains: &'a HashMap<String, Arc<AtomicU64>>,
    ) -> Self {
        Self::Live { nodes, chains }
    }

    pub(super) fn node(&self, node: &ProxyNode) -> (bool, Option<u32>) {
        match self {
            Self::Static => (node.healthy, node.latency_ms),
            Self::Live { nodes, .. } => nodes
                .get(&node.id)
                .map_or((node.healthy, node.latency_ms), |slot| {
                    decode_obs(slot.load(Ordering::Acquire))
                }),
            Self::Frozen {
                nodes,
                override_obs: (id, false, value),
                ..
            } if *id == node.id => *value,
            Self::Frozen { nodes, .. } => nodes
                .get(node.id.as_str())
                .copied()
                .unwrap_or((node.healthy, node.latency_ms)),
        }
    }

    pub(super) fn chain(&self, chain: &ProxyChain) -> (bool, Option<u32>) {
        match self {
            Self::Static => (chain.healthy, chain.latency_ms),
            Self::Live { chains, .. } => chains
                .get(&chain.id)
                .map_or((chain.healthy, chain.latency_ms), |slot| {
                    decode_obs(slot.load(Ordering::Acquire))
                }),
            Self::Frozen {
                chains,
                override_obs: (id, true, value),
                ..
            } if *id == chain.id => *value,
            Self::Frozen { chains, .. } => chains
                .get(chain.id.as_str())
                .copied()
                .unwrap_or((chain.healthy, chain.latency_ms)),
        }
    }
}

pub(super) fn resolve_with_groups(
    action: &RuleAction,
    proto: TransportProtocol,
    proxies: &HashMap<String, ProxyNode>,
    groups: &HashMap<String, ProxyGroup>,
    chains: &HashMap<String, ProxyChain>,
    obs: &Observations<'_>,
    rr: Option<&AtomicUsize>,
) -> ResolvedRoute {
    match action {
        RuleAction::Proxy(id) => {
            resolve_target(id, proto, proxies, groups, chains, obs, rr, &[], 0).unwrap_or(
                ResolvedRoute {
                    action: RuleAction::Block,
                    via_nic: None,
                    latency_ms: None,
                    healthy: false,
                },
            )
        }
        RuleAction::AdaptiveGroup { .. } => ResolvedRoute {
            action: resolve_adaptive(action, proto, proxies, obs),
            via_nic: None,
            latency_ms: None,
            healthy: false,
        },
        other => ResolvedRoute {
            action: other.clone(),
            via_nic: None,
            latency_ms: None,
            healthy: false,
        },
    }
}

/// Preview which concrete node a group currently selects for display on cards/pickers.
pub fn preview_group_resolution(
    group_id: &str,
    proto: TransportProtocol,
    proxies: &[ProxyNode],
    groups: &[ProxyGroup],
) -> GroupResolution {
    preview_group_resolution_with_chains(group_id, proto, proxies, groups, &[])
}

/// Like [`preview_group_resolution`], where a group may select a proxy chain.
/// `resolved_node_id` then names the chain.
pub fn preview_group_resolution_with_chains(
    group_id: &str,
    proto: TransportProtocol,
    proxies: &[ProxyNode],
    groups: &[ProxyGroup],
    chains: &[ProxyChain],
) -> GroupResolution {
    let proxy_map: HashMap<String, ProxyNode> =
        proxies.iter().map(|p| (p.id.clone(), p.clone())).collect();
    let group_map: HashMap<String, ProxyGroup> =
        groups.iter().map(|g| (g.id.clone(), g.clone())).collect();
    let chain_map: HashMap<String, ProxyChain> =
        chains.iter().map(|c| (c.id.clone(), c.clone())).collect();
    match resolve_target(
        group_id,
        proto,
        &proxy_map,
        &group_map,
        &chain_map,
        &Observations::Static,
        None,
        &[],
        0,
    ) {
        Some(res) => match res.action {
            RuleAction::Proxy(node_id) => GroupResolution {
                resolved_node_id: Some(node_id),
                fallback_direct: false,
                latency_ms: res.latency_ms,
                healthy: res.healthy,
            },
            RuleAction::Direct | RuleAction::DirectNic(_) => GroupResolution {
                resolved_node_id: None,
                fallback_direct: true,
                latency_ms: None,
                healthy: false,
            },
            _ => GroupResolution {
                resolved_node_id: None,
                fallback_direct: false,
                latency_ms: None,
                healthy: false,
            },
        },
        None => GroupResolution {
            resolved_node_id: None,
            fallback_direct: false,
            latency_ms: None,
            healthy: false,
        },
    }
}

fn node_compatible(node: &ProxyNode, proto: TransportProtocol) -> bool {
    let needs_udp = matches!(proto, TransportProtocol::Udp | TransportProtocol::Quic);
    let proto_ok = if needs_udp {
        node.supports_udp && node.protocol.supports_mixed_udp()
    } else {
        node.protocol.supports_mixed_tcp()
    };
    // Credentials, TLS and cipher settings are applied by the engines' dial path;
    // a structurally invalid combination can never be dialed correctly.
    proto_ok && node.auth_issue().is_none()
}

/// Resolve `id` to what one flow dials. `used` are the nodes a proxy chain
/// already goes through: a group that picks its member itself takes another one
/// where it can.
#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_target(
    id: &str,
    proto: TransportProtocol,
    proxies: &HashMap<String, ProxyNode>,
    groups: &HashMap<String, ProxyGroup>,
    chains: &HashMap<String, ProxyChain>,
    obs: &Observations<'_>,
    rr: Option<&AtomicUsize>,
    used: &[&str],
    depth: usize,
) -> Option<ResolvedRoute> {
    if let Some(node) = proxies.get(id) {
        if !node_compatible(node, proto) {
            return None;
        }
        let (healthy, latency_ms) = obs.node(node);
        return Some(ResolvedRoute {
            action: RuleAction::Proxy(node.id.clone()),
            via_nic: node.bind_nic_id.clone(),
            latency_ms,
            healthy,
        });
    }
    if let Some(chain) = chains.get(id) {
        return super::chains::resolve(chain, proto, proxies, groups, obs);
    }
    if depth >= 8 {
        return None;
    }
    let group = groups.get(id)?;
    let mut candidates: Vec<(&str, ResolvedRoute)> = Vec::new();
    for member_id in &group.members {
        let Some(mut resolved) = resolve_target(
            member_id,
            proto,
            proxies,
            groups,
            chains,
            obs,
            rr,
            used,
            depth + 1,
        ) else {
            continue;
        };
        // Override priority: outer proxy-group bind_nic_id > inner group/node bind_nic_id.
        if let Some(group_nic) = group.bind_nic_id.as_ref() {
            resolved.via_nic = Some(group_nic.clone());
        }
        if matches!(resolved.action, RuleAction::Proxy(_)) {
            candidates.push((member_id.as_str(), resolved));
        }
    }

    if candidates.is_empty() {
        // Without any compatible/resolvable candidate, never fail open to Direct.
        return Some(ResolvedRoute {
            action: RuleAction::Block,
            via_nic: group.bind_nic_id.clone(),
            latency_ms: None,
            healthy: false,
        });
    }

    let is_used = |route: &ResolvedRoute| matches!(&route.action, RuleAction::Proxy(id) if used.contains(&id.as_str()));
    if group.strategy == ProxyGroupStrategy::Manual || !candidates.iter().any(|(_, r)| is_used(r)) {
        return Some(pick_member(group, candidates, rr));
    }
    let unused: Vec<_> = candidates
        .iter()
        .filter(|(_, r)| !is_used(r))
        .cloned()
        .collect();
    let picked = pick_member(group, candidates, rr);
    if !is_used(&picked) || unused.is_empty() {
        return Some(picked);
    }
    let other = pick_member(group, unused, rr);
    // Leaving a working node for one that is not would take the chain down.
    let as_good = matches!(other.action, RuleAction::Proxy(_))
        && (other.healthy || (!picked.healthy && other.latency_ms.is_none()));
    Some(if as_good { other } else { picked })
}

/// The member `group`'s strategy takes out of `candidates`, which is not empty.
fn pick_member(
    group: &ProxyGroup,
    candidates: Vec<(&str, ResolvedRoute)>,
    rr: Option<&AtomicUsize>,
) -> ResolvedRoute {
    // Unknown/unprobed health must never authorize falling back to Direct.
    let any_measured = candidates.iter().any(|(_, r)| r.latency_ms.is_some());
    let has_unprobed = candidates.iter().any(|(_, r)| r.latency_ms.is_none());
    let may_fallback_direct = group.fallback_direct && any_measured && !has_unprobed;

    let picked = match group.strategy {
        ProxyGroupStrategy::Manual => {
            if let Some(sel) = group.selected_member.as_deref() {
                if let Some((_, route)) = candidates.iter().find(|(m, _)| *m == sel) {
                    return route.clone();
                }
            }
            candidates.into_iter().next().map(|(_, r)| r)
        }
        ProxyGroupStrategy::Failover => {
            if let Some((_, route)) = candidates.iter().find(|(_, r)| r.healthy) {
                Some(route.clone())
            } else if may_fallback_direct {
                return ResolvedRoute {
                    action: RuleAction::Direct,
                    via_nic: group.bind_nic_id.clone(),
                    latency_ms: None,
                    healthy: false,
                };
            } else {
                candidates
                    .iter()
                    .find(|(_, r)| r.latency_ms.is_none())
                    .or_else(|| candidates.first())
                    .map(|(_, r)| r.clone())
            }
        }
        ProxyGroupStrategy::AutoFastest => {
            let healthy_within: Vec<(&str, &ResolvedRoute, u32)> = candidates
                .iter()
                .filter_map(|(m, r)| {
                    if r.healthy {
                        r.latency_ms
                            .filter(|&ms| ms <= group.max_latency_ms)
                            .map(|ms| (*m, r, ms))
                    } else {
                        None
                    }
                })
                .collect();
            if let Some((_, best_route, best_ms)) =
                healthy_within.iter().min_by_key(|(_, _, ms)| *ms)
            {
                if let Some(sel) = group.selected_member.as_deref() {
                    if let Some((_, sel_route, sel_ms)) =
                        healthy_within.iter().find(|(m, _, _)| *m == sel)
                    {
                        if *sel_ms <= best_ms.saturating_add(group.tolerance_ms) {
                            return (*sel_route).clone();
                        }
                    }
                }
                Some((*best_route).clone())
            } else if may_fallback_direct {
                return ResolvedRoute {
                    action: RuleAction::Direct,
                    via_nic: group.bind_nic_id.clone(),
                    latency_ms: None,
                    healthy: false,
                };
            } else if let Some((_, any_healthy)) = candidates
                .iter()
                .filter(|(_, r)| r.healthy)
                .min_by_key(|(_, r)| r.latency_ms.unwrap_or(u32::MAX))
            {
                Some(any_healthy.clone())
            } else if has_unprobed {
                if let Some(sel) = group.selected_member.as_deref() {
                    if let Some((_, route)) = candidates
                        .iter()
                        .find(|(m, r)| *m == sel && r.latency_ms.is_none())
                    {
                        return route.clone();
                    }
                }
                candidates
                    .into_iter()
                    .find(|(_, r)| r.latency_ms.is_none())
                    .map(|(_, r)| r)
            } else {
                None
            }
        }
        ProxyGroupStrategy::LoadBalance | ProxyGroupStrategy::Random => {
            let healthy_pool: Vec<&ResolvedRoute> = candidates
                .iter()
                .filter_map(|(_, r)| r.healthy.then_some(r))
                .collect();
            let pool: Vec<&ResolvedRoute> = if !healthy_pool.is_empty() {
                healthy_pool
            } else if may_fallback_direct {
                return ResolvedRoute {
                    action: RuleAction::Direct,
                    via_nic: group.bind_nic_id.clone(),
                    latency_ms: None,
                    healthy: false,
                };
            } else {
                let unprobed: Vec<&ResolvedRoute> = candidates
                    .iter()
                    .filter_map(|(_, r)| r.latency_ms.is_none().then_some(r))
                    .collect();
                if !unprobed.is_empty() {
                    unprobed
                } else {
                    candidates.iter().map(|(_, r)| r).collect()
                }
            };
            // A preview passes no counter and shows the first member.
            let turn = rr.map(|c| c.fetch_add(1, Ordering::Relaxed));
            let idx = match group.strategy {
                ProxyGroupStrategy::Random => turn.map_or(0, scatter),
                _ => turn.unwrap_or(0),
            } % pool.len();
            Some(pool[idx].clone())
        }
    };

    picked.unwrap_or(ResolvedRoute {
        action: if may_fallback_direct {
            RuleAction::Direct
        } else {
            RuleAction::Block
        },
        via_nic: group.bind_nic_id.clone(),
        latency_ms: None,
        healthy: false,
    })
}

fn resolve_adaptive(
    action: &RuleAction,
    proto: TransportProtocol,
    nodes: &HashMap<String, ProxyNode>,
    obs: &Observations<'_>,
) -> RuleAction {
    let RuleAction::AdaptiveGroup {
        candidates,
        fallback_direct,
        max_latency_ms,
    } = action
    else {
        return action.clone();
    };
    let mut measured = false;
    let mut unknown = false;
    let mut best = None;
    for id in candidates {
        let Some(node) = nodes.get(id) else {
            return RuleAction::Block;
        };
        if !node_compatible(node, proto) {
            continue;
        }
        let (healthy, latency_ms) = obs.node(node);
        let Some(ms) = latency_ms else {
            unknown = true;
            continue;
        };
        measured = true;
        if healthy && ms <= *max_latency_ms && best.is_none_or(|(prev, _)| ms < prev) {
            best = Some((ms, id));
        }
    }
    // An untested or protocol-incompatible group provides no evidence for a direct fallback.
    if let Some((_, id)) = best {
        RuleAction::Proxy(id.clone())
    } else if *fallback_direct && measured && !unknown {
        RuleAction::Direct
    } else {
        RuleAction::Block
    }
}

fn group_reaches_target<'a>(
    group_id: &'a str,
    target_id: &str,
    groups: &'a HashMap<String, ProxyGroup>,
    seen: &mut HashSet<&'a str>,
) -> bool {
    if !seen.insert(group_id) {
        return false;
    }
    let Some(group) = groups.get(group_id) else {
        return false;
    };
    group.members.iter().any(|member| {
        member == target_id
            || (groups.contains_key(member.as_str())
                && group_reaches_target(member.as_str(), target_id, groups, seen))
    })
}

fn adaptive_mentions(action: &RuleAction, id: &str) -> bool {
    matches!(
        action,
        RuleAction::AdaptiveGroup { candidates, .. } if candidates.iter().any(|c| c == id)
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn observation_changes_routing(
    rules: &[RoutingRule],
    proxies: &HashMap<String, ProxyNode>,
    groups: &HashMap<String, ProxyGroup>,
    chains: &HashMap<String, ProxyChain>,
    node_obs: &HashMap<String, Arc<AtomicU64>>,
    chain_obs: &HashMap<String, Arc<AtomicU64>>,
    default_action: &RuleAction,
    default_policy: DefaultRulePolicy,
    id: &str,
    is_chain: bool,
    new_healthy: bool,
    new_latency_ms: Option<u32>,
) -> bool {
    let slot = if is_chain {
        chain_obs.get(id)
    } else {
        node_obs.get(id)
    };
    let Some(slot) = slot else {
        return false;
    };
    let (old_healthy, old_latency_ms) = decode_obs(slot.load(Ordering::Acquire));
    if (old_healthy, old_latency_ms) == (new_healthy, new_latency_ms) {
        return false;
    }
    let health_or_measured_changed =
        old_healthy != new_healthy || old_latency_ms.is_some() != new_latency_ms.is_some();

    let mut auto_fastest_groups = Vec::new();
    for group in groups.values() {
        if group.strategy == ProxyGroupStrategy::Manual {
            continue;
        }
        if !group_reaches_target(&group.id, id, groups, &mut HashSet::new()) {
            continue;
        }
        match group.strategy {
            ProxyGroupStrategy::Manual => {}
            ProxyGroupStrategy::Failover
            | ProxyGroupStrategy::LoadBalance
            | ProxyGroupStrategy::Random => {
                if health_or_measured_changed {
                    return true;
                }
            }
            ProxyGroupStrategy::AutoFastest => auto_fastest_groups.push(group.id.as_str()),
        }
    }

    let mut adaptive_actions: Vec<(&RuleAction, &[TransportProtocol])> = Vec::new();
    if !is_chain {
        const TCP_ONLY: &[TransportProtocol] = &[TransportProtocol::Tcp];
        const UDP_ONLY: &[TransportProtocol] = &[TransportProtocol::Udp];
        const BOTH: &[TransportProtocol] = &[TransportProtocol::Tcp, TransportProtocol::Udp];
        for rule in rules.iter().filter(|r| r.enabled) {
            if adaptive_mentions(&rule.action, id) {
                let protos = if rule.udp_action.is_some() || rule.protocol == TransportProtocol::Tcp
                {
                    TCP_ONLY
                } else if matches!(
                    rule.protocol,
                    TransportProtocol::Udp | TransportProtocol::Quic
                ) {
                    UDP_ONLY
                } else {
                    BOTH
                };
                adaptive_actions.push((&rule.action, protos));
            }
            if let Some(udp_action) = rule.udp_action.as_ref() {
                if adaptive_mentions(udp_action, id) {
                    adaptive_actions.push((udp_action, UDP_ONLY));
                }
            }
        }
        if default_policy.enabled && adaptive_mentions(default_action, id) {
            adaptive_actions.push((default_action, BOTH));
        }
    }

    if auto_fastest_groups.is_empty() && adaptive_actions.is_empty() {
        return false;
    }

    let frozen_nodes: HashMap<&str, (bool, Option<u32>)> = node_obs
        .iter()
        .map(|(k, v)| (k.as_str(), decode_obs(v.load(Ordering::Acquire))))
        .collect();
    let frozen_chains: HashMap<&str, (bool, Option<u32>)> = chain_obs
        .iter()
        .map(|(k, v)| (k.as_str(), decode_obs(v.load(Ordering::Acquire))))
        .collect();
    let before_obs = Observations::Frozen {
        nodes: &frozen_nodes,
        chains: &frozen_chains,
        override_obs: (id, is_chain, (old_healthy, old_latency_ms)),
    };
    let after_obs = Observations::Frozen {
        nodes: &frozen_nodes,
        chains: &frozen_chains,
        override_obs: (id, is_chain, (new_healthy, new_latency_ms)),
    };

    for group_id in auto_fastest_groups {
        for proto in [TransportProtocol::Tcp, TransportProtocol::Udp] {
            let before = resolve_target(
                group_id,
                proto,
                proxies,
                groups,
                chains,
                &before_obs,
                None,
                &[],
                0,
            )
            .map(|r| (r.action, r.via_nic));
            let after = resolve_target(
                group_id,
                proto,
                proxies,
                groups,
                chains,
                &after_obs,
                None,
                &[],
                0,
            )
            .map(|r| (r.action, r.via_nic));
            if before != after {
                return true;
            }
        }
    }
    for (action, protos) in adaptive_actions {
        for &proto in protos {
            if resolve_adaptive(action, proto, proxies, &before_obs)
                != resolve_adaptive(action, proto, proxies, &after_obs)
            {
                return true;
            }
        }
    }
    false
}
