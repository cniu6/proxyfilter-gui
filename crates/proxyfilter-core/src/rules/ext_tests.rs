//! Extended rule fields: per-protocol actions, egress override, any-host
//! matching and the widened `cidrs` address syntax.
use super::*;
use crate::issue::{Issue, Position};
use crate::model::{ProxyProtocol, RuleSource};

fn query() -> FlowQuery<'static> {
    FlowQuery {
        process_name: "",
        process_path: "",
        dst_domain: Some("repo.example.org"),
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
        action: RuleAction::Block,
        via_nic: None,
        nic_missing_policy: Default::default(),
        udp_action: None,
        udp_egress: None,
        match_any_host: false,
        group: None,
        tags: vec![],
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
        cipher: None,
        tls_skip_verify: false,
        supports_udp: true,
        bind_nic_id: None,
        dns: Vec::new(),
        tags: vec![],
        latency_ms,
        healthy: latency_ms.is_some(),
    }
}

fn flow<'a>(
    domain: Option<&'a str>,
    ip: Option<&'a str>,
    protocol: TransportProtocol,
) -> FlowQuery<'a> {
    FlowQuery {
        process_name: "",
        process_path: "",
        dst_domain: domain,
        dst_ip: ip.map(|text| text.parse().unwrap()),
        dst_port: 443,
        protocol,
    }
}

fn either_rule(any: bool) -> RoutingRule {
    let mut r = rule("either");
    r.domains = vec!["example.org".into()];
    r.cidrs = vec!["10.0.0.0/8".into()];
    r.match_any_host = any;
    r
}

#[test]
fn any_host_matches_domain_or_address_including_partial_metadata() {
    let engine = RuleEngine::new(vec![either_rule(true)], vec![], RuleAction::Direct);
    for (domain, ip) in [
        (Some("example.org"), None),
        (None, Some("10.1.2.3")),
        (Some("other.test"), Some("10.9.9.9")),
        (Some("example.org"), Some("192.0.2.9")),
        (Some("example.org."), Some("192.0.2.9")),
    ] {
        let outcome = engine.preview(&flow(domain, ip, TransportProtocol::Tcp));
        assert_eq!(outcome.rule_id, "either", "{domain:?} {ip:?}");
    }
    for (domain, ip) in [
        (Some("other.test"), None),
        (None, Some("192.0.2.9")),
        (Some("other.test"), Some("192.0.2.9")),
        (None, None),
    ] {
        let outcome = engine.preview(&flow(domain, ip, TransportProtocol::Tcp));
        assert_eq!(outcome.rule_id, "default", "{domain:?} {ip:?}");
    }
}

#[test]
fn legacy_and_semantics_require_both_host_fields() {
    let engine = RuleEngine::new(vec![either_rule(false)], vec![], RuleAction::Direct);
    // Only a flow carrying both a matching domain and an in-range address hits.
    let both = engine.preview(&flow(
        Some("example.org"),
        Some("10.1.2.3"),
        TransportProtocol::Tcp,
    ));
    assert_eq!(both.rule_id, "either");
    for (domain, ip) in [
        (Some("example.org"), None),
        (None, Some("10.1.2.3")),
        (Some("example.org"), Some("192.0.2.9")),
        (Some("other.test"), Some("10.1.2.3")),
    ] {
        let outcome = engine.preview(&flow(domain, ip, TransportProtocol::Tcp));
        assert_eq!(outcome.rule_id, "default", "{domain:?} {ip:?}");
    }
}

#[test]
fn any_host_keeps_ports_protocol_and_process_conjunctive() {
    let mut r = either_rule(true);
    r.ports = vec!["443".into()];
    r.protocol = TransportProtocol::Tcp;
    r.processes = vec!["editor.exe".into()];
    let engine = RuleEngine::new(vec![r], vec![], RuleAction::Direct);
    let base = FlowQuery {
        process_name: "editor.exe",
        process_path: "",
        ..flow(Some("example.org"), None, TransportProtocol::Tcp)
    };
    assert_eq!(engine.preview(&base).rule_id, "either");
    for changed in [
        FlowQuery {
            dst_port: 80,
            ..base.clone()
        },
        FlowQuery {
            protocol: TransportProtocol::Udp,
            ..base.clone()
        },
        FlowQuery {
            process_name: "other.exe",
            ..base.clone()
        },
    ] {
        assert_eq!(engine.preview(&changed).rule_id, "default");
    }
}

#[test]
fn preview_never_counts_and_any_host_toggle_rebuilds_the_index() {
    let mut r = either_rule(false);
    let engine = RuleEngine::new(vec![r.clone()], vec![], RuleAction::Direct);
    let partial = flow(
        Some("example.org"),
        Some("192.0.2.9"),
        TransportProtocol::Tcp,
    );
    assert_eq!(engine.preview(&partial).rule_id, "default");
    assert_eq!(engine.hit_snapshot()["either"], 0);
    assert_eq!(engine.evaluate(&partial).rule_id, "default");
    assert_eq!(engine.hit_snapshot()["either"], 0);
    // Toggling the flag changes index content, so the AND snapshot must rebuild.
    r.match_any_host = true;
    engine.hot_reload(vec![r], vec![], RuleAction::Direct);
    assert_eq!(engine.evaluate(&partial).rule_id, "either");
    assert_eq!(engine.hit_snapshot()["either"], 1);
    // Legacy snapshots keep counters for the retained rule id.
    assert_eq!(engine.version(), 2);
}

#[test]
fn udp_action_selects_a_different_stored_action_per_protocol() {
    let mut r = rule("split");
    r.action = RuleAction::Proxy("a".into());
    r.udp_action = Some(RuleAction::Block);
    let engine = RuleEngine::new(vec![r], vec![node("a", None)], RuleAction::Direct);
    assert_eq!(
        engine.preview(&query()).action,
        RuleAction::Proxy("a".into())
    );
    for protocol in [TransportProtocol::Udp, TransportProtocol::Quic] {
        let outcome = engine.preview(&flow(Some("repo.example.org"), Some("192.0.2.5"), protocol));
        assert_eq!(outcome.rule_id, "split");
        assert_eq!(outcome.action, RuleAction::Block, "{protocol:?}");
    }
    // Rules limited to one protocol never consult udp_action.
    let mut tcp_only = rule("tcp-only");
    tcp_only.protocol = TransportProtocol::Tcp;
    tcp_only.action = RuleAction::Proxy("a".into());
    tcp_only.udp_action = Some(RuleAction::Direct);
    assert!(validate_rules(&[tcp_only], &[node("a", None)], &RuleAction::Direct).is_err());
}

#[test]
fn adaptive_group_as_udp_action_still_resolves_with_udp_capability() {
    let mut r = rule("adaptive-split");
    r.action = RuleAction::Block;
    r.udp_action = Some(RuleAction::AdaptiveGroup {
        candidates: vec!["a".into(), "b".into()],
        fallback_direct: true,
        max_latency_ms: 100,
    });
    let mut a = node("a", Some(5));
    a.supports_udp = false;
    let b = node("b", Some(10));
    let engine = RuleEngine::new(vec![r], vec![a, b], RuleAction::Direct);
    assert_eq!(engine.preview(&query()).action, RuleAction::Block);
    // TCP-capable-only candidate is skipped for UDP; the UDP-capable node wins.
    let udp = engine.preview(&flow(
        Some("repo.example.org"),
        Some("192.0.2.5"),
        TransportProtocol::Udp,
    ));
    assert_eq!(udp.action, RuleAction::Proxy("b".into()));
}

#[test]
fn via_nic_rides_the_proxy_hop_and_falls_back_with_adaptive_direct() {
    let group = |fallback| RuleAction::AdaptiveGroup {
        candidates: vec!["a".into()],
        fallback_direct: fallback,
        max_latency_ms: 100,
    };
    // Proxy action carries the override verbatim.
    let mut r = rule("proxied");
    r.action = RuleAction::Proxy("a".into());
    r.via_nic = Some("wan2".into());
    let engine = RuleEngine::new(vec![r], vec![node("a", Some(5))], RuleAction::Direct);
    let outcome = engine.preview(&query());
    assert_eq!(outcome.action, RuleAction::Proxy("a".into()));
    assert_eq!(outcome.via_nic.as_deref(), Some("wan2"));
    // Adaptive fallback to direct becomes a bound direct route on the override NIC.
    let mut r = rule("adaptive");
    r.action = group(true);
    r.via_nic = Some("wan2".into());
    let mut slow = node("a", Some(500));
    slow.healthy = false;
    let engine = RuleEngine::new(vec![r], vec![slow], RuleAction::Direct);
    let outcome = engine.preview(&query());
    assert_eq!(outcome.action, RuleAction::DirectNic("wan2".into()));
    assert_eq!(outcome.via_nic, None);
    // Block and explicit DirectNic never inherit the override.
    for action in [RuleAction::Block, RuleAction::DirectNic("wan1".into())] {
        let mut r = rule("plain");
        r.action = action.clone();
        // via_nic with a non-proxied action is rejected, so exercise decide()
        // through an allowed udp_action instead: TCP keeps the plain action.
        r.protocol = TransportProtocol::Any;
        r.udp_action = Some(RuleAction::Proxy("a".into()));
        r.via_nic = Some("wan2".into());
        let engine = RuleEngine::new(vec![r], vec![node("a", None)], RuleAction::Direct);
        let outcome = engine.preview(&query());
        assert_eq!(outcome.action, action);
        assert_eq!(outcome.via_nic, None);
        // The UDP half still proxies through the override NIC.
        let udp = engine.preview(&flow(None, None, TransportProtocol::Udp));
        assert_eq!(udp.action, RuleAction::Proxy("a".into()));
        assert_eq!(udp.via_nic.as_deref(), Some("wan2"));
    }
}

#[test]
fn extension_fields_reject_invalid_combinations_with_chinese_errors() {
    let proxies = vec![node("a", None)];
    let mut r = rule("bad");
    r.domains = vec!["example.org".into()];
    // via_nic requires a proxied action or udp_action.
    for action in [
        RuleAction::Direct,
        RuleAction::Block,
        RuleAction::DirectNic("n".into()),
    ] {
        let mut bad = r.clone();
        bad.action = action;
        bad.via_nic = Some("wan".into());
        let error = validate_rules(&[bad], &proxies, &RuleAction::Direct).unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains("第 1 条规则"), "{text}");
        assert!(text.contains("出口网卡仅适用于代理或自适应动作"), "{text}");
    }
    // An invalid NIC id is rejected even next to a proxied action.
    let mut bad = r.clone();
    bad.action = RuleAction::Proxy("a".into());
    bad.via_nic = Some(" bad ".into());
    assert!(validate_rules(&[bad], &proxies, &RuleAction::Direct).is_err());
    // udp_action needs protocol Any and a resolvable action.
    let mut bad = r.clone();
    bad.protocol = TransportProtocol::Tcp;
    bad.udp_action = Some(RuleAction::Block);
    let error = validate_rules(&[bad.clone()], &proxies, &RuleAction::Direct).unwrap_err();
    assert!(format!("{error:#}").contains("TCP/UDP 分别处理"));
    bad.protocol = TransportProtocol::Udp;
    assert!(validate_rules(&[bad], &proxies, &RuleAction::Direct).is_err());
    let mut bad = r.clone();
    bad.udp_action = Some(RuleAction::Proxy("missing".into()));
    let error = validate_rules(&[bad], &proxies, &RuleAction::Direct).unwrap_err();
    let text = format!("{error:#}");
    assert!(text.contains("第 1 条规则"), "{text}");
    assert!(text.contains("节点不存在"), "{text}");
    // match_any_host requires both host lists.
    for (domains, cidrs) in [
        (vec![], vec!["10.0.0.0/8".into()]),
        (vec!["x.org".into()], vec![]),
    ] {
        let mut bad = r.clone();
        bad.domains = domains;
        bad.cidrs = cidrs;
        bad.match_any_host = true;
        let error = validate_rules(&[bad], &proxies, &RuleAction::Direct).unwrap_err();
        assert!(format!("{error:#}").contains("任一匹配需同时填写域名与地址"));
    }
}

#[test]
fn cidrs_accept_single_ips_ranges_and_trailing_wildcards() {
    let mut r = rule("nets");
    r.cidrs = vec![
        "127.0.0.1".into(),
        "::1".into(),
        "10.1.0.0 - 10.2.0.0".into(),
        "192.168.*.*".into(),
        "2001:db8::1-2001:db8::ff".into(),
    ];
    validate_rules(&[r.clone()], &[], &RuleAction::Direct).unwrap();
    let engine = RuleEngine::new(vec![r], vec![], RuleAction::Direct);
    for (ip, expected) in [
        ("127.0.0.1", true),
        ("127.0.0.2", false),
        ("::1", true),
        ("::2", false),
        ("10.1.255.255", true),
        ("10.2.0.0", true),
        ("10.2.0.1", false),
        ("192.168.9.200", true),
        ("192.169.0.1", false),
        ("2001:db8::7f", true),
        ("2001:db8::100", false),
        // IPv4-mapped IPv6 addresses keep their canonical mapping behavior.
        ("::ffff:127.0.0.1", true),
        ("::ffff:192.168.4.4", true),
    ] {
        let outcome = engine.preview(&flow(None, Some(ip), TransportProtocol::Tcp));
        assert_eq!(outcome.rule_id == "nets", expected, "{ip}");
    }
}

#[test]
fn cidrs_reject_inverted_cross_family_and_non_trailing_wildcards() {
    for bad in [
        "10.2.0.0-10.1.0.0",
        "10.0.0.1-::1",
        "192.168.*.1",
        "*.1.1.1",
        "10.*.1.*",
        "192.168.1.1*",
        "192.168.1.?",
        "999.1.1.1",
        "1.2.3.4-5.6",
        "a-b-c",
        "10.0.0.1/",
    ] {
        let mut r = rule("bad");
        r.cidrs = vec![bad.into()];
        let error = validate_rules(&[r], &[], &RuleAction::Direct).unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains("第 1 条规则"), "{bad}: {text}");
        assert!(!text.contains(bad), "{bad}: {text}");
    }
}

#[test]
fn cidrs_expansion_is_bounded_per_entry_and_per_rule() {
    // A full wildcard still expands to a single /0, not an unbounded list.
    let mut r = rule("wide");
    r.cidrs = vec!["*.*.*.*".into()];
    validate_rules(&[r], &[], &RuleAction::Direct).unwrap();
    // Non-contiguous wildcard octets are not a valid selector.
    let mut r = rule("bad");
    r.cidrs = vec!["10.*.*.1".into()];
    assert!(validate_rules(&[r], &[], &RuleAction::Direct).is_err());
    // Single-IP entries stay cheap; the rule-wide prefix budget still applies.
    let mut r = rule("many");
    r.cidrs = vec!["10.1.2.3".into(); 600];
    assert!(validate_rules(&[r], &[], &RuleAction::Direct).is_ok());
    let mut r = rule("over");
    r.cidrs = vec!["10.1.2.3".into(); 4100];
    let error = validate_rules(&[r], &[], &RuleAction::Direct).unwrap_err();
    assert!(format!("{error:#}").contains("网段过多"));
}

#[test]
fn extended_decisions_keep_rule_source_and_validation_keeps_structured_causes() {
    // The engine still attributes the extended UDP/proxy decision to the user rule;
    // the default path keeps its own source.
    let mut r = rule("split");
    r.action = RuleAction::Proxy("a".into());
    r.udp_action = Some(RuleAction::Block);
    r.via_nic = Some("wan2".into());
    validate_rules(&[r.clone()], &[node("a", None)], &RuleAction::Direct).unwrap();
    let engine = RuleEngine::new(vec![r], vec![node("a", None)], RuleAction::Direct);
    let tcp = engine.preview(&query());
    assert_eq!(tcp.rule_source, RuleSource::User);
    assert_eq!(tcp.via_nic.as_deref(), Some("wan2"));
    let udp = engine.preview(&flow(None, None, TransportProtocol::Udp));
    assert_eq!(udp.rule_source, RuleSource::User);
    assert_eq!(udp.action, RuleAction::Block);
    assert_eq!(udp.via_nic, None);
    let fallback = RuleEngine::new(vec![], vec![], RuleAction::Direct).preview(&query());
    assert_eq!(fallback.rule_source, RuleSource::Default);

    // Validation failures stay typed and positioned, while the library diagnostic
    // keeps the actionable wording used by existing callers.
    let mut bad = rule("bad");
    bad.via_nic = Some("wan2".into());
    let error = validate_rules(&[bad], &[], &RuleAction::Direct).unwrap_err();
    assert_eq!(error.downcast_ref::<Issue>(), Some(&Issue::ViaNicAction));
    assert_eq!(error.downcast_ref::<Position>(), Some(&Position::Rule(1)));

    let mut bad = rule("bad");
    bad.cidrs = vec!["10.2.0.0-10.1.0.0".into()];
    let error = validate_rules(&[bad], &[], &RuleAction::Direct).unwrap_err();
    assert_eq!(error.downcast_ref::<Issue>(), Some(&Issue::NetworkRange));
    assert_eq!(error.downcast_ref::<Position>(), Some(&Position::Rule(1)));
}

#[test]
fn udp_egress_gives_udp_its_own_adapter() {
    use crate::model::UdpEgress;
    let mut bound = node("u", Some(5));
    bound.bind_nic_id = Some("node-nic".into());
    let nodes = vec![node("t", Some(5)), bound];
    let udp = flow(
        Some("repo.example.org"),
        Some("192.0.2.5"),
        TransportProtocol::Udp,
    );
    let mut r = rule("split");
    r.action = RuleAction::Proxy("t".into());
    r.udp_action = Some(RuleAction::Proxy("u".into()));
    r.via_nic = Some("tcp-nic".into());

    let nics = |r: &RoutingRule| {
        let engine = RuleEngine::new(vec![r.clone()], nodes.clone(), RuleAction::Block);
        let tcp = engine.preview(&query());
        let udp = engine.preview(&udp);
        assert_eq!(tcp.action, RuleAction::Proxy("t".into()));
        assert_eq!(udp.action, RuleAction::Proxy("u".into()));
        (tcp.via_nic, udp.via_nic)
    };
    let tcp_nic = Some("tcp-nic".to_owned());
    // Absent: UDP shares the rule's adapter, as before.
    assert_eq!(nics(&r), (tcp_nic.clone(), tcp_nic.clone()));
    // System: no rule adapter, so the node's own binding applies.
    r.udp_egress = Some(UdpEgress::System);
    assert_eq!(nics(&r), (tcp_nic.clone(), Some("node-nic".to_owned())));
    r.udp_egress = Some(UdpEgress::Nic("udp-nic".into()));
    assert_eq!(nics(&r), (tcp_nic, Some("udp-nic".to_owned())));
    // TCP on the system route while UDP is pinned.
    r.via_nic = None;
    assert_eq!(nics(&r), (None, Some("udp-nic".to_owned())));

    validate_rules(std::slice::from_ref(&r), &nodes, &RuleAction::Block).unwrap();
    let text = toml::to_string(&r).unwrap();
    assert!(text.contains("udp-nic"), "{text}");
    let back: RoutingRule = toml::from_str(&text).unwrap();
    assert_eq!(back.udp_egress, r.udp_egress);
    r.udp_egress = Some(UdpEgress::System);
    let back: RoutingRule = serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap();
    assert_eq!(back.udp_egress, Some(UdpEgress::System));
}

#[test]
fn udp_egress_needs_a_proxied_udp_action_and_a_valid_adapter() {
    use crate::model::UdpEgress;
    let nodes = vec![node("u", Some(5))];
    let mut r = rule("split");
    r.action = RuleAction::Direct;
    r.udp_egress = Some(UdpEgress::System);
    for udp_action in [None, Some(RuleAction::Direct), Some(RuleAction::Block)] {
        r.udp_action = udp_action;
        assert!(validate_rules(std::slice::from_ref(&r), &nodes, &RuleAction::Block).is_err());
        let mut pruned = r.clone();
        pruned.prune_udp_egress();
        assert_eq!(pruned.udp_egress, None);
    }
    r.udp_action = Some(RuleAction::Proxy("u".into()));
    r.udp_egress = Some(UdpEgress::Nic(" bad ".into()));
    assert!(validate_rules(std::slice::from_ref(&r), &nodes, &RuleAction::Block).is_err());
}

#[test]
fn adapter_bindings_reject_empty_and_malformed_nic_sets() {
    use crate::model::{ProxyGroup, ProxyGroupStrategy, UdpEgress};

    let nodes = vec![node("a", Some(5))];
    let bad_sets = [
        "",
        "failover/",
        "balance/",
        "random/",
        "failover//a",
        "failover/a//b",
        "failover/a/",
        "failover/1/2/3/4/5/6/7",
        "other/a/b",
    ];
    let good_set = "failover/eth0/eth1";

    // DirectNic on rule and default_action.
    let mut r = rule("dn");
    r.action = RuleAction::DirectNic(good_set.into());
    validate_rules(
        std::slice::from_ref(&r),
        &nodes,
        &RuleAction::DirectNic(good_set.into()),
    )
    .unwrap();
    for bad in bad_sets {
        r.action = RuleAction::DirectNic(bad.into());
        assert_eq!(
            validate_rules(std::slice::from_ref(&r), &nodes, &RuleAction::Direct)
                .unwrap_err()
                .downcast_ref::<Issue>(),
            Some(&Issue::InterfaceId),
            "DirectNic rule {bad:?}"
        );
        assert_eq!(
            validate_rules(&[], &nodes, &RuleAction::DirectNic(bad.into()))
                .unwrap_err()
                .downcast_ref::<Issue>(),
            Some(&Issue::InterfaceId),
            "DirectNic default {bad:?}"
        );
    }

    // Rule via_nic and udp_egress.
    let mut r = rule("via");
    r.action = RuleAction::Proxy("a".into());
    r.udp_action = Some(RuleAction::Proxy("a".into()));
    r.via_nic = Some(good_set.into());
    r.udp_egress = Some(UdpEgress::Nic(good_set.into()));
    validate_rules(std::slice::from_ref(&r), &nodes, &RuleAction::Direct).unwrap();
    for bad in bad_sets {
        let mut bad_via = r.clone();
        bad_via.via_nic = Some(bad.into());
        assert_eq!(
            validate_rules(&[bad_via], &nodes, &RuleAction::Direct)
                .unwrap_err()
                .downcast_ref::<Issue>(),
            Some(&Issue::ViaNicId),
            "via_nic {bad:?}"
        );
        let mut bad_udp = r.clone();
        bad_udp.udp_egress = Some(UdpEgress::Nic(bad.into()));
        assert_eq!(
            validate_rules(&[bad_udp], &nodes, &RuleAction::Direct)
                .unwrap_err()
                .downcast_ref::<Issue>(),
            Some(&Issue::ViaNicId),
            "udp_egress {bad:?}"
        );
    }

    // ProxyGroup bind_nic_id.
    let mut grp = ProxyGroup {
        id: "g1".into(),
        name: "G1".into(),
        strategy: ProxyGroupStrategy::Manual,
        members: vec!["a".into()],
        bind_nic_id: Some(good_set.into()),
        ..Default::default()
    };
    validate_routing(&[], &nodes, std::slice::from_ref(&grp), &RuleAction::Direct).unwrap();
    for bad in bad_sets {
        grp.bind_nic_id = Some(bad.into());
        assert_eq!(
            validate_routing(&[], &nodes, std::slice::from_ref(&grp), &RuleAction::Direct)
                .unwrap_err()
                .downcast_ref::<Issue>(),
            Some(&Issue::ProxyInterface),
            "group bind_nic_id {bad:?}"
        );
    }
}
