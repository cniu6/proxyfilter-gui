//! Whole-chain probes. A chain is healthy only when every front hop opens its
//! tunnel and the exit node's TCP port answers through them. No payload or
//! credentials are sent, and the exit itself gets no proxy request.

use super::*;
use proxyfilter_core::UpstreamRoute;
use proxyfilter_engine::chain::{bare_host, check_route, reach_exit};

/// Keep a chain's last result only when its hops and the listener are unchanged.
pub(super) fn restore(old: &AppConfig, cfg: &mut AppConfig, keep: &mut HashSet<String>) {
    let previous: HashMap<_, _> = old.proxy_chains.iter().map(|c| (&c.id, c)).collect();
    for chain in &mut cfg.proxy_chains {
        chain.latency_ms = None;
        chain.healthy = false;
        let unchanged_hops = chain
            .hops
            .iter()
            .all(|hop| keep.contains(hop) || cfg.proxy_groups.iter().any(|g| &g.id == hop));
        if let Some(prev) = previous.get(&chain.id) {
            if prev.hops == chain.hops
                && unchanged_hops
                && old.mixed_listen_addr == cfg.mixed_listen_addr
            {
                chain.latency_ms = prev.latency_ms;
                chain.healthy = prev.healthy;
                keep.insert(chain.id.clone());
            }
        }
    }
}

pub(super) async fn measure_chain(
    route: Option<UpstreamRoute>,
    local: SocketAddr,
    guard: &LoopGuard,
) -> (bool, Option<u32>, Observation) {
    let unusable = || Observation::Failed(Problem::new(tr::chain_unusable, "PF1210"));
    let Some(route) = route.filter(|r| check_route(r).is_ok()) else {
        return (false, None, unusable());
    };
    let hops = route.via.len() as u32 + 1;
    let start = Instant::now();
    let result = timeout(TIMEOUT * hops, async {
        for node in route.via.iter().chain(std::iter::once(&route.exit)) {
            if guard
                .check_listener_loop(bare_host(&node.host), node.port, local)
                .is_some()
            {
                return Err(Problem::new(tr::self_loop, "PF1205"));
            }
        }
        let entry = route.entry();
        let target = lookup_host((bare_host(&entry.host), entry.port))
            .await
            .map_err(|_| Problem::new(tr::resolve, "PF1204"))?
            .next()
            .ok_or(Problem::new(tr::resolve, "PF1204"))?;
        if guard
            .check_listener_loop(&target.ip().to_string(), target.port(), local)
            .is_some()
        {
            return Err(Problem::new(tr::self_loop, "PF1205"));
        }
        let socket = if target.is_ipv4() {
            TcpSocket::new_v4()
        } else {
            TcpSocket::new_v6()
        }
        .map_err(|_| Problem::new(tr::socket, "PF1206"))?;
        if let Some(id) = entry.bind_nic_id.as_deref() {
            bind_tcp_interface(&socket, target, id)
                .await
                .map_err(|_| Problem::new(tr::bind, "PF1207"))?;
        }
        // Same protection as a node probe: never let a running engine capture it.
        guard
            .socket_guard(entry.bind_nic_id.is_some())
            .protect(&socket, target)
            .map_err(|_| Problem::new(tr::bind, "PF1207"))?;
        let mut stream = socket
            .connect(target)
            .await
            .map_err(|_| Problem::new(tr::refused, "PF1208"))?;
        reach_exit(&mut stream, &route)
            .await
            .map_err(|_| Problem::new(tr::chain_hop_failed, "PF1211"))
    })
    .await;
    let elapsed = start.elapsed().as_millis().min(u32::MAX as u128) as u32;
    match result {
        Ok(Ok(())) => (true, Some(elapsed), Observation::ChainReachable(elapsed)),
        Ok(Err(reason)) => (false, None, Observation::Failed(reason)),
        Err(_) => (
            false,
            None,
            Observation::Failed(Problem::new(tr::timeout, "PF1212")),
        ),
    }
}
