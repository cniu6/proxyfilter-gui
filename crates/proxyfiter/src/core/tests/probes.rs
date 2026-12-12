use super::*;
use proxyfiter_core::{FlowQuery, ProxyNode, ProxyProtocol, TransportProtocol};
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
    core.probe_status("local").unwrap()
}

fn route(core: &UnifiedCore) -> RuleAction {
    core.rule_engine
        .preview(&FlowQuery {
            process_name: "local-test",
            process_path: "",
            dst_domain: Some("example.invalid"),
            dst_ip: None,
            dst_port: 443,
            protocol: TransportProtocol::Tcp,
        })
        .action
}

#[test]
fn on_demand_probe_updates_runtime_only_and_invalidates_changed_targets() {
    let (_dir, core, _) = fixture();
    let node = reserve();
    let mut cfg = core.config.read().clone();
    cfg.proxies.push(proxy(node.local_addr().unwrap()));
    cfg.default_action = RuleAction::AdaptiveGroup {
        candidates: vec!["local".to_owned()],
        fallback_direct: true,
        max_latency_ms: 10_000,
    };
    core.apply_config(cfg.clone()).unwrap();
    assert_eq!(route(&core), RuleAction::Block);
    assert!(core.probe_node("unknown").is_err());
    assert!(probe(&core).contains("TCP 可达"));
    assert_eq!(route(&core), RuleAction::Proxy("local".to_owned()));
    assert!(core.rule_engine.lookup_proxy("local").unwrap().healthy);
    assert!(core.persistence.load_or_default().unwrap().proxies[0]
        .latency_ms
        .is_none());
    assert_eq!(core.telemetry.snapshot(1).total_connections, 0);
    core.apply_config(cfg.clone()).unwrap();
    assert_eq!(route(&core), RuleAction::Proxy("local".to_owned()));
    cfg.proxies[0].bind_nic_id = Some("missing-local-interface".to_owned());
    core.apply_config(cfg).unwrap();
    assert!(core.probe_status("local").is_none());
    assert!(probe(&core).contains("绑定失败"));
    assert_eq!(route(&core), RuleAction::Block);
    core.shutdown().unwrap();
    assert!(core.probe_node("local").is_err());
}
