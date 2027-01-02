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
        ipsec_psk: None,
        id: id.into(),
        name: id.into(),
        protocol: ProxyProtocol::Socks5,
        host: "127.0.0.1".into(),
        port: 1080,
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        tls_fragment: false,
        supports_udp: udp,
        bind_nic_id: None,
        dns: Vec::new(),
        tags: vec![],
        latency_ms,
        healthy: latency_ms.is_some(),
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
    let engine = RuleEngine::new_with_policy(
        rules,
        proxies,
        groups,
        RuleAction::Direct,
        DefaultRulePolicy::default(),
    );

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
    let shadows = shadowed_by_with_default(&rules, false, None);
    assert_eq!(shadows.get("low-s").copied(), Some(1));
    assert!(!shadows.contains_key("other"));
}

#[test]
fn unprobed_proxy_groups_never_fail_open_to_direct() {
    let mut unprobed = node("n-unprobed", None, true);
    unprobed.healthy = false;
    let mut g_fail = group("g-fail", ProxyGroupStrategy::Failover, &["n-unprobed"]);
    g_fail.fallback_direct = true;
    let mut g_auto = group("g-auto", ProxyGroupStrategy::AutoFastest, &["n-unprobed"]);
    g_auto.fallback_direct = true;
    let mut g_lb = group("g-lb", ProxyGroupStrategy::LoadBalance, &["n-unprobed"]);
    g_lb.fallback_direct = true;

    let rules = vec![
        RoutingRule {
            id: "r1".into(),
            name: "r1".into(),
            priority: 30,
            processes: vec!["a.exe".into()],
            action: RuleAction::Proxy("g-fail".into()),
            ..Default::default()
        },
        RoutingRule {
            id: "r2".into(),
            name: "r2".into(),
            priority: 20,
            processes: vec!["b.exe".into()],
            action: RuleAction::Proxy("g-auto".into()),
            ..Default::default()
        },
        RoutingRule {
            id: "r3".into(),
            name: "r3".into(),
            priority: 10,
            processes: vec!["c.exe".into()],
            action: RuleAction::Proxy("g-lb".into()),
            ..Default::default()
        },
    ];
    let engine = RuleEngine::new_with_policy(
        rules,
        vec![unprobed],
        vec![g_fail, g_auto, g_lb],
        RuleAction::Block,
        DefaultRulePolicy::default(),
    );
    for proc in ["a.exe", "b.exe", "c.exe"] {
        assert_eq!(
            engine.preview(&tcp_query(proc, Some("x.com"), 443)).action,
            RuleAction::Proxy("n-unprobed".into()),
            "{proc} must attempt unprobed proxy instead of failing open to Direct"
        );
    }
}

#[test]
fn group_direct_fallback_preserves_nic_and_outer_no_fallback_is_not_poisoned() {
    // 1. Outer group with fallback_direct=false must NOT become Direct because
    // an unselected sub-group has fallback_direct=true.
    let http_only = ProxyNode {
        ipsec_psk: None,
        id: "http1".into(),
        name: "http1".into(),
        protocol: ProxyProtocol::Http,
        host: "127.0.0.1".into(),
        port: 8080,
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        tls_fragment: false,
        supports_udp: false,
        bind_nic_id: Some("wan-node".into()),
        dns: Vec::new(),
        tags: vec![],
        latency_ms: Some(20),
        healthy: true,
    };
    let mut sub_allow = group("g-allow", ProxyGroupStrategy::Manual, &["http1"]);
    sub_allow.fallback_direct = true;
    let sub_deny = group("g-deny", ProxyGroupStrategy::Manual, &["http1"]);
    let mut outer = group(
        "g-outer",
        ProxyGroupStrategy::Manual,
        &["g-allow", "g-deny"],
    );
    outer.selected_member = Some("g-deny".into());
    outer.fallback_direct = false;
    outer.bind_nic_id = Some("wan-group".into());

    // 2. Measured-failed group with fallback_direct=true must preserve rule via_nic / group bind_nic_id.
    let mut dead_node = node("dead", Some(9999), true);
    dead_node.healthy = false;
    let mut g_fb = group("g-fb", ProxyGroupStrategy::Failover, &["dead"]);
    g_fb.fallback_direct = true;
    g_fb.bind_nic_id = Some("wan-group".into());

    let rules = vec![
        RoutingRule {
            id: "r-outer".into(),
            name: "outer".into(),
            priority: 30,
            processes: vec!["udp.exe".into()],
            action: RuleAction::Proxy("g-outer".into()),
            ..Default::default()
        },
        RoutingRule {
            id: "r-fb-rule-nic".into(),
            name: "fb-rule".into(),
            priority: 20,
            processes: vec!["fb1.exe".into()],
            action: RuleAction::Proxy("g-fb".into()),
            via_nic: Some("wan-rule".into()),
            ..Default::default()
        },
        RoutingRule {
            id: "r-fb-group-nic".into(),
            name: "fb-group".into(),
            priority: 10,
            processes: vec!["fb2.exe".into()],
            action: RuleAction::Proxy("g-fb".into()),
            ..Default::default()
        },
    ];
    let engine = RuleEngine::new_with_policy(
        rules,
        vec![http_only, dead_node],
        vec![sub_allow, sub_deny, outer, g_fb],
        RuleAction::Block,
        DefaultRulePolicy::default(),
    );

    // UDP query hits g-outer (TCP-only member) -> must Block, never leak Direct.
    let udp_q = FlowQuery {
        process_name: "udp.exe",
        process_path: "",
        dst_domain: Some("example.com"),
        dst_ip: None,
        dst_port: 443,
        protocol: TransportProtocol::Udp,
    };
    assert_eq!(engine.preview(&udp_q).action, RuleAction::Block);

    // TCP query hits g-outer -> outer group bind_nic_id overrides node bind_nic_id.
    let tcp_outer = engine.preview(&tcp_query("udp.exe", Some("example.com"), 443));
    assert_eq!(tcp_outer.action, RuleAction::Proxy("http1".into()));
    assert_eq!(tcp_outer.via_nic.as_deref(), Some("wan-group"));

    // Measured-failed fallback upgrades Direct to DirectNic honoring rule > group precedence.
    assert_eq!(
        engine
            .preview(&tcp_query("fb1.exe", Some("a.com"), 443))
            .action,
        RuleAction::DirectNic("wan-rule".into())
    );
    assert_eq!(
        engine
            .preview(&tcp_query("fb2.exe", Some("a.com"), 443))
            .action,
        RuleAction::DirectNic("wan-group".into())
    );
}

#[test]
fn fallback_direct_group_blocks_when_no_compatible_candidates_exist() {
    let tcp_only = ProxyNode {
        ipsec_psk: None,
        id: "http-only".into(),
        name: "http-only".into(),
        protocol: ProxyProtocol::Http,
        host: "127.0.0.1".into(),
        port: 8080,
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        tls_fragment: false,
        supports_udp: false,
        bind_nic_id: None,
        dns: Vec::new(),
        tags: vec![],
        latency_ms: Some(10),
        healthy: true,
    };
    let mut g = group("g-udp", ProxyGroupStrategy::Failover, &["http-only"]);
    g.fallback_direct = true;
    let r = RoutingRule {
        id: "r-udp".into(),
        name: "r-udp".into(),
        priority: 10,
        processes: vec!["udp-app.exe".into()],
        action: RuleAction::Proxy("g-udp".into()),
        ..Default::default()
    };
    let engine = CompiledRuleSnapshot::compile_with_groups(
        1,
        vec![r],
        vec![tcp_only],
        vec![g],
        RuleAction::Direct,
    );
    let udp_q = FlowQuery {
        process_name: "udp-app.exe",
        process_path: "",
        dst_domain: Some("example.com"),
        dst_ip: None,
        dst_port: 443,
        protocol: TransportProtocol::Udp,
    };
    assert_eq!(engine.preview(&udp_q).action, RuleAction::Block);
}

#[test]
fn group_validation_rejects_nesting_deeper_than_runtime_cap() {
    let proxies = vec![node("n1", Some(10), true)];
    let mut groups = Vec::new();
    for i in 0..9 {
        let member = if i == 8 {
            "n1".to_owned()
        } else {
            format!("g{}", i + 1)
        };
        groups.push(ProxyGroup {
            id: format!("g{i}"),
            name: format!("g{i}"),
            strategy: ProxyGroupStrategy::Manual,
            members: vec![member],
            ..Default::default()
        });
    }
    assert!(validate_routing(&[], &proxies, &groups, &RuleAction::Direct).is_err());
}

#[test]
fn a_random_group_uses_every_healthy_member_and_no_other() {
    let mut down = node("n3", Some(10), true);
    down.healthy = false;
    let proxies = vec![node("n1", Some(10), true), node("n2", Some(20), true), down];
    let groups = vec![group("g", ProxyGroupStrategy::Random, &["n1", "n2", "n3"])];
    let rules = vec![RoutingRule {
        id: "r".into(),
        name: "r".into(),
        action: RuleAction::Proxy("g".into()),
        ..Default::default()
    }];
    let engine = RuleEngine::new_with_policy(
        rules,
        proxies,
        groups,
        RuleAction::Direct,
        DefaultRulePolicy::default(),
    );
    let picked: std::collections::HashSet<String> = (0..200)
        .map(|_| {
            engine
                .evaluate(&tcp_query("any.exe", Some("a.com"), 443))
                .action
                .summary()
        })
        .collect();
    assert_eq!(picked.len(), 2);
    assert!(picked.iter().all(|label| !label.contains("n3")));
}
