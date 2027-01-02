//! Whole-chain probes. A chain is healthy only when every front hop opens its
//! tunnel and the exit node's TCP port answers through them. No payload or
//! credentials are sent, and the exit itself gets no proxy request.

use super::*;
use proxyfilter_core::{
    nic_members, NicMissingPolicy, ProxyGroup, ProxyGroupStrategy, ProxyNode, ShadowsocksCipher,
    UpstreamRoute,
};
use proxyfilter_engine::chain::{bare_host, reach_exit};
use proxyfilter_engine::dns::resolve_node;
use proxyfilter_engine::mixed::vpn_tunnel;
use proxyfilter_engine::nic::{connect_tcp_interface, NicFamilyMismatch};

/// Structural fingerprint of a chain hop (direct node or recursive proxy group)
/// excluding runtime probe observations (`healthy` / `latency_ms`).
#[derive(Clone, PartialEq, Eq)]
pub(super) enum HopSpec {
    Node {
        id: String,
        host: String,
        port: u16,
        protocol: ProxyProtocol,
        username: Option<String>,
        password: Option<String>,
        ipsec_psk: Option<String>,
        cipher: Option<ShadowsocksCipher>,
        tls_skip_verify: bool,
        tls_fragment: bool,
        bind_nic_id: Option<String>,
        dns: Vec<String>,
    },
    Group {
        id: String,
        strategy: ProxyGroupStrategy,
        members: Vec<String>,
        selected_member: Option<String>,
        max_latency_ms: u32,
        tolerance_ms: u32,
        fallback_direct: bool,
        bind_nic_id: Option<String>,
        expanded: Vec<HopSpec>,
    },
    Cycle(String),
    Missing(String),
}

pub(super) fn signature(hops: &[String], cfg: &AppConfig) -> Vec<HopSpec> {
    signature_in(hops, &cfg.proxies, &cfg.proxy_groups)
}

fn signature_in(hops: &[String], proxies: &[ProxyNode], groups: &[ProxyGroup]) -> Vec<HopSpec> {
    fn spec_for<'a>(
        id: &'a str,
        proxies: &'a [ProxyNode],
        groups: &'a [ProxyGroup],
        stack: &mut HashSet<&'a str>,
    ) -> HopSpec {
        if let Some(node) = proxies.iter().find(|n| n.id == id) {
            return HopSpec::Node {
                id: node.id.clone(),
                host: node.host.clone(),
                port: node.port,
                protocol: node.protocol,
                username: node.username.clone(),
                password: node.password.clone(),
                ipsec_psk: node.ipsec_psk.clone(),
                cipher: node.cipher,
                tls_skip_verify: node.tls_skip_verify,
                tls_fragment: node.tls_fragment,
                bind_nic_id: node.bind_nic_id.clone(),
                dns: node.dns.clone(),
            };
        }
        if let Some(group) = groups.iter().find(|g| g.id == id) {
            if !stack.insert(group.id.as_str()) {
                return HopSpec::Cycle(group.id.clone());
            }
            let expanded = group
                .members
                .iter()
                .map(|member| spec_for(member, proxies, groups, stack))
                .collect();
            stack.remove(group.id.as_str());
            return HopSpec::Group {
                id: group.id.clone(),
                strategy: group.strategy,
                members: group.members.clone(),
                selected_member: group.selected_member.clone(),
                max_latency_ms: group.max_latency_ms,
                tolerance_ms: group.tolerance_ms,
                fallback_direct: group.fallback_direct,
                bind_nic_id: group.bind_nic_id.clone(),
                expanded,
            };
        }
        HopSpec::Missing(id.to_owned())
    }

    let mut stack = HashSet::new();
    hops.iter()
        .map(|hop| spec_for(hop, proxies, groups, &mut stack))
        .collect()
}

/// Keep a chain's last result only when its hops (including group definitions
/// and member endpoints) and the listener are unchanged.
pub(super) fn restore(old: &AppConfig, cfg: &mut AppConfig, keep: &mut HashSet<String>) {
    let previous: HashMap<_, _> = old.proxy_chains.iter().map(|c| (&c.id, c)).collect();
    let new_proxies = &cfg.proxies;
    let new_groups = &cfg.proxy_groups;
    let same_probe = old.mixed_listen_addr == cfg.mixed_listen_addr
        && old.latency_target() == cfg.latency_target();
    for chain in &mut cfg.proxy_chains {
        chain.latency_ms = None;
        chain.healthy = false;
        let unchanged_direct_nodes = chain
            .hops
            .iter()
            .all(|hop| keep.contains(hop) || new_groups.iter().any(|g| &g.id == hop));
        if let Some(prev) = previous.get(&chain.id) {
            if prev.hops == chain.hops
                && unchanged_direct_nodes
                && same_probe
                && signature(&prev.hops, old) == signature_in(&chain.hops, new_proxies, new_groups)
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
    url: Option<&LatencyTarget>,
) -> (bool, Option<u32>, Observation) {
    let unusable = || Observation::Failed(Problem::new(tr::chain_unusable, "PF1210"));
    let Some(route) = route.filter(|r| check_route(r).is_ok()) else {
        return (false, None, unusable());
    };
    if route.via.is_empty() && route.exit.protocol.is_vpn() {
        return measure_vpn(&route.exit, guard, url).await;
    }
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
        if entry.protocol.is_vpn() {
            // Reach the exit's own address through the hops in front of it.
            let mut front = route.clone();
            let mut via = std::mem::take(&mut front.via);
            let last = via
                .pop()
                .ok_or_else(|| Problem::new(tr::chain_unusable, "PF1210"))?;
            front.exit = last;
            front.via = via;
            return vpn_tunnel(&front, bare_host(&route.exit.host), route.exit.port, guard)
                .await
                .map(|(stream, _)| stream)
                .map_err(|_| Problem::new(tr::chain_hop_failed, "PF1211"));
        }
        let targets: Vec<SocketAddr> = resolve_node(entry, bare_host(&entry.host), entry.port)
            .await
            .map_err(|_| Problem::new(tr::resolve, "PF1204"))?
            .into_iter()
            .take(8)
            .collect();
        if targets.is_empty() {
            return Err(Problem::new(tr::resolve, "PF1204"));
        }
        let mut connected = None;
        let mut last_err = Problem::new(tr::refused, "PF1208");
        let connect_deadline = start + TIMEOUT * hops;
        let total_targets = targets.len();
        for (idx, target) in targets.into_iter().enumerate() {
            if guard
                .check_listener_loop(&target.ip().to_string(), target.port(), local)
                .is_some()
            {
                return Err(Problem::new(tr::self_loop, "PF1205"));
            }
            let remaining = connect_deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                last_err = Problem::new(tr::timeout, "PF1212");
                break;
            }
            // Bound each dial so a blackholed first address leaves budget for later ones.
            let left = (total_targets - idx) as u32;
            let per_target = (remaining / left)
                .max(Duration::from_millis(250))
                .min(TIMEOUT)
                .min(remaining);
            // Same protection as a node probe: never let a running engine capture it.
            let prepare = |socket: &TcpSocket, bound: bool| {
                Ok(guard.socket_guard(bound).protect(socket, target)?)
            };
            let dial = async {
                let Some(id) = entry.bind_nic_id.as_deref() else {
                    let socket = if target.is_ipv4() {
                        TcpSocket::new_v4()?
                    } else {
                        TcpSocket::new_v6()?
                    };
                    prepare(&socket, false)?;
                    return Ok(socket.connect(target).await);
                };
                let each = per_target / nic_members(id).len().max(1) as u32;
                connect_tcp_interface(target, id, NicMissingPolicy::Block, each, prepare).await
            };
            let outcome: Result<anyhow::Result<_>, _> = timeout(per_target, dial).await;
            match outcome {
                Ok(Ok(Ok(stream))) => {
                    connected = Some(stream);
                    break;
                }
                Ok(Ok(Err(_))) => last_err = Problem::new(tr::refused, "PF1208"),
                Ok(Err(err)) if err.is::<NicFamilyMismatch>() => {
                    last_err = Problem::new(tr::bind, "PF1207");
                }
                Ok(Err(_)) => return Err(Problem::new(tr::bind, "PF1207")),
                Err(_) => last_err = Problem::new(tr::timeout, "PF1212"),
            }
        }
        let Some(stream) = connected else {
            return Err(last_err);
        };
        let stream = UpstreamStream::new(stream).map_err(|_| Problem::new(tr::socket, "PF1206"))?;
        reach_exit(stream, &route)
            .await
            .map_err(|_| Problem::new(tr::chain_hop_failed, "PF1211"))
    })
    .await;
    let elapsed = millis(start);
    let failed = |reason| (false, None, Observation::Failed(reason));
    let stream = match result {
        Ok(Ok(stream)) => stream,
        Ok(Err(reason)) => return failed(reason),
        Err(_) => return failed(Problem::new(tr::timeout, "PF1212")),
    };
    let Some(url) = url else {
        return (true, Some(elapsed), Observation::ChainReachable(elapsed));
    };
    let (split_before, split_after) = proxyfilter_engine::chain::exit_tls_fragment_flags(&route);
    match through(stream, &route.exit, split_before, split_after, url).await {
        Ok(ms) => (true, Some(ms), Observation::ChainDelay(ms)),
        Err(reason) => failed(reason),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxyfilter_core::ProxyChain;

    fn sample_node(id: &str, port: u16) -> ProxyNode {
        ProxyNode {
            ipsec_psk: None,
            id: id.into(),
            name: id.into(),
            host: "127.0.0.1".into(),
            port,
            protocol: ProxyProtocol::Socks5,
            supports_udp: false,
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            tls_fragment: false,
            bind_nic_id: None,
            dns: Vec::new(),
            tags: vec![],
            latency_ms: Some(12),
            healthy: true,
        }
    }

    #[test]
    fn group_hop_or_member_edit_invalidates_chain_probe_health() {
        let old = AppConfig {
            proxies: vec![sample_node("n1", 1080), sample_node("n2", 1081)],
            proxy_groups: vec![ProxyGroup {
                id: "g1".into(),
                name: "g1".into(),
                strategy: ProxyGroupStrategy::Manual,
                members: vec!["n1".into()],
                selected_member: Some("n1".into()),
                ..ProxyGroup::default()
            }],
            proxy_chains: vec![ProxyChain {
                id: "c1".into(),
                name: "c1".into(),
                hops: vec!["g1".into(), "n2".into()],
                notes: String::new(),
                latency_ms: Some(25),
                healthy: true,
            }],
            ..AppConfig::default()
        };

        // Editing the group's members must invalidate `c1` even though `c1.hops` is unchanged.
        let mut next = old.clone();
        next.proxy_groups[0].members = vec!["n2".into()];
        next.proxy_groups[0].selected_member = Some("n2".into());
        let kept = Probes::restore_observations(&old, &mut next);
        assert!(!kept.contains("c1"));
        assert!(!next.proxy_chains[0].healthy);
        assert_eq!(next.proxy_chains[0].latency_ms, None);

        // Editing a member node's port inside `g1` must also invalidate `c1`.
        let mut edited_member = old.clone();
        edited_member.proxies[0].port = 2080;
        let kept2 = Probes::restore_observations(&old, &mut edited_member);
        assert!(!kept2.contains("c1"));
        assert!(!edited_member.proxy_chains[0].healthy);

        // Unchanged config keeps `c1` healthy.
        let mut same = old.clone();
        let kept3 = Probes::restore_observations(&old, &mut same);
        assert!(kept3.contains("c1"));
        assert!(same.proxy_chains[0].healthy);
        assert_eq!(same.proxy_chains[0].latency_ms, Some(25));
    }

    #[test]
    fn node_dns_and_latency_url_edits_invalidate_node_and_group_chain_health() {
        let base = AppConfig {
            proxies: vec![sample_node("n1", 1080), sample_node("n2", 1081)],
            proxy_groups: vec![
                ProxyGroup {
                    id: "g1".into(),
                    name: "g1".into(),
                    strategy: ProxyGroupStrategy::Manual,
                    members: vec!["n1".into()],
                    selected_member: Some("n1".into()),
                    ..ProxyGroup::default()
                },
                ProxyGroup {
                    id: "g2".into(),
                    name: "g2".into(),
                    strategy: ProxyGroupStrategy::Manual,
                    members: vec!["n2".into()],
                    selected_member: Some("n2".into()),
                    ..ProxyGroup::default()
                },
            ],
            proxy_chains: vec![ProxyChain {
                id: "c1".into(),
                name: "c1".into(),
                hops: vec!["g1".into(), "g2".into()],
                notes: String::new(),
                latency_ms: Some(25),
                healthy: true,
            }],
            ..AppConfig::default()
        };

        // 1. Editing per-node bootstrap DNS must invalidate both the node and any chain routing via it.
        let mut dns_changed = base.clone();
        dns_changed.proxies[0].dns = vec!["1.1.1.1".into()];
        let kept_dns = Probes::restore_observations(&base, &mut dns_changed);
        assert!(!kept_dns.contains("n1"));
        assert!(!dns_changed.proxies[0].healthy);
        assert!(!kept_dns.contains("c1"));
        assert!(!dns_changed.proxy_chains[0].healthy);

        // 2. Editing latency_test_url must invalidate group-only chains as well as direct nodes.
        let mut url_changed = base.clone();
        url_changed.latency_test_url = Some(String::new());
        let kept_url = Probes::restore_observations(&base, &mut url_changed);
        assert!(!kept_url.contains("n1"));
        assert!(!kept_url.contains("c1"));
        assert!(!url_changed.proxy_chains[0].healthy);
        assert_eq!(url_changed.proxy_chains[0].latency_ms, None);
    }
}
