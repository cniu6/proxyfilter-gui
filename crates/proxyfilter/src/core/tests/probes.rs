use super::*;
use proxyfilter_core::{FlowQuery, ProxyNode, ProxyProtocol, TransportProtocol};
use std::time::Duration;

fn proxy(addr: SocketAddr) -> ProxyNode {
    ProxyNode {
        ipsec_psk: None,
        id: "local".to_owned(),
        name: "Local test".to_owned(),
        protocol: ProxyProtocol::Socks5,
        host: addr.ip().to_string(),
        port: addr.port(),
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        tls_fragment: false,
        supports_udp: false,
        bind_nic_id: None,
        dns: Vec::new(),
        tags: vec![],
        latency_ms: Some(7),
        healthy: true,
    }
}

fn probe(core: &UnifiedCore) -> String {
    let task = core.launch_probe("local").unwrap();
    core.runtime().block_on(async {
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .unwrap()
            .unwrap();
    });
    let text = core.probe_status("local").unwrap();
    crate::i18n::with_locale(crate::i18n::Locale::En, || {
        let english = core.probe_status("local").unwrap();
        assert_ne!(text, english);
        assert!(!english.contains('可'), "{english}");
    });
    text
}

/// These cases check plain TCP reachability, so no test address is requested.
/// `tests/latency.rs` covers the timed request.
fn tcp_only(cfg: &mut proxyfilter_core::AppConfig) {
    cfg.latency_test_url = Some(String::new());
}

fn query() -> FlowQuery<'static> {
    FlowQuery {
        process_name: "local-test",
        process_path: "",
        dst_domain: Some("example.invalid"),
        dst_ip: None,
        dst_port: 443,
        protocol: TransportProtocol::Tcp,
    }
}

fn route(core: &UnifiedCore) -> RuleAction {
    core.rule_engine.preview(&query()).action
}

fn adaptive() -> RuleAction {
    RuleAction::AdaptiveGroup {
        candidates: vec!["local".to_owned()],
        fallback_direct: true,
        max_latency_ms: 10_000,
    }
}

#[cfg(not(target_os = "macos"))]
fn closed_probe_endpoint() -> (SocketAddr, Option<tokio::net::TcpSocket>) {
    // Keep the first port bound but not listening so the connect is refused.
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let refused = socket.local_addr().unwrap();
    (refused, Some(socket))
}

#[cfg(target_os = "macos")]
fn closed_probe_endpoint() -> (SocketAddr, Option<tokio::net::TcpSocket>) {
    // XNU drops SYNs to bound non-listening TCP PCBs instead of sending RST, so
    // an unbound ephemeral loopback port is needed for immediate ECONNREFUSED.
    (free_addr(), None)
}

async fn refused_probe(include_self: bool) -> (Option<u32>, String, RuleAction) {
    let listener = reserve();
    let local = listener.local_addr().unwrap();
    let (refused, _guard) = closed_probe_endpoint();
    let mut node = proxy(refused);
    let targets = [refused, local];
    let targets = if include_self {
        &targets[..]
    } else {
        &targets[..1]
    };
    let (healthy, elapsed, message) =
        super::super::probes::measure(targets, None, local, &LoopGuard::new()).await;
    assert!(!healthy);
    node.healthy = healthy;
    node.latency_ms = elapsed;
    let rules = proxyfilter_core::RuleEngine::new(Vec::new(), vec![node], adaptive());
    (elapsed, message.to_string(), rules.preview(&query()).action)
}

#[tokio::test]
async fn rejected_second_address_is_unknown_even_after_tcp_failure() {
    let (elapsed, message, action) = refused_probe(true).await;
    assert_eq!(message, "已阻止自连接");
    assert_eq!(action, RuleAction::Block);
    assert_eq!(elapsed, None);
}

#[tokio::test]
async fn tcp_refusal_alone_is_still_measured() {
    let (elapsed, message, action) = refused_probe(false).await;
    assert_eq!(message, "TCP 连接失败");
    assert!(elapsed.is_some());
    assert_eq!(action, RuleAction::Direct);
}

fn node_named(addr: SocketAddr, id: &str) -> ProxyNode {
    let mut node = proxy(addr);
    node.id = id.to_owned();
    node
}

fn wait_for_probes(core: &UnifiedCore) {
    core.runtime().block_on(async {
        tokio::time::timeout(Duration::from_secs(10), async {
            while core.lifecycle.probes.has_pending() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("batch probes did not finish");
    });
}

#[test]
fn completed_probes_can_be_refreshed_and_cache_the_connected_server_ip() {
    let (_dir, core, _) = fixture();
    let endpoint = reserve();
    let addr = endpoint.local_addr().unwrap();
    let mut cfg = core.config.read().clone();
    tcp_only(&mut cfg);
    cfg.proxies.push(proxy(addr));
    core.apply_config(cfg).unwrap();
    assert_eq!(core.probe_all_nodes(&[]).unwrap(), 1);
    wait_for_probes(&core);
    assert_eq!(core.node_server_ip("local"), Some(addr.ip()));
    assert_eq!(core.probe_all_nodes(&[]).unwrap(), 1);
    wait_for_probes(&core);
    assert_eq!(core.node_server_ip("local"), Some(addr.ip()));
}

#[test]
fn batch_probe_queues_every_unique_node_past_the_eight_slot_limit() {
    let (_dir, core, _) = fixture();
    let mut cfg = core.config.read().clone();
    tcp_only(&mut cfg);
    let mut held = Vec::new();
    for i in 0..12 {
        let listener = reserve();
        cfg.proxies
            .push(node_named(listener.local_addr().unwrap(), &format!("n{i}")));
        held.push(listener);
    }
    core.apply_config(cfg).unwrap();

    assert_eq!(core.probe_all_nodes(&[]).unwrap(), 12);
    let (_, running) = core.lifecycle.probes.counts();
    assert!(
        running <= 8,
        "concurrency exceeded the eight-slot limit: {running}"
    );
    // A completed job is eligible for a fresh check.
    let ids: Vec<String> = (0..12).map(|i| format!("n{i}")).collect();
    wait_for_probes(&core);
    // A finished row means both the server address and the rule snapshot
    // are published. The session must already accept the next batch.
    for (id, listener) in ids.iter().zip(&held) {
        assert_eq!(
            core.node_server_ip(id),
            Some(listener.local_addr().unwrap().ip())
        );
        assert!(core.rule_engine.lookup_proxy(id).unwrap().healthy);
    }
    assert_eq!(core.probe_all_nodes(&ids).unwrap(), 12);

    wait_for_probes(&core);
    for id in &ids {
        let status = core
            .probe_status(id)
            .unwrap_or_else(|| panic!("{id} was dropped"));
        assert!(!status.contains("检测中"), "{id} never finished: {status}");
    }
    drop(held);
}

#[test]
fn batch_probe_deduplicates_repeated_ids_within_one_request() {
    let (_dir, core, _) = fixture();
    let listener = reserve();
    let mut cfg = core.config.read().clone();
    cfg.proxies
        .push(node_named(listener.local_addr().unwrap(), "dedup"));
    core.apply_config(cfg).unwrap();

    let ids = vec!["dedup".to_owned(), "dedup".to_owned(), "dedup".to_owned()];
    assert_eq!(core.probe_all_nodes(&ids).unwrap(), 1);
    // Deduplication is atomic within this request, independent of completion timing.
    wait_for_probes(&core);
    assert!(core.probe_status("dedup").is_some());
}

#[test]
fn endpoint_change_cancels_pending_probes_and_keeps_them_unknown() {
    let (_dir, core, _) = fixture();
    let listener = reserve();
    let mut cfg = core.config.read().clone();
    cfg.proxies
        .push(node_named(listener.local_addr().unwrap(), "changed"));
    core.apply_config(cfg.clone()).unwrap();
    assert_eq!(core.probe_all_nodes(&["changed".to_owned()]).unwrap(), 1);

    // The endpoint changed before the observation could be trusted.
    cfg.proxies[0].port = cfg.proxies[0].port.wrapping_add(1);
    core.apply_config(cfg).unwrap();
    wait_for_probes(&core);
    assert!(core.probe_status("changed").is_none());
    let observed = core.rule_engine.lookup_proxy("changed").unwrap();
    assert!(!observed.healthy);
    assert_eq!(observed.latency_ms, None);
}

#[test]
fn shutdown_cancels_queued_probes_and_rejects_new_ones() {
    let (_dir, core, _) = fixture();
    let listener = reserve();
    let mut cfg = core.config.read().clone();
    cfg.proxies
        .push(node_named(listener.local_addr().unwrap(), "closing"));
    core.apply_config(cfg).unwrap();
    assert_eq!(core.probe_all_nodes(&[]).unwrap(), 1);
    core.shutdown().unwrap();
    assert!(core.probe_status("closing").is_none());
    assert!(core.probe_node("closing").is_err());
}

#[test]
fn in_flight_probe_never_reverts_a_newer_policy() {
    let (_dir, core, _) = fixture();
    let listener = reserve();
    let mut cfg = core.config.read().clone();
    cfg.proxies
        .push(node_named(listener.local_addr().unwrap(), "policy"));
    core.apply_config(cfg.clone()).unwrap();
    assert_eq!(core.probe_all_nodes(&["policy".to_owned()]).unwrap(), 1);

    cfg.default_action = RuleAction::Direct;
    core.apply_config(cfg).unwrap();
    wait_for_probes(&core);
    assert_eq!(route(&core), RuleAction::Direct);
}

#[test]
fn batch_probe_reaches_both_ipv4_and_ipv6_loopback() {
    let (_dir, core, _) = fixture();
    let v4 = reserve();
    let Ok(v6) = TcpListener::bind("[::1]:0") else {
        return; // IPv6 loopback is unavailable on this host.
    };
    let mut cfg = core.config.read().clone();
    tcp_only(&mut cfg);
    cfg.proxies.push(node_named(v4.local_addr().unwrap(), "v4"));
    cfg.proxies.push(node_named(v6.local_addr().unwrap(), "v6"));
    core.apply_config(cfg).unwrap();

    assert_eq!(core.probe_all_nodes(&[]).unwrap(), 2);
    wait_for_probes(&core);
    assert!(core.probe_status("v4").unwrap().contains("可达"));
    assert!(core.probe_status("v6").unwrap().contains("可达"));
}

#[test]
fn on_demand_probe_updates_runtime_only_and_invalidates_changed_targets() {
    let (_dir, core, _) = fixture();
    let node = reserve();
    let (initial, mut cfg) = core.config_snapshot();
    tcp_only(&mut cfg);
    assert_eq!(initial, 1);
    cfg.proxies.push(proxy(node.local_addr().unwrap()));
    cfg.default_action = adaptive();
    core.apply_config(cfg.clone()).unwrap();
    assert_eq!(route(&core), RuleAction::Block);
    assert!(core.probe_node("unknown").is_err());
    let (revision, before) = core.config_snapshot();
    assert_eq!(revision, initial + 1);
    assert!(!before.proxies[0].healthy);
    let rules = core.rule_engine.version();
    assert!(probe(&core).contains("TCP 可达"));
    crate::i18n::with_locale(crate::i18n::Locale::En, || {
        assert!(core
            .probe_status("local")
            .unwrap()
            .contains("TCP reachable"));
    });
    let (after_probe, observed) = core.config_snapshot();
    assert_eq!(after_probe, revision);
    assert!(observed.proxies[0].healthy);
    assert!(core.rule_engine.version() > rules);
    assert_eq!(route(&core), RuleAction::Proxy("local".to_owned()));
    assert!(core.rule_engine.lookup_proxy("local").unwrap().healthy);
    assert!(core
        .lifecycle
        .persistence
        .load_or_default()
        .unwrap()
        .proxies[0]
        .latency_ms
        .is_none());
    assert_eq!(core.telemetry.snapshot(1).total_connections, 0);
    let applied = core.apply_config(cfg.clone()).unwrap();
    assert_eq!(applied, core.rule_engine.version());
    assert_eq!(core.config_revision(), revision + 1);
    assert_eq!(route(&core), RuleAction::Proxy("local".to_owned()));
    cfg.proxies[0].bind_nic_id = Some("missing-local-interface".to_owned());
    core.apply_config(cfg).unwrap();
    assert!(core.probe_status("local").is_none());
    assert!(probe(&core).contains("绑定失败"));
    assert_eq!(route(&core), RuleAction::Block);
    core.shutdown().unwrap();
    assert!(core.probe_node("local").is_err());
}

#[test]
fn direct_rule_probe_updates_observation_without_republishing_snapshot() {
    let (_dir, core, _) = fixture();
    let node = reserve();
    let mut cfg = core.config.read().clone();
    tcp_only(&mut cfg);
    cfg.proxies.push(proxy(node.local_addr().unwrap()));
    cfg.rules.push(proxyfilter_core::RoutingRule {
        id: "mcbe".to_owned(),
        name: "MCBE".to_owned(),
        enabled: true,
        priority: 100,
        processes: vec!["Minecraft.Windows.exe".to_owned()],
        action: RuleAction::Proxy("local".to_owned()),
        ..Default::default()
    });
    cfg.default_action = RuleAction::Direct;
    core.apply_config(cfg).unwrap();

    let version_before = core.rule_engine.version();
    assert!(!core.rule_engine.lookup_proxy("local").unwrap().healthy);
    assert!(probe(&core).contains("TCP 可达"));
    assert_eq!(core.rule_engine.version(), version_before);
    let obs = core.rule_engine.lookup_proxy("local").unwrap();
    assert!(obs.healthy);
    assert!(obs.latency_ms.is_some());
    assert!(core.config.read().proxies[0].healthy);
    assert!(core.config.read().proxies[0].latency_ms.is_some());

    // Repeated probe also skips republish.
    assert!(probe(&core).contains("TCP 可达"));
    assert_eq!(core.rule_engine.version(), version_before);
}

#[test]
fn udp_probe_tracks_config_changes_and_closing_session() {
    let (_dir, core, _) = fixture();
    let listener = reserve();
    let mut cfg = core.config.read().clone();
    let mut node = proxy(listener.local_addr().unwrap());
    node.supports_udp = true;
    cfg.proxies.push(node);
    core.apply_config(cfg.clone()).unwrap();

    // Calling probe_node_udp starts an async probe against the local endpoint.
    assert_eq!(core.probe_node_udp("local").unwrap(), 1);
    assert!(core.udp_probe_state("local").is_some());

    // Toggling `supports_udp` off must invalidate the prior UDP probe entry.
    cfg.proxies[0].supports_udp = false;
    core.apply_config(cfg.clone()).unwrap();
    assert!(core.udp_probe_state("local").is_none());
    assert_eq!(core.probe_node_udp("local").unwrap(), 0);

    // Closing session rejects new UDP probes.
    core.shutdown().unwrap();
    assert!(core.probe_node_udp("local").is_err());
}

#[test]
#[cfg(feature = "console")]
fn a_layer_of_a_chain_uses_the_member_the_whole_chain_would() {
    use proxyfilter_core::{ProxyGroup, ProxyGroupStrategy};
    let node = |id: &str, port| ProxyNode {
        id: id.to_owned(),
        ..proxy(SocketAddr::from(([127, 0, 0, 1], port)))
    };
    let cfg = AppConfig {
        proxies: vec![node("a", 1001), node("b", 1002)],
        proxy_groups: vec![ProxyGroup {
            id: "g".to_owned(),
            name: "g".to_owned(),
            strategy: ProxyGroupStrategy::Failover,
            members: vec!["a".to_owned(), "b".to_owned()],
            ..Default::default()
        }],
        ..AppConfig::default()
    };
    let ids = |hops: &[&str], n| {
        let hops: Vec<String> = hops.iter().map(|h| (*h).to_owned()).collect();
        let route = crate::core::probes::draft_layer(&hops, n, &cfg).unwrap();
        let mut ids: Vec<String> = route.via.into_iter().map(|node| node.id).collect();
        ids.push(route.exit.id);
        ids
    };
    // Alone the group would take `a`; with `a` behind it, it takes `b`.
    assert_eq!(ids(&["g", "a"], 1), ["b"]);
    assert_eq!(ids(&["g", "a"], 2), ["b", "a"]);
    // A later hop that can't be used leaves the front layers testable.
    assert_eq!(ids(&["g", "missing"], 1), ["a"]);
}
