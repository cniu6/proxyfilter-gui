use crate::core::health::{auto_members, routed, watched};
use proxyfilter_core::{
    AppConfig, ProxyGroup, ProxyGroupStrategy, ProxyNode, ProxyProtocol, RoutingRule, RuleAction,
};
use std::collections::HashSet;

fn node(id: &str) -> ProxyNode {
    ProxyNode {
        ipsec_psk: None,
        id: id.into(),
        name: id.into(),
        protocol: ProxyProtocol::Socks5,
        host: "192.0.2.1".into(),
        port: 1080,
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        tls_fragment: false,
        supports_udp: false,
        bind_nic_id: None,
        dns: Vec::new(),
        tags: vec![],
        latency_ms: None,
        healthy: false,
    }
}

fn group(id: &str, strategy: ProxyGroupStrategy, members: &[&str]) -> ProxyGroup {
    ProxyGroup {
        id: id.into(),
        name: id.into(),
        strategy,
        members: members.iter().map(|s| (*s).into()).collect(),
        ..Default::default()
    }
}

#[test]
fn only_members_of_health_driven_groups_are_rechecked() {
    let cfg = AppConfig {
        proxies: ["a", "b", "c", "d", "e"].map(node).to_vec(),
        proxy_groups: vec![
            group("manual", ProxyGroupStrategy::Manual, &["a"]),
            group(
                "fail",
                ProxyGroupStrategy::Failover,
                &["b", "inner", "ghost"],
            ),
            group("inner", ProxyGroupStrategy::Manual, &["c", "fail"]),
            group("fast", ProxyGroupStrategy::AutoFastest, &["d"]),
        ],
        ..AppConfig::default()
    };
    let expected: HashSet<String> = ["b", "c", "d"].map(String::from).into();
    assert_eq!(auto_members(&cfg), expected);
}

fn rule(action: RuleAction, enabled: bool) -> RoutingRule {
    RoutingRule {
        id: format!("{action:?}"),
        name: "r".into(),
        enabled,
        action,
        ..Default::default()
    }
}

#[test]
fn nodes_that_rules_route_through_are_kept_measured_too() {
    let cfg = AppConfig {
        proxies: ["a", "b", "c", "d", "e", "f"].map(node).to_vec(),
        proxy_groups: vec![
            group("manual", ProxyGroupStrategy::Manual, &["c", "ghost"]),
            group("fast", ProxyGroupStrategy::AutoFastest, &["f"]),
        ],
        rules: vec![
            rule(RuleAction::Proxy("a".into()), true),
            rule(RuleAction::Proxy("manual".into()), true),
            rule(RuleAction::Proxy("b".into()), false),
            rule(RuleAction::Block, true),
        ],
        default_action: RuleAction::Proxy("d".into()),
        default_rule_enabled: true,
        ..AppConfig::default()
    };
    let expected: HashSet<String> = ["a", "c", "d"].map(String::from).into();
    assert_eq!(routed(&cfg), expected);
    // A node nothing routes through (b disabled, e unused) is left alone.
    let all: HashSet<String> = ["a", "c", "d", "f"].map(String::from).into();
    assert_eq!(watched(&cfg), all);
    let off = AppConfig {
        default_rule_enabled: false,
        ..cfg
    };
    assert!(!routed(&off).contains("d"));
}
