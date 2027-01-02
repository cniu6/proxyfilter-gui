use super::*;
use crate::model::{ProxyProtocol, ShadowsocksCipher};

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
        supports_udp: true,
        bind_nic_id: None,
        dns: Vec::new(),
        tags: vec![],
        latency_ms,
        healthy: true,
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
fn a_repeated_attempt_takes_its_hit_back() {
    let mut r = rule("stop");
    r.ports = vec!["443".into()];
    let engine = RuleEngine::new(vec![r], vec![], RuleAction::Direct);
    let snap = engine.snapshot();
    let blocked = snap.evaluate(&query());
    // Four resent SYNs of the same attempt are counted, then taken back.
    for _ in 0..4 {
        snap.uncount(&snap.evaluate(&query()));
    }
    assert_eq!(engine.hit_snapshot()["stop"], 1);
    assert_eq!(blocked.rule_id, "stop");
    let mut other = query();
    other.dst_port = 80;
    let fell_through = snap.evaluate(&other);
    assert_eq!(engine.default_hit_count(), 1);
    snap.uncount(&fell_through);
    snap.uncount(&fell_through);
    // Never below zero, and the user rule's count is untouched.
    assert_eq!(engine.default_hit_count(), 0);
    assert_eq!(engine.hit_snapshot()["stop"], 1);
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

fn selected(rule: RoutingRule, flow: &FlowQuery<'_>) -> bool {
    validate_rules(std::slice::from_ref(&rule), &[], &RuleAction::Direct).unwrap();
    RuleEngine::new(vec![rule], vec![], RuleAction::Direct)
        .preview(flow)
        .action
        == RuleAction::Block
}

#[test]
fn names_globs_and_paths_match_whole_values_only() {
    for (spec, expected) in [
        ("EDItor.exe", true),
        ("ed**to?.exe", true),
        ("*d*t*.e*e", true),
        ("editor*.exe", true),
        ("ed*", true),
        ("editor", false),
        ("*itor.e??", true),
        ("Ed*exe.bak", false),
        ("Ed*EX", false),
        (r"C:/Tools/Editor.exe", true),
        (r"c:\*\ED*tor.exe", true),
        (r"D:/Tools/Editor.exe", false),
        (r"C:/app/*", false),
    ] {
        let mut r = rule("exe");
        r.processes = vec![spec.into()];
        assert_eq!(selected(r, &query()), expected, "{spec}");
    }
    let unknown = FlowQuery {
        process_name: "",
        process_path: "",
        ..query()
    };
    let mut r = rule("any-known-process");
    r.processes = vec!["*".into()];
    assert!(!selected(r.clone(), &unknown));
    r.processes = vec!["*.exe".into(), "other.exe".into()];
    assert!(selected(
        r.clone(),
        &FlowQuery {
            process_name: "",
            ..query()
        }
    ));
    r.processes = vec![r"C:\应用\工具?.exe".into()];
    assert!(selected(
        r,
        &FlowQuery {
            process_name: "C:/应用/工具甲.exe",
            ..unknown
        }
    ));
}

#[test]
fn domain_suffix_stops_at_labels_and_accepts_one_root_dot() {
    for spec in [".example.org", "*.EXAMPLE.org."] {
        let mut r = rule("suffix");
        r.domains = vec![spec.into()];
        for host in ["example.org", "example.org.", "A.B.Example.ORG."] {
            assert!(selected(
                r.clone(),
                &FlowQuery {
                    dst_domain: Some(host),
                    ..query()
                }
            ));
        }
        for host in [
            None,
            Some("badexample.org"),
            Some("example.org.bad"),
            Some(".example.org"),
            Some("example.org.."),
            Some("x..example.org"),
        ] {
            assert!(!selected(
                r.clone(),
                &FlowQuery {
                    dst_domain: host,
                    ..query()
                }
            ));
        }
    }
    let mut r = rule("literal");
    r.domains = vec!["example.org".into()];
    assert!(!selected(r.clone(), &query()));
    r.domains.push("*REPO*".into());
    assert!(selected(r, &query()));
}

#[test]
fn simultaneous_filters_require_all_fields_and_inclusive_ranges() {
    let mut r = rule("strict");
    r.protocol = TransportProtocol::Tcp;
    r.ports = vec!["8080".into(), "440 - 443".into()];
    r.processes = vec!["editor.exe".into()];
    r.domains = vec![".example.org".into()];
    r.cidrs = vec!["192.0.2.0/24".into(), "2001:db8::/32".into()];
    for port in [439, 440, 442, 443, 444, 8080] {
        assert_eq!(
            selected(
                r.clone(),
                &FlowQuery {
                    dst_port: port,
                    ..query()
                }
            ),
            (440..=443).contains(&port) || port == 8080
        );
    }
    for (ip, expected) in [
        ("::ffff:192.0.2.5", true),
        ("2001:db8::4", true),
        ("2001:db9::1", false),
        ("192.0.3.0", false),
    ] {
        let flow = FlowQuery {
            dst_ip: Some(ip.parse().unwrap()),
            ..query()
        };
        assert_eq!(selected(r.clone(), &flow), expected);
    }
    for flow in [
        FlowQuery {
            dst_ip: None,
            ..query()
        },
        FlowQuery {
            dst_domain: None,
            ..query()
        },
        FlowQuery {
            protocol: TransportProtocol::Udp,
            ..query()
        },
        FlowQuery {
            process_name: "other.exe",
            ..query()
        },
    ] {
        assert!(!selected(r.clone(), &flow));
    }
}

#[test]
fn higher_priority_and_stable_input_order_win_across_index_buckets() {
    let mut exact = rule("exact");
    exact.processes = vec!["editor.exe".into()];
    let mut glob = rule("glob");
    glob.processes = vec!["other.exe".into(), "edit*.exe".into()];
    let mut path = rule("path");
    path.processes = vec!["C:/tools/editor.exe".into()];
    let mut disabled = rule("disabled");
    disabled.priority = i32::MAX;
    disabled.enabled = false;
    let engine = RuleEngine::new(
        vec![disabled, glob.clone(), path.clone(), exact.clone()],
        vec![],
        RuleAction::Direct,
    );
    assert_eq!(engine.evaluate(&query()).rule_id, "glob");
    assert_eq!(engine.hit_snapshot()["disabled"], 0);
    exact.priority = 10;
    engine.hot_reload(
        vec![path.clone(), glob.clone(), exact.clone()],
        vec![],
        RuleAction::Direct,
    );
    assert_eq!(engine.evaluate(&query()).rule_id, "exact");
    path.priority = 11;
    engine.hot_reload(vec![glob, exact, path], vec![], RuleAction::Direct);
    assert_eq!(engine.evaluate(&query()).rule_id, "path");
    assert!(engine.hit_snapshot().values().all(|n| *n == 1));
}

#[test]
fn malformed_specs_and_missing_references_are_rejected_even_in_mixed_lists() {
    for bad in [
        "0", "-1", "65536", "1-70000", "2-1", "abc", "5-", "", "4-5-6", "+1",
    ] {
        let mut r = rule("bad-port");
        r.ports = vec!["443".into(), bad.into()];
        assert!(
            validate_rules(&[r], &[], &RuleAction::Block).is_err(),
            "{bad}"
        );
    }
    for bad in [
        "*",
        "**",
        "*.bad.*.*",
        "bad.*.org",
        "*raw",
        ".",
        "foo..org",
        "example.org..",
        "https://example.org",
    ] {
        let mut r = rule("bad-domain");
        r.domains = vec!["example.org".into(), bad.into()];
        assert!(
            validate_rules(&[r], &[], &RuleAction::Block).is_err(),
            "{bad}"
        );
    }
    for bad in ["192.0.2.1/33", "::/129", "not-an-ip/24", ""] {
        let mut r = rule("bad-net");
        r.cidrs = vec!["::/0".into(), bad.into()];
        assert!(
            validate_rules(&[r], &[], &RuleAction::Block).is_err(),
            "{bad}"
        );
    }
    for bad in [" ", "exe\0", "C:/tools/"] {
        let mut r = rule("bad-spec");
        r.processes = vec!["ok.exe".into(), bad.into()];
        assert!(
            validate_rules(&[r], &[], &RuleAction::Block).is_err(),
            "{bad}"
        );
    }
    let n = node("a", Some(10));
    assert!(validate_rules(&[rule("id"), rule("id")], &[], &RuleAction::Block).is_err());
    assert!(validate_rules(&[], &[n.clone(), n], &RuleAction::Block).is_err());
    for action in [
        RuleAction::Proxy("missing".into()),
        RuleAction::DirectNic("".into()),
        RuleAction::AdaptiveGroup {
            candidates: vec![],
            fallback_direct: true,
            max_latency_ms: 100,
        },
        RuleAction::AdaptiveGroup {
            candidates: vec!["missing".into()],
            fallback_direct: true,
            max_latency_ms: 100,
        },
    ] {
        assert!(validate_rules(&[], &[], &action).is_err());
        assert_eq!(
            RuleEngine::new(vec![], vec![], action)
                .evaluate(&query())
                .action,
            RuleAction::Block
        );
    }
}

#[test]
fn adaptive_group_selects_first_fastest_capable_measured_node() {
    let mut r = rule("group");
    r.action = RuleAction::AdaptiveGroup {
        candidates: vec!["a".into(), "b".into(), "c".into()],
        fallback_direct: false,
        max_latency_ms: 100,
    };
    let mut a = node("a", Some(2));
    a.supports_udp = false;
    let b = node("b", Some(10));
    let c = node("c", Some(10));
    let engine = RuleEngine::new(vec![r], vec![c, b, a], RuleAction::Direct);
    assert_eq!(
        engine.preview(&query()).action,
        RuleAction::Proxy("a".into())
    );
    for protocol in [TransportProtocol::Udp, TransportProtocol::Quic] {
        assert_eq!(
            engine
                .preview(&FlowQuery {
                    protocol,
                    ..query()
                })
                .action,
            RuleAction::Proxy("b".into())
        );
    }
    let mut quic = rule("quic");
    quic.protocol = TransportProtocol::Quic;
    let mut udp = rule("udp");
    udp.protocol = TransportProtocol::Udp;
    assert!(!selected(
        quic,
        &FlowQuery {
            protocol: TransportProtocol::Udp,
            ..query()
        }
    ));
    assert!(selected(
        udp,
        &FlowQuery {
            protocol: TransportProtocol::Quic,
            ..query()
        }
    ));
}

#[test]
fn adaptive_group_skips_incompatible_nodes_for_tcp_and_udp() {
    let mut r = rule("group-compat");
    r.action = RuleAction::AdaptiveGroup {
        candidates: vec!["ss".into(), "s4".into(), "http".into()],
        fallback_direct: true,
        max_latency_ms: 100,
    };
    let mut ss = node("ss", Some(1));
    ss.protocol = ProxyProtocol::Shadowsocks;
    let mut s4 = node("s4", Some(2));
    s4.protocol = ProxyProtocol::Socks4a;
    let mut http = node("http", Some(12));
    http.protocol = ProxyProtocol::Http;
    http.supports_udp = false;

    // A Shadowsocks node with no cipher or key can never be dialed correctly,
    // so the faster SOCKS4a node wins over it for TCP.
    let engine = RuleEngine::new(
        vec![r.clone()],
        vec![ss.clone(), s4.clone(), http.clone()],
        RuleAction::Block,
    );
    assert_eq!(
        engine.preview(&query()).action,
        RuleAction::Proxy("s4".into())
    );
    // Once it is complete it is the fastest usable candidate.
    ss.cipher = Some(ShadowsocksCipher::Aes256Gcm);
    ss.password = Some("key".into());
    let engine = RuleEngine::new(
        vec![r.clone()],
        vec![ss.clone(), s4.clone(), http.clone()],
        RuleAction::Block,
    );
    assert_eq!(
        engine.preview(&query()).action,
        RuleAction::Proxy("ss".into())
    );
    // A valid Shadowsocks node with `supports_udp = true` carries UDP too.
    assert_eq!(
        engine
            .preview(&FlowQuery {
                protocol: TransportProtocol::Udp,
                ..query()
            })
            .action,
        RuleAction::Proxy("ss".into())
    );
    // With UDP disabled on it, no compatible measured UDP node remains and no direct fallback is authorized.
    ss.supports_udp = false;
    let engine = RuleEngine::new(vec![r], vec![ss, s4, http], RuleAction::Block);
    assert_eq!(
        engine
            .preview(&FlowQuery {
                protocol: TransportProtocol::Udp,
                ..query()
            })
            .action,
        RuleAction::Block
    );
}

#[test]
fn direct_fallback_requires_opt_in_and_measured_failure() {
    let group = |fallback_direct| RuleAction::AdaptiveGroup {
        candidates: vec!["a".into(), "b".into()],
        fallback_direct,
        max_latency_ms: 20,
    };
    let mut a = node("a", Some(2));
    a.healthy = false;
    let b = node("b", Some(21));
    let engine = RuleEngine::new(vec![], vec![a.clone(), b.clone()], group(false));
    assert_eq!(engine.preview(&query()).action, RuleAction::Block);
    engine.hot_reload(vec![], vec![a.clone(), b], group(true));
    assert_eq!(engine.preview(&query()).action, RuleAction::Direct);
    engine.hot_reload(vec![], vec![a, node("b", None)], group(true));
    assert_eq!(engine.preview(&query()).action, RuleAction::Block);
}

#[test]
fn imported_probe_status_and_hit_counts_are_not_measurements() {
    let mut data = serde_json::to_value(node("abc", Some(5))).unwrap();
    data["healthy"] = true.into();
    data["latency_ms"] = 1.into();
    let imported: ProxyNode = serde_json::from_value(data).unwrap();
    assert!(!imported.healthy);
    assert_eq!(imported.latency_ms, None);
    let mut data = serde_json::to_value(rule("id")).unwrap();
    data["hit_count"] = 900.into();
    let imported: RoutingRule = serde_json::from_value(data).unwrap();
    assert_eq!(imported.hit_count, 0);
}

#[test]
fn fork_isolates_candidate_rules_and_keeps_live_counters() {
    let mut r = rule("active");
    let original = RuleEngine::new(vec![r.clone()], vec![], RuleAction::Block);
    let candidate = original.fork();
    assert!(Arc::ptr_eq(&original.snapshot(), &candidate.snapshot()));
    r.action = RuleAction::Direct;
    candidate.hot_reload(vec![r], vec![], RuleAction::Direct);
    assert_eq!(original.version(), 1);
    assert_eq!(candidate.version(), 2);
    assert_eq!(candidate.preview(&query()).action, RuleAction::Direct);
    assert_eq!(original.evaluate(&query()).action, RuleAction::Block);
    assert_eq!(candidate.hit_snapshot()["active"], 1);
}

#[test]
fn independently_published_updates_keep_concurrent_evaluations() {
    use std::{sync::Barrier, thread};
    let engine = RuleEngine::new(vec![rule("watch")], vec![], RuleAction::Block);
    let start = Barrier::new(6);
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                start.wait();
                let mut last = 1;
                for _ in 0..400 {
                    let snapshot = engine.snapshot();
                    assert!(snapshot.version >= last);
                    last = snapshot.version;
                    assert_eq!(snapshot.evaluate(&query()).rule_id, "watch");
                    assert_eq!(snapshot.preview(&query()).rule_id, "watch");
                }
            });
        }
        for _ in 0..2 {
            scope.spawn(|| {
                start.wait();
                for i in 0..60 {
                    let mut r = rule("watch");
                    r.priority = i % 5;
                    engine.hot_reload(vec![r], vec![], RuleAction::Block);
                }
            });
        }
    });
    assert_eq!(engine.version(), 121);
    assert_eq!(engine.hit_snapshot()["watch"], 1_600);
}

#[test]
fn reused_index_cannot_preserve_old_actions_protocols_or_invalid_filters() {
    let mut r = rule("app");
    r.processes = vec!["editor.exe".into()];
    let engine = RuleEngine::new(vec![r.clone()], vec![], RuleAction::Block);
    let old = engine.snapshot();
    r.action = RuleAction::Direct;
    engine.hot_reload(vec![r.clone()], vec![], RuleAction::Block);
    assert!(Arc::ptr_eq(&old.index, &engine.snapshot().index));
    assert_eq!(engine.evaluate(&query()).action, RuleAction::Direct);
    assert_eq!(old.evaluate(&query()).action, RuleAction::Block);
    r.protocol = TransportProtocol::Udp;
    engine.hot_reload(vec![r.clone()], vec![], RuleAction::Block);
    assert_eq!(engine.preview(&query()).action, RuleAction::Block);
    r.protocol = TransportProtocol::Any;
    r.processes = vec!["*.com".into()];
    engine.hot_reload(vec![r.clone()], vec![], RuleAction::Block);
    assert!(!Arc::ptr_eq(&old.index, &engine.snapshot().index));
    assert_eq!(engine.evaluate(&query()).rule_id, "default");
    r.ports.push("bad".into());
    engine.hot_reload(vec![r], vec![], RuleAction::Direct);
    assert_eq!(engine.evaluate(&query()).action, RuleAction::Block);
    engine.hot_reload(vec![], vec![], RuleAction::Direct);
    assert_eq!(engine.evaluate(&query()).action, RuleAction::Direct);
}

#[test]
fn debug_output_omits_node_secrets() {
    let mut upstream = node("node", None);
    upstream.username = Some("example-user".into());
    upstream.password = Some("example-password".into());
    let diagnostic = format!("{upstream:?}");
    let snap = CompiledRuleSnapshot::compile(1, vec![], vec![upstream], RuleAction::Block);
    for text in [diagnostic, format!("{snap:#?}")] {
        assert!(!text.contains("example-user"));
        assert!(!text.contains("example-password"));
    }
}

#[test]
fn default_rule_respects_priority_ordering_and_enable_toggle() {
    let mut high = rule("high");
    high.priority = 30;
    high.domains = vec!["high.example".into()];
    high.action = RuleAction::Direct;

    let mut low = rule("low");
    low.priority = 10;
    low.domains = vec!["low.example".into()];
    low.action = RuleAction::Direct;

    // Default rule (Block) sits at priority 20: between high (30) and low (10).
    let engine = RuleEngine::new_with_policy(
        vec![high.clone(), low.clone()],
        vec![],
        vec![],
        RuleAction::Block,
        DefaultRulePolicy {
            enabled: true,
            priority: Some(20),
        },
    );
    let ask = |domain: &str| {
        engine.evaluate(&FlowQuery {
            process_name: "app.exe",
            process_path: "",
            dst_domain: Some(domain),
            dst_ip: None,
            dst_port: 443,
            protocol: TransportProtocol::Tcp,
        })
    };
    // High rule above Default wins.
    let out_high = ask("high.example");
    assert_eq!(out_high.rule_id, "high");
    assert_eq!(out_high.action, RuleAction::Direct);
    // Low rule below enabled Default is intercepted by Default (Block).
    let out_low = ask("low.example");
    assert_eq!(out_low.rule_id, "default");
    assert_eq!(out_low.action, RuleAction::Block);
    assert_eq!(engine.default_hit_count(), 1);
    // User hit_snapshot does not pollute with synthetic default keys.
    assert!(!engine.hit_snapshot().contains_key("default"));

    // Turning Default OFF lets low rule match and passes unmatched flows through Direct.
    engine.hot_reload_with_policy(
        vec![high, low],
        vec![],
        vec![],
        RuleAction::Block,
        DefaultRulePolicy {
            enabled: false,
            priority: Some(20),
        },
    );
    let out_low_after = ask("low.example");
    assert_eq!(out_low_after.rule_id, "low");
    assert_eq!(out_low_after.action, RuleAction::Direct);
    let out_miss = ask("other.example");
    assert_eq!(out_miss.rule_id, "passthrough");
    assert_eq!(out_miss.action, RuleAction::Direct);
}

/// Engines that see only an address ask first whether a domain would matter,
/// so an SSH session or an address rule never waits for a host name.
#[test]
fn domain_matters_only_when_a_domain_rule_could_still_win() {
    let mut site = rule("site");
    site.priority = 50;
    site.domains = vec!["*.site.example".into()];
    let ask = |rules: Vec<RoutingRule>, default: DefaultRulePolicy, port: u16, app: &str| {
        CompiledRuleSnapshot::compile_with_policy(
            1,
            rules,
            vec![],
            vec![],
            RuleAction::Direct,
            default,
        )
        .domain_matters(&FlowQuery {
            process_name: app,
            process_path: "",
            dst_domain: None,
            dst_ip: Some("203.0.113.7".parse().unwrap()),
            dst_port: port,
            protocol: TransportProtocol::Tcp,
        })
    };
    let plain = DefaultRulePolicy::default();
    assert!(ask(vec![site.clone()], plain, 443, "curl"));

    // Another condition of the rule already rules it out.
    let mut https_only = site.clone();
    https_only.ports = vec!["443".into()];
    assert!(ask(vec![https_only.clone()], plain, 443, "curl"));
    assert!(!ask(vec![https_only], plain, 22, "curl"));
    let mut one_app = site.clone();
    one_app.processes = vec!["Browser.exe".into()];
    assert!(ask(vec![one_app.clone()], plain, 443, "browser.exe"));
    assert!(!ask(vec![one_app], plain, 443, "curl"));
    let mut both = site.clone();
    both.cidrs = vec!["10.0.0.0/8".into()];
    assert!(!ask(vec![both.clone()], plain, 443, "curl"));
    both.match_any_host = true;
    assert!(ask(vec![both], plain, 443, "curl"));

    // A rule tried earlier already matches, whatever the domain is.
    let mut first = rule("first");
    first.priority = 60;
    assert!(!ask(vec![site.clone(), first.clone()], plain, 443, "curl"));
    first.priority = 40;
    assert!(ask(vec![site.clone(), first], plain, 443, "curl"));

    // So does a default rule placed above it, and a disabled rule never counts.
    let above = DefaultRulePolicy {
        enabled: true,
        priority: Some(70),
    };
    assert!(!ask(vec![site.clone()], above, 443, "curl"));
    site.enabled = false;
    assert!(!ask(vec![site], plain, 443, "curl"));
    assert!(!ask(vec![], plain, 443, "curl"));
}

#[test]
fn reachable_rules_follow_priority_and_stop_at_the_default_rule() {
    let at = |id: &str, priority: i32| RoutingRule {
        priority,
        ..rule(id)
    };
    let ids = |policy: DefaultRulePolicy| {
        let snap = CompiledRuleSnapshot::compile_with_policy(
            1,
            vec![at("low", 1), at("high", 9), at("mid", 5), at("mid2", 5)],
            vec![],
            vec![],
            RuleAction::Block,
            policy,
        );
        let ids: Vec<String> = snap
            .reachable_rules()
            .iter()
            .map(|r| r.id.clone())
            .collect();
        (ids, snap.fallback_action().clone())
    };
    let plain = DefaultRulePolicy::default();
    let (all, fallback) = ids(plain);
    assert_eq!(all, ["high", "mid", "mid2", "low"]);
    assert_eq!(fallback, RuleAction::Block);
    // A tie goes to the user's rule, as in `decide`.
    let floor = |enabled| DefaultRulePolicy {
        enabled,
        priority: Some(5),
    };
    assert_eq!(ids(floor(true)).0, ["high", "mid", "mid2"]);
    let (all, fallback) = ids(floor(false));
    assert_eq!(all.len(), 4);
    assert_eq!(fallback, RuleAction::Direct);
}

#[test]
fn ready_made_patterns_name_the_same_programs() {
    let sets = [
        vec!["Devin.exe".to_owned()],
        vec![r" C:\Apps\*\tool.exe ".to_owned(), "helper*".to_owned()],
        vec![],
    ];
    let ready = super::ProgramPatterns::new(sets.iter().map(Vec::as_slice));
    for (name, path) in [
        ("devin.exe", ""),
        ("tool.exe", "c:/apps/x/TOOL.exe"),
        ("Helper64.exe", r"D:\Helper64.exe"),
        ("", r"D:\DEVIN.EXE"),
        ("other.exe", ""),
    ] {
        let expected: Vec<usize> = (0..sets.len())
            .filter(|&at| super::program_matches(&sets[at], name, path))
            .collect();
        assert_eq!(
            ready.naming(name, path).collect::<Vec<_>>(),
            expected,
            "{name} {path}"
        );
    }
}

#[test]
fn program_matches_agrees_with_the_rule_matcher() {
    let fits = |pattern: &str| {
        program_matches(
            &[pattern.to_owned()],
            "Game.exe",
            r"C:\Program Files\Game\Game.exe",
        )
    };
    for pattern in [
        "game.exe",
        " GAME.EXE ",
        "g*.exe",
        "*/game/*",
        r"c:\program files\*",
    ] {
        assert!(fits(pattern), "{pattern}");
    }
    for pattern in ["game", "other.exe", "*/tools/*"] {
        assert!(!fits(pattern), "{pattern}");
    }
}

#[test]
fn ipv4_mapped_ipv6_rule_matches_canonical_ipv4_flow_and_domain_matters() {
    let mut mapped_net = rule("mapped-net");
    mapped_net.priority = 10;
    mapped_net.cidrs = vec!["::ffff:10.0.0.0/104".into()];
    mapped_net.action = RuleAction::Block;

    let mut mapped_conj = rule("mapped-conj");
    mapped_conj.priority = 20;
    mapped_conj.domains = vec!["api.example.org".into()];
    mapped_conj.cidrs = vec!["::ffff:10.0.0.0/104".into()];
    mapped_conj.action = RuleAction::Block;

    let snap =
        CompiledRuleSnapshot::compile(1, vec![mapped_conj, mapped_net], vec![], RuleAction::Direct);
    let ip_only = FlowQuery {
        process_name: "app.exe",
        process_path: "",
        dst_domain: None,
        dst_ip: Some("10.1.2.3".parse().unwrap()),
        dst_port: 443,
        protocol: TransportProtocol::Tcp,
    };
    assert!(snap.domain_matters(&ip_only));
    assert_eq!(snap.preview(&ip_only).rule_id, "mapped-net");
    assert_eq!(snap.preview(&ip_only).action, RuleAction::Block);
}

#[test]
fn uncount_on_disabled_default_passthrough_preserves_prior_default_hits() {
    let engine = RuleEngine::new(vec![], vec![], RuleAction::Block);
    let hit = engine.evaluate(&query());
    assert_eq!(hit.rule_id, "default");
    assert_eq!(engine.default_hit_count(), 1);

    engine.hot_reload_with_policy(
        vec![],
        vec![],
        vec![],
        RuleAction::Block,
        DefaultRulePolicy {
            enabled: false,
            priority: None,
        },
    );
    let snap = engine.snapshot();
    let passthrough = snap.evaluate(&query());
    assert_eq!(passthrough.rule_id, "passthrough");
    assert_eq!(snap.default_hit_count(), 1);
    snap.uncount(&passthrough);
    assert_eq!(snap.default_hit_count(), 1);
}

#[test]
fn dns_to_a_node_without_udp_falls_back_to_tcp_only_when_the_rules_proxy_it() {
    let mut tcp_only = node("a", None);
    tcp_only.supports_udp = false;
    let mut r = rule("proxied");
    r.action = RuleAction::Proxy("a".into());
    let ask = FlowQuery {
        dst_port: 53,
        protocol: TransportProtocol::Udp,
        ..query()
    };
    let engine = RuleEngine::new(vec![r.clone()], vec![tcp_only.clone()], RuleAction::Direct);
    let snap = engine.snapshot();
    assert_eq!(snap.preview(&ask).action, RuleAction::Block);
    assert_eq!(snap.dns_over_tcp(&ask).unwrap().action, r.action);
    assert_eq!(engine.hit_snapshot()["proxied"], 0);
    let other_port = FlowQuery {
        dst_port: 443,
        ..ask
    };
    assert!(snap.dns_over_tcp(&other_port).is_none());
    // A rule that blocks UDP by itself is not overridden.
    r.udp_action = Some(RuleAction::Block);
    let engine = RuleEngine::new(vec![r], vec![tcp_only], RuleAction::Direct);
    assert!(engine.snapshot().dns_over_tcp(&ask).is_none());
}

#[test]
fn a_trailing_dot_star_matches_regional_endings_and_nothing_longer() {
    let hits = |pattern: &str, host: &str| {
        let mut r = rule("site");
        r.domains = vec![pattern.into()];
        let engine = RuleEngine::new(vec![r], vec![], RuleAction::Direct);
        let mut q = query();
        q.dst_domain = Some(host);
        engine.snapshot().preview(&q).rule_id == "site"
    };
    for (pattern, host) in [
        ("google.com.*", "google.com.hk"),
        ("accounts.google.com.*", "Accounts.Google.com.AU."),
        ("*.google.co.*", "google.co.jp"),
        ("*.google.co.*", "www.google.co.uk"),
        (".google.co.*", "mail.google.co.in"),
        ("google.*", "google.hk"),
        ("google.*", "google.co.jp"),
        ("google.*", "google.com.tw"),
        ("*.google.*", "www.google.com.br"),
    ] {
        assert!(hits(pattern, host), "{pattern} should match {host}");
    }
    for (pattern, host) in [
        // Extra labels are not a regional ending.
        ("google.com.*", "google.com.evil.example"),
        ("*.google.com.*", "google.com.hk.evil.io"),
        ("*.google.co.*", "google.co.jp.example"),
        ("google.*", "google.example"),
        ("google.*", "google.evil.io"),
        // The ending is required.
        ("google.com.*", "google.com"),
        // One ending after com or co, never two.
        ("google.com.*", "google.com.com.hk"),
        ("google.co.*", "google.co.co.uk"),
        // Neither a longer name nor a subdomain without `*.`.
        ("google.com.*", "notgoogle.com.hk"),
        ("google.com.*", "www.google.com.hk"),
        ("*.google.com.*", "notgoogle.com.hk"),
    ] {
        assert!(!hits(pattern, host), "{pattern} must not match {host}");
    }
}

#[test]
fn a_dot_star_after_numbers_is_still_an_address() {
    assert!(!terms::valid_domain_term("142.250.140.*"));
    assert!(!terms::valid_domain_term("google.com.*.*"));
    assert!(terms::valid_domain_term("google.com.*"));
    assert!(terms::valid_domain_term("*.google.co.*"));
}

#[test]
fn lineage_id_and_endpoints_epoch_track_only_endpoint_changes() {
    let a = node("a", Some(10));
    let b = node("b", Some(20));
    let other_engine = RuleEngine::new(vec![], vec![a.clone()], RuleAction::Direct);
    let engine = RuleEngine::new(vec![], vec![a.clone(), b.clone()], RuleAction::Direct);
    let s1 = engine.snapshot();
    assert_eq!(s1.endpoints_epoch, 1);
    assert_ne!(s1.lineage_id, other_engine.snapshot().lineage_id);

    // Reloading rules, latency, health, or node order keeps lineage_id and endpoints_epoch.
    let mut a_obs = a.clone();
    a_obs.latency_ms = Some(99);
    a_obs.healthy = false;
    let mut r = rule("unrelated");
    r.action = RuleAction::Direct;
    engine.hot_reload(
        vec![r.clone()],
        vec![b.clone(), a_obs.clone()],
        RuleAction::Direct,
    );
    let s2 = engine.snapshot();
    assert_eq!(s2.lineage_id, s1.lineage_id);
    assert_eq!(s2.endpoints_epoch, 1);

    // Changing host increments endpoints_epoch.
    let mut a_host = a_obs.clone();
    a_host.host = "127.0.0.2".into();
    engine.hot_reload(
        vec![r.clone()],
        vec![a_host.clone(), b.clone()],
        RuleAction::Direct,
    );
    let s3 = engine.snapshot();
    assert_eq!(s3.lineage_id, s1.lineage_id);
    assert_eq!(s3.endpoints_epoch, 2);

    // Changing port increments endpoints_epoch.
    let mut a_port = a_host.clone();
    a_port.port = 1081;
    engine.hot_reload(
        vec![r.clone()],
        vec![a_port.clone(), b.clone()],
        RuleAction::Direct,
    );
    let s4 = engine.snapshot();
    assert_eq!(s4.endpoints_epoch, 3);

    // Adding a proxy increments endpoints_epoch.
    let c = node("c", None);
    engine.hot_reload(
        vec![r.clone()],
        vec![a_port.clone(), b.clone(), c],
        RuleAction::Direct,
    );
    let s5 = engine.snapshot();
    assert_eq!(s5.endpoints_epoch, 4);

    // Removing a proxy increments endpoints_epoch.
    engine.hot_reload(vec![r], vec![a_port], RuleAction::Direct);
    let s6 = engine.snapshot();
    assert_eq!(s6.endpoints_epoch, 5);
}

#[test]
fn in_place_observations_update_reads_without_advancing_version() {
    let mut a = node("a", None);
    a.healthy = false;
    let mut b = node("b", Some(50));
    b.healthy = true;
    let chain = ProxyChain {
        id: "ch".into(),
        name: "ch".into(),
        hops: vec!["a".into(), "b".into()],
        notes: String::new(),
        latency_ms: None,
        healthy: false,
    };
    let group = ProxyGroup {
        id: "g".into(),
        name: "g".into(),
        strategy: crate::model::ProxyGroupStrategy::AutoFastest,
        members: vec!["a".into(), "b".into()],
        ..Default::default()
    };
    let engine = RuleEngine::new_with_chains(
        Tables {
            rules: vec![],
            proxies: vec![a.clone(), b.clone()],
            groups: vec![group.clone()],
            chains: vec![chain.clone()],
        },
        RuleAction::Proxy("g".into()),
        DefaultRulePolicy::default(),
    );
    let snap = engine.snapshot();
    assert_eq!(engine.version(), 1);
    assert!(!engine.update_node_observation("missing", true, Some(1)));
    assert!(!engine.update_chain_observation("missing", true, Some(1)));

    assert!(engine.update_node_observation("a", true, Some(5)));
    assert!(engine.update_chain_observation("ch", true, Some(18)));
    assert_eq!(engine.version(), 1);

    let looked = snap.lookup_proxy("a").unwrap();
    assert!(looked.healthy);
    assert_eq!(looked.latency_ms, Some(5));
    let listed = snap.proxies();
    let from_list = listed.iter().find(|p| p.id == "a").unwrap();
    assert!(from_list.healthy);
    assert_eq!(from_list.latency_ms, Some(5));
    let route = snap.lookup_route("ch").unwrap();
    assert!(route.entry().healthy);
    assert_eq!(route.entry().latency_ms, Some(5));
    assert_eq!(
        engine.preview(&query()).action,
        RuleAction::Proxy("a".into())
    );

    // A forked candidate that explicitly reloads a different observation must not
    // overwrite the original engine's live slot.
    let candidate = engine.fork();
    let mut a_reset = a;
    a_reset.healthy = false;
    a_reset.latency_ms = None;
    candidate.hot_reload_with_chains(
        Tables {
            rules: vec![],
            proxies: vec![a_reset, b],
            groups: vec![group],
            chains: vec![chain],
        },
        RuleAction::Proxy("g".into()),
        DefaultRulePolicy::default(),
    );
    assert!(!candidate.lookup_proxy("a").unwrap().healthy);
    assert_eq!(candidate.lookup_proxy("a").unwrap().latency_ms, None);
    assert!(engine.lookup_proxy("a").unwrap().healthy);
    assert_eq!(engine.lookup_proxy("a").unwrap().latency_ms, Some(5));
}

#[test]
fn observation_changes_routing_distinguishes_static_and_dynamic_routes() {
    use crate::model::ProxyGroupStrategy;

    let make_group = |id: &str, strategy: ProxyGroupStrategy, members: &[&str]| ProxyGroup {
        id: id.into(),
        name: id.into(),
        strategy,
        members: members.iter().map(|m| (*m).into()).collect(),
        ..Default::default()
    };

    // 1. Direct single-node rule, Manual group, and direct chain never trigger republish.
    let mut n_direct = node("direct-n", Some(10));
    n_direct.healthy = true;
    let mut n_manual = node("manual-n", Some(20));
    n_manual.healthy = true;
    let ch_direct = ProxyChain {
        id: "ch-direct".into(),
        name: "ch-direct".into(),
        hops: vec!["direct-n".into(), "manual-n".into()],
        notes: String::new(),
        latency_ms: Some(15),
        healthy: true,
    };
    let mut r_direct = rule("r-direct");
    r_direct.action = RuleAction::Proxy("direct-n".into());
    let mut r_manual = rule("r-manual");
    r_manual.action = RuleAction::Proxy("g-manual".into());
    let mut r_chain = rule("r-chain");
    r_chain.action = RuleAction::Proxy("ch-direct".into());
    let mut r_disabled_adaptive = rule("r-disabled");
    r_disabled_adaptive.enabled = false;
    r_disabled_adaptive.action = RuleAction::AdaptiveGroup {
        candidates: vec!["direct-n".into()],
        fallback_direct: true,
        max_latency_ms: 50,
    };
    let static_snap = CompiledRuleSnapshot::compile_with_chains(
        1,
        Tables {
            rules: vec![r_direct, r_manual, r_chain, r_disabled_adaptive],
            proxies: vec![n_direct, n_manual],
            groups: vec![make_group(
                "g-manual",
                ProxyGroupStrategy::Manual,
                &["manual-n"],
            )],
            chains: vec![ch_direct],
        },
        RuleAction::Block,
        DefaultRulePolicy::default(),
    );
    assert!(!static_snap.observation_changes_routing("direct-n", false, false, None));
    assert!(!static_snap.observation_changes_routing("manual-n", false, false, Some(999)));
    assert!(!static_snap.observation_changes_routing("ch-direct", true, false, None));
    // Unchanged observation returns false.
    assert!(!static_snap.observation_changes_routing("direct-n", false, true, Some(10)));
    // Must not mutate stored atomic slots.
    assert!(static_snap.lookup_proxy("direct-n").unwrap().healthy);
    assert_eq!(
        static_snap.lookup_proxy("direct-n").unwrap().latency_ms,
        Some(10)
    );

    // 2. Failover / LoadBalance / Random ignore latency jitter but react to health & measured flips.
    for strategy in [
        ProxyGroupStrategy::Failover,
        ProxyGroupStrategy::LoadBalance,
        ProxyGroupStrategy::Random,
    ] {
        let mut g = make_group("g", strategy, &["a", "b"]);
        g.fallback_direct = true;
        let snap = CompiledRuleSnapshot::compile_with_chains(
            1,
            Tables {
                rules: vec![],
                proxies: vec![node("a", Some(20)), node("b", Some(30))],
                groups: vec![g],
                chains: vec![],
            },
            RuleAction::Proxy("g".into()),
            DefaultRulePolicy::default(),
        );
        assert!(!snap.observation_changes_routing("a", false, true, Some(80)));
        assert!(snap.observation_changes_routing("a", false, false, Some(20)));
        assert!(snap.observation_changes_routing("a", false, true, None));
        assert!(snap.lookup_proxy("a").unwrap().healthy);
        assert_eq!(snap.lookup_proxy("a").unwrap().latency_ms, Some(20));
    }

    // 3. AdaptiveGroup reacts to Block -> Proxy and exceeding max_latency_ms.
    let mut unprobed = node("a", None);
    unprobed.healthy = false;
    let adaptive_snap = CompiledRuleSnapshot::compile_with_chains(
        1,
        Tables {
            rules: vec![],
            proxies: vec![unprobed],
            groups: vec![],
            chains: vec![],
        },
        RuleAction::AdaptiveGroup {
            candidates: vec!["a".into()],
            fallback_direct: true,
            max_latency_ms: 100,
        },
        DefaultRulePolicy::default(),
    );
    assert!(adaptive_snap.observation_changes_routing("a", false, true, Some(50)));
    assert!(adaptive_snap.observation_changes_routing("a", false, false, Some(10)));
    assert!(!adaptive_snap.lookup_proxy("a").unwrap().healthy);
    assert_eq!(adaptive_snap.lookup_proxy("a").unwrap().latency_ms, None);

    // 4. AutoFastest respects tolerance_ms and checks UDP separately from TCP.
    let mut tcp_only = node("tcp", Some(10));
    tcp_only.supports_udp = false;
    let udp_a = node("ua", Some(40));
    let udp_b = node("ub", Some(55));
    let mut g_auto = make_group(
        "g-auto",
        ProxyGroupStrategy::AutoFastest,
        &["tcp", "ua", "ub"],
    );
    g_auto.selected_member = Some("ua".into());
    g_auto.tolerance_ms = 20;
    g_auto.max_latency_ms = 200;
    let auto_snap = CompiledRuleSnapshot::compile_with_chains(
        1,
        Tables {
            rules: vec![],
            proxies: vec![tcp_only, udp_a, udp_b],
            groups: vec![g_auto],
            chains: vec![],
        },
        RuleAction::Proxy("g-auto".into()),
        DefaultRulePolicy::default(),
    );
    // For UDP, ua (40) is within tolerance 20 of ub (30) -> no switch.
    assert!(!auto_snap.observation_changes_routing("ub", false, true, Some(30)));
    // For UDP, ub drops to 10 (40 > 10 + 20) -> switches member even though TCP still picks tcp.
    assert!(auto_snap.observation_changes_routing("ub", false, true, Some(10)));
    // Must not mutate atomic slots.
    assert_eq!(auto_snap.lookup_proxy("ub").unwrap().latency_ms, Some(55));

    // 5. Chain inside Failover and node inside AutoFastest hop-group of a chain.
    let ch_in_fail = ProxyChain {
        id: "ch1".into(),
        name: "ch1".into(),
        hops: vec!["h-group".into(), "exit".into()],
        notes: String::new(),
        latency_ms: Some(30),
        healthy: true,
    };
    let mut h_group = make_group("h-group", ProxyGroupStrategy::AutoFastest, &["h1", "h2"]);
    h_group.tolerance_ms = 0;
    h_group.max_latency_ms = 200;
    let ch_fail = make_group("ch-fail", ProxyGroupStrategy::Failover, &["ch1", "exit"]);
    let chain_snap = CompiledRuleSnapshot::compile_with_chains(
        1,
        Tables {
            rules: vec![],
            proxies: vec![
                node("h1", Some(20)),
                node("h2", Some(30)),
                node("exit", Some(40)),
            ],
            groups: vec![h_group, ch_fail],
            chains: vec![ch_in_fail],
        },
        RuleAction::Proxy("ch-fail".into()),
        DefaultRulePolicy::default(),
    );
    assert!(!chain_snap.observation_changes_routing("ch1", true, true, Some(90)));
    assert!(chain_snap.observation_changes_routing("ch1", true, false, Some(30)));
    assert!(!chain_snap.observation_changes_routing("h2", false, true, Some(25)));
    assert!(chain_snap.observation_changes_routing("h2", false, true, Some(5)));
}
