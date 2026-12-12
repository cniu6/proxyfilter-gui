use super::*;
use crate::model::ProxyProtocol;

fn query() -> FlowQuery<'static> {
    FlowQuery {
        process_name: "Editor.EXE",
        process_path: r"C:\Tools\Editor.exe",
        dst_domain: Some("Repo.Example.org."),
        dst_ip: Some("192.0.2.5".parse().unwrap()),
        dst_port: 443,
        protocol: TransportProtocol::Tcp,
    }
}

fn rule(id: &str) -> RoutingRule {
    RoutingRule {
        id: id.into(),
        name: id.into(),
        enabled: true,
        priority: 1,
        processes: vec![],
        domains: vec![],
        cidrs: vec![],
        ports: vec![],
        protocol: TransportProtocol::Any,
        preferred_engine: None,
        action: RuleAction::Block,
        anti_cheat_safe: false,
        hit_count: 0,
    }
}

fn node(id: &str, latency_ms: Option<u32>) -> ProxyNode {
    ProxyNode {
        id: id.into(),
        name: id.into(),
        protocol: ProxyProtocol::Socks5,
        host: "127.0.0.1".into(),
        port: 1080,
        username: None,
        password: None,
        supports_udp: true,
        bind_nic_id: None,
        latency_ms,
        healthy: true,
        tx_bytes: 0,
        rx_bytes: 0,
    }
}

#[test]
fn preview_and_lookup_share_a_version_without_charging_a_hit() {
    let mut r = rule("app");
    r.processes = vec!["c:/tools/ed*?.exe".into()];
    r.domains = vec![".example.org".into()];
    r.action = RuleAction::Proxy("a".into());
    let engine = RuleEngine::new(vec![r.clone()], vec![node("a", None)], RuleAction::Direct);
    let snap = engine.snapshot();
    assert_eq!(snap.preview(&query()).action, r.action);
    assert_eq!(engine.hit_snapshot()["app"], 0);
    let mut replacement = node("a", Some(8));
    replacement.port = 2020;
    assert_eq!(
        engine.hot_reload(vec![r], vec![replacement], RuleAction::Block),
        2
    );
    assert_eq!(snap.evaluate(&query()).rule_id, "app");
    assert_eq!(snap.lookup_proxy("a").unwrap().port, 1080);
    assert_eq!(engine.lookup_proxy("a").unwrap().port, 2020);
    assert_eq!(engine.hit_snapshot()["app"], 1);
}

#[test]
fn invalid_filters_cannot_open_a_route() {
    let mut r = rule("bad");
    r.action = RuleAction::Direct;
    r.ports = vec!["443".into(), "443-22".into()];
    assert!(validate_rules(&[r.clone()], &[], &RuleAction::Direct).is_err());
    let engine = RuleEngine::new(vec![r], vec![], RuleAction::Direct);
    assert_eq!(engine.evaluate(&query()).action, RuleAction::Block);
}

#[test]
fn default_group_never_falls_back_on_unknown_health() {
    let action = RuleAction::AdaptiveGroup {
        candidates: vec!["a".into()],
        fallback_direct: true,
        max_latency_ms: 100,
    };
    let engine = RuleEngine::new(vec![], vec![node("a", None)], action.clone());
    assert_eq!(engine.preview(&query()).action, RuleAction::Block);
    engine.hot_reload(vec![], vec![node("a", Some(100))], action.clone());
    assert_eq!(
        engine.evaluate(&query()).action,
        RuleAction::Proxy("a".into())
    );
    engine.hot_reload(vec![], vec![node("a", Some(101))], action);
    assert_eq!(engine.evaluate(&query()).action, RuleAction::Direct);
}
