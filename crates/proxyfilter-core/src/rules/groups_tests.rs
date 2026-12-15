use super::*;
use crate::model::{ProxyGroup, ProxyGroupStrategy, ProxyProtocol};

fn tcp_query(proc_name: &str, domain: Option<&str>, port: u16) -> FlowQuery<'static> {
    FlowQuery {
        process_name: Box::leak(proc_name.to_owned().into_boxed_str()),
        process_path: "",
        dst_domain: domain.map(|d| -> &'static str { Box::leak(d.to_owned().into_boxed_str()) }),
        dst_ip: None,
        dst_port: port,
        protocol: TransportProtocol::Tcp,
    }
}

fn node(id: &str, latency_ms: Option<u32>, udp: bool) -> ProxyNode {
    ProxyNode {
        id: id.into(),
        name: id.into(),
        protocol: ProxyProtocol::Socks5,
        host: "127.0.0.1".into(),
        port: 1080,
        username: None,
        password: None,
        supports_udp: udp,
        bind_nic_id: None,
        latency_ms,
        healthy: latency_ms.is_some(),
        tx_bytes: 0,
        rx_bytes: 0,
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
fn proxy_group_strategies_resolve_expected_nodes() {
    let n1 = node("n1", Some(120), true);
    let n2 = node("n2", Some(35), true);
    let mut n_down = node("n3", None, true);
    n_down.healthy = false;

    let mut manual = group("g-manual", ProxyGroupStrategy::Manual, &["n1", "n2"]);
    manual.selected_member = Some("n2".into());

    let mut auto = group(
        "g-auto",
        ProxyGroupStrategy::AutoFastest,
        &["n1", "n2", "n3"],
    );
    auto.selected_member = Some("n1".into());
    auto.tolerance_ms = 20;

    let failover = group("g-fail", ProxyGroupStrategy::Failover, &["n3", "n1", "n2"]);
    let lb = group("g-lb", ProxyGroupStrategy::LoadBalance, &["n1", "n2", "n3"]);

    let rules = vec![
        RoutingRule {
            id: "r-manual".into(),
            name: "manual".into(),
            priority: 400,
            processes: vec!["manual.exe".into()],
            action: RuleAction::Proxy("g-manual".into()),
            ..Default::default()
        },
        RoutingRule {
            id: "r-auto".into(),
            name: "auto".into(),
            priority: 300,
            processes: vec!["auto.exe".into()],
            action: RuleAction::Proxy("g-auto".into()),
            ..Default::default()
        },
        RoutingRule {
            id: "r-fail".into(),
            name: "fail".into(),
            priority: 200,
            processes: vec!["fail.exe".into()],
            action: RuleAction::Proxy("g-fail".into()),
            ..Default::default()
        },
        RoutingRule {
            id: "r-lb".into(),
            name: "lb".into(),
            priority: 100,
            processes: vec!["lb.exe".into()],
            action: RuleAction::Proxy("g-lb".into()),
            ..Default::default()
        },
    ];
    let proxies = vec![n1, n2, n_down];
    let groups = vec![manual, auto, failover, lb];
    validate_routing(&rules, &proxies, &groups, &RuleAction::Direct).unwrap();
    let engine = RuleEngine::new_with_groups(rules, proxies, groups, RuleAction::Direct);

    assert_eq!(
        engine
            .preview(&tcp_query("manual.exe", Some("a.com"), 443))
            .action,
        RuleAction::Proxy("n2".into())
    );
    // Difference is 120 - 35 = 85 > tolerance 20, so switches to n2.
    assert_eq!(
        engine
            .preview(&tcp_query("auto.exe", Some("a.com"), 443))
            .action,
        RuleAction::Proxy("n2".into())
    );
    // n3 is down, so failover skips to n1.
    assert_eq!(
        engine
            .preview(&tcp_query("fail.exe", Some("a.com"), 443))
            .action,
        RuleAction::Proxy("n1".into())
    );
    // preview() must stay deterministic for load-balance without mutating live RR; evaluate() alternates.
    assert_eq!(
        engine
            .preview(&tcp_query("lb.exe", Some("a.com"), 443))
            .action,
        RuleAction::Proxy("n1".into())
    );
    assert_eq!(
        engine
            .evaluate(&tcp_query("lb.exe", Some("a.com"), 443))
            .action,
        RuleAction::Proxy("n1".into())
    );
    assert_eq!(
        engine
            .evaluate(&tcp_query("lb.exe", Some("a.com"), 443))
            .action,
        RuleAction::Proxy("n2".into())
    );
    assert_eq!(
        engine
            .evaluate(&tcp_query("lb.exe", Some("a.com"), 443))
            .action,
        RuleAction::Proxy("n1".into())
    );
}

#[test]
fn group_validation_rejects_cycles_empty_and_id_collisions() {
    let proxies = vec![node("n1", Some(10), true)];
    let cycle_a = group("g1", ProxyGroupStrategy::Manual, &["g2"]);
    let cycle_b = group("g2", ProxyGroupStrategy::Manual, &["g1"]);
    assert!(validate_routing(&[], &proxies, &[cycle_a, cycle_b], &RuleAction::Direct).is_err());

    let collision = group("n1", ProxyGroupStrategy::Manual, &["n1"]);
    assert!(validate_routing(&[], &proxies, &[collision], &RuleAction::Direct).is_err());

    let empty = group("g-empty", ProxyGroupStrategy::Manual, &[]);
    assert!(validate_routing(&[], &proxies, &[empty], &RuleAction::Direct).is_err());
}

#[test]
fn explicit_priority_sort_and_shadow_detection() {
    let high = RoutingRule {
        id: "high".into(),
        name: "Catch browser".into(),
        priority: 500,
        processes: vec!["chrome.exe".into()],
        action: RuleAction::Direct,
        ..Default::default()
    };
    let low_shadowed = RoutingRule {
        id: "low-s".into(),
        name: "Specific domain".into(),
        priority: 120,
        processes: vec!["chrome.exe".into()],
        domains: vec![".example.com".into()],
        action: RuleAction::Block,
        ..Default::default()
    };
    let other_app = RoutingRule {
        id: "other".into(),
        name: "Curl".into(),
        priority: 50,
        processes: vec!["curl.exe".into()],
        domains: vec![".example.com".into()],
        action: RuleAction::Block,
        ..Default::default()
    };
    let mut rules = vec![other_app, low_shadowed, high];
    sort_preserving_priorities(&mut rules);
    assert_eq!(
        rules.iter().map(|r| r.priority).collect::<Vec<_>>(),
        vec![500, 120, 50]
    );
    let shadows = shadowed_by(&rules);
    assert_eq!(shadows.get("low-s").copied(), Some(1));
    assert!(!shadows.contains_key("other"));

    set_rule_priority(&mut rules, "other", 999).unwrap();
    assert_eq!(rules[0].id, "other");
    assert_eq!(rules[0].priority, 999);
    assert_eq!(rules[1].priority, 500);
}
