//! One table row per proxy chain: the hop path as the target, and the result
//! of the last end-to-end probe as the state.
use super::{Context, Health, Kind, ProxyRow, TypeTone};
use crate::i18n::{chains as tr, nodes as node_tr};
use proxyfilter_core::{preview_group_resolution_with_chains, ProxyChain, TransportProtocol};

pub(super) fn row(chain: &ProxyChain, ctx: &Context<'_>) -> ProxyRow {
    // A chain with a hop that can't be used (credentials, an unsupported
    // protocol, a group with nothing to send to) is down before any probe.
    let usable = preview_group_resolution_with_chains(
        &chain.id,
        TransportProtocol::Tcp,
        ctx.nodes,
        ctx.groups,
        ctx.chains,
    )
    .resolved_node_id
    .is_some();
    let health = match (usable, chain.healthy, chain.latency_ms) {
        (false, _, _) => Health::Down,
        (true, true, ms) => Health::Up(ms),
        (true, false, Some(_)) => Health::Down,
        (true, false, None) => Health::Unknown,
    };
    let status = match (&health, (ctx.probe)(&chain.id)) {
        (Health::Up(Some(ms)), _) => node_tr::measured(*ms),
        (_, Some(label)) if usable => label,
        (Health::Up(None), None) => node_tr::online().to_owned(),
        (Health::Down, _) => node_tr::unavailable().to_owned(),
        _ => node_tr::not_probed().to_owned(),
    };
    let path = chain
        .hops
        .iter()
        .map(|hop| ctx.names.label(hop))
        .collect::<Vec<_>>()
        .join(" → ");
    // This machine only ever connects to the first hop, so that is the server
    // address to show. The exit is asked about through the whole chain.
    let (v4, v6, ip_running, ip_failed) = (ctx.ips)(&chain.id);
    let (server_v4, server_v6) = chain
        .hops
        .first()
        .filter(|id| ctx.names.node(id).is_some())
        .map(|id| (ctx.server_ips)(id))
        .unwrap_or_default();
    ProxyRow {
        kind: Kind::Chain,
        id: chain.id.clone(),
        name: chain.name.clone(),
        detail: String::new(),
        members: None,
        group_badges: Vec::new(),
        tags: Vec::new(),
        has_auth: false,
        insecure_tls: false,
        tls_fragment: false,
        type_label: tr::type_label(chain.hops.len()),
        tone: TypeTone::Strategy,
        target: path,
        choices: Vec::new(),
        chosen: None,
        health,
        status,
        bytes: ctx.usage.get(&chain.id).copied().unwrap_or(0),
        probe_ids: vec![chain.id.clone()],
        nic: None,
        v4,
        v6,
        ip_running,
        ip_failed,
        server_v4,
        server_v6,
        udp_probe: None,
        places: Vec::new(),
    }
}
