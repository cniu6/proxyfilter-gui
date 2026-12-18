//! One table row per proxy chain: the hop path as the target, and the result
//! of the last end-to-end probe as the state.
use super::{Health, Kind, Names, ProxyRow, TypeTone};
use crate::i18n::{chains as tr, nodes as node_tr};
use proxyfilter_core::{
    preview_group_resolution_with_chains, ProxyChain, ProxyGroup, ProxyNode, TransportProtocol,
};
use std::collections::HashMap;

pub(super) fn row(
    chain: &ProxyChain,
    nodes: &[ProxyNode],
    groups: &[ProxyGroup],
    chains: &[ProxyChain],
    names: &Names<'_>,
    usage: &HashMap<String, u64>,
    probe: &impl Fn(&str) -> Option<String>,
) -> ProxyRow {
    // A chain with a hop that can't be used (credentials, an unsupported
    // protocol, a group with nothing to send to) is down before any probe.
    let usable = preview_group_resolution_with_chains(
        &chain.id,
        TransportProtocol::Tcp,
        nodes,
        groups,
        chains,
    )
    .resolved_node_id
    .is_some();
    let health = match (usable, chain.healthy, chain.latency_ms) {
        (false, _, _) => Health::Down,
        (true, true, ms) => Health::Up(ms),
        (true, false, Some(_)) => Health::Down,
        (true, false, None) => Health::Unknown,
    };
    let status = match (&health, probe(&chain.id)) {
        (Health::Up(Some(ms)), _) => node_tr::latency_ms(*ms),
        (_, Some(label)) if usable => label,
        (Health::Up(None), None) => node_tr::online().to_owned(),
        (Health::Down, _) => node_tr::unavailable().to_owned(),
        _ => node_tr::not_probed().to_owned(),
    };
    let path = chain
        .hops
        .iter()
        .map(|hop| names.label(hop))
        .collect::<Vec<_>>()
        .join(" → ");
    ProxyRow {
        kind: Kind::Chain,
        id: chain.id.clone(),
        name: chain.name.clone(),
        detail: String::new(),
        type_label: tr::type_label(chain.hops.len()),
        tone: TypeTone::Strategy,
        target: path,
        choices: Vec::new(),
        chosen: None,
        health,
        status,
        bytes: usage.get(&chain.id).copied().unwrap_or(0),
        probe_ids: vec![chain.id.clone()],
        nic: None,
    }
}
