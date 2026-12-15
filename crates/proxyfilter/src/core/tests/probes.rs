use super::*;
use proxyfilter_core::{FlowQuery, ProxyNode, ProxyProtocol, TransportProtocol};
use std::time::Duration;

fn proxy(addr: SocketAddr) -> ProxyNode {
    ProxyNode {
        id: "local".to_owned(),
        name: "Local test".to_owned(),
        protocol: ProxyProtocol::Socks5,
        host: addr.ip().to_string(),
        port: addr.port(),
        username: None,
        password: None,
        supports_udp: false,
        bind_nic_id: None,
        latency_ms: Some(7),
        healthy: true,
        tx_bytes: 0,
        rx_bytes: 0,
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

#[test]
fn on_demand_probe_updates_runtime_only_and_invalidates_changed_targets() {
    let (_dir, core, _) = fixture();
    let node = reserve();
    let (initial, mut cfg) = core.config_snapshot();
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
