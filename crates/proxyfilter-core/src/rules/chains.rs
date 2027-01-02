//! Validation and per-flow resolution of proxy chains. A chain is a target
//! like a node or group, but resolves to an ordered list of concrete nodes.
//! Any hop that cannot resolve to a usable node makes the whole chain
//! unusable; a chain is never shortened.
use super::policy::{resolve_target, Observations, ResolvedRoute};
use super::{ProxyGroup, ProxyNode, RuleAction, TransportProtocol};
use crate::chain::{ProxyChain, UpstreamRoute, MAX_CHAIN_HOPS, MIN_CHAIN_HOPS};
use crate::issue::{Issue, Position};
use crate::model::ProxyGroupStrategy;
use anyhow::{ensure, Result};
use std::collections::{HashMap, HashSet};

fn valid_name(text: &str) -> bool {
    !text.trim().is_empty() && !text.chars().any(char::is_control)
}

fn valid_note(text: &str) -> bool {
    !text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
}

/// Whether `id`, or a group it names, transitively reaches one of `chains`.
fn reaches(
    id: &str,
    groups: &HashMap<&str, &ProxyGroup>,
    chains: &HashSet<&str>,
    seen: &mut HashSet<String>,
) -> bool {
    if chains.contains(id) {
        return true;
    }
    let Some(group) = groups.get(id) else {
        return false;
    };
    if !seen.insert(id.to_owned()) {
        return false;
    }
    group
        .members
        .iter()
        .any(|m| reaches(m, groups, chains, seen))
}

/// Check chain fields and hop references. IDs were already registered in the
/// shared target namespace by the caller.
pub(super) fn validate_chains(
    chains: &[ProxyChain],
    nodes: &HashSet<&str>,
    groups: &[ProxyGroup],
    vpn: &HashSet<&str>,
) -> Result<()> {
    let group_map: HashMap<&str, &ProxyGroup> = groups.iter().map(|g| (g.id.as_str(), g)).collect();
    let chain_ids: HashSet<&str> = chains.iter().map(|c| c.id.as_str()).collect();
    for (i, chain) in chains.iter().enumerate() {
        let pos = Position::Chain(i + 1);
        ensure!(
            valid_name(&chain.name) && valid_note(&chain.notes),
            Issue::ChainName.at(pos)
        );
        ensure!(
            (MIN_CHAIN_HOPS..=MAX_CHAIN_HOPS).contains(&chain.hops.len()),
            Issue::ChainLength.at(pos)
        );
        let mut seen = HashSet::with_capacity(chain.hops.len());
        for (at, hop) in chain.hops.iter().enumerate() {
            let hop = hop.as_str();
            ensure!(
                nodes.contains(hop) || group_map.contains_key(hop),
                Issue::ChainHop.at(pos)
            );
            ensure!(seen.insert(hop), Issue::ChainDuplicateHop.at(pos));
            ensure!(
                !reaches(hop, &group_map, &chain_ids, &mut HashSet::new()),
                Issue::ChainNestedGroup.at(pos)
            );
            // A VPN server is dialled from this machine, never through a proxy.
            ensure!(
                at == 0 || !reaches(hop, &group_map, vpn, &mut HashSet::new()),
                Issue::ChainVpnHop.at(pos)
            );
        }
    }
    Ok(())
}

/// Resolve every hop of `chain` to a concrete node that can carry `proto`,
/// entry first. Group hops pick deterministically (no round-robin advance) so
/// the decision and the later dial of the same flow agree. A group that picks
/// its member itself keeps off a node the chain already goes through, where it
/// has another that is as good; a manual selection stays as the user made it.
pub(super) fn hop_nodes<'a>(
    chain: &ProxyChain,
    proto: TransportProtocol,
    proxies: &'a HashMap<String, ProxyNode>,
    groups: &HashMap<String, ProxyGroup>,
    obs: &Observations<'_>,
) -> Option<(Vec<&'a ProxyNode>, Option<String>)> {
    let none = HashMap::new();
    // What is fixed is taken first: named nodes, then manual selections, then
    // the groups free to choose, those with the fewest members before others.
    let mut order: Vec<usize> = (0..chain.hops.len()).collect();
    order.sort_by_key(|&i| match groups.get(&chain.hops[i]) {
        None => (0, 0),
        Some(group) if group.strategy == ProxyGroupStrategy::Manual => (1, 0),
        Some(group) => (2, group.members.len()),
    });
    let mut picked: Vec<Option<&'a ProxyNode>> = vec![None; chain.hops.len()];
    let mut used: Vec<&str> = Vec::with_capacity(chain.hops.len());
    let mut entry_nic = None;
    for i in order {
        let hop = &chain.hops[i];
        let route = resolve_target(hop, proto, proxies, groups, &none, obs, None, &used, 0)?;
        let RuleAction::Proxy(node_id) = route.action else {
            return None;
        };
        if i == 0 {
            entry_nic = route.via_nic;
        }
        let node = proxies.get(&node_id)?;
        used.push(&node.id);
        picked[i] = Some(node);
    }
    Some((picked.into_iter().collect::<Option<_>>()?, entry_nic))
}

/// The path a configured chain would be dialed with right now, group hops
/// picked as a connection would pick them. `None` when `id` is not a chain or
/// a hop can't be used. The entry carries the adapter the engines dial it on.
pub fn preview_chain_route(
    id: &str,
    proxies: &[ProxyNode],
    groups: &[ProxyGroup],
    chains: &[ProxyChain],
) -> Option<UpstreamRoute> {
    let chain = chains.iter().find(|c| c.id == id)?;
    let proxies = proxies.iter().map(|p| (p.id.clone(), p.clone())).collect();
    let groups = groups.iter().map(|g| (g.id.clone(), g.clone())).collect();
    let (nodes, entry_nic) = hop_nodes(
        chain,
        TransportProtocol::Tcp,
        &proxies,
        &groups,
        &Observations::Static,
    )?;
    let mut via: Vec<ProxyNode> = nodes.into_iter().cloned().collect();
    let mut exit = via.pop()?;
    // A path of one hop is its own entry.
    via.first_mut().unwrap_or(&mut exit).bind_nic_id = entry_nic;
    Some(UpstreamRoute { via, exit })
}

/// Chain as a rule or group target. UDP and QUIC use a chain only when every
/// hop can relay them.
pub(super) fn resolve(
    chain: &ProxyChain,
    proto: TransportProtocol,
    proxies: &HashMap<String, ProxyNode>,
    groups: &HashMap<String, ProxyGroup>,
    obs: &Observations<'_>,
) -> Option<ResolvedRoute> {
    let (_, entry_nic) = hop_nodes(chain, proto, proxies, groups, obs)?;
    let (healthy, latency_ms) = obs.chain(chain);
    Some(ResolvedRoute {
        action: RuleAction::Proxy(chain.id.clone()),
        via_nic: entry_nic,
        latency_ms,
        healthy,
    })
}
