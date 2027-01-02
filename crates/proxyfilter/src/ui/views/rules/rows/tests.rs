use super::*;
use proxyfilter_core::{
    evaluation_order, ProxyProtocol, RoutingRule, RuleAction, TransportProtocol,
};
use std::collections::HashMap;

fn rule(id: &str, priority: i32, action: RuleAction) -> RoutingRule {
    RoutingRule {
        id: id.into(),
        name: format!("规则{id}"),
        priority,
        enabled: true,
        processes: vec![],
        domains: vec![],
        cidrs: vec![],
        ports: vec![],
        protocol: TransportProtocol::Any,
        action,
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

fn nodes() -> Vec<ProxyNode> {
    vec![ProxyNode {
        ipsec_psk: None,
        id: "node-a".into(),
        name: "家宽".into(),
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
        latency_ms: None,
        healthy: true,
    }]
}

#[test]
fn rows_follow_evaluation_order_with_ties_and_extremes() {
    let rules = vec![
        rule("low", -5, RuleAction::Direct),
        rule("top", i32::MAX, RuleAction::Block),
        rule("tie-b", 10, RuleAction::Direct),
        rule("tie-a", 10, RuleAction::Direct),
        rule("min", i32::MIN, RuleAction::Direct),
    ];
    let order = evaluation_order(&rules);
    let rows = build_rows(&rules, &order, &nodes(), &HashMap::new(), &HashMap::new());
    let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["top", "tie-b", "tie-a", "low", "min"]);
    assert_eq!(rows[0].position, 1);
    assert_eq!(rows[4].position, 5);
}

#[test]
fn action_labels_never_leak_identifiers() {
    let nodes = nodes();
    let mut secret = rule("r", 1, RuleAction::Proxy("node-a".into()));
    secret.via_nic = Some("{374A5B6C-0000-1111-2222-333344445555}".into());
    let rows = build_rows(&[secret], &[0], &nodes, &HashMap::new(), &HashMap::new());
    let label = &rows[0].action.label;
    assert_eq!(label, "代理 · 家宽");
    assert!(rows[0].action.via_nic);
    assert!(!label.contains("node-a") && !label.contains('{'));

    // DirectNic and missing nodes stay masked too.
    let mut nic = rule("n", 1, RuleAction::DirectNic("secret-nic-id".into()));
    nic.udp_action = Some(RuleAction::Proxy("gone".into()));
    let rows = build_rows(&[nic], &[0], &nodes, &HashMap::new(), &HashMap::new());
    assert_eq!(rows[0].action.label, "指定网卡直连");
    assert_eq!(
        rows[0].action.udp_label.as_deref(),
        Some("UDP: 代理 · 目标缺失 · 系统默认")
    );
    for text in [
        rows[0].action.label.as_str(),
        rows[0].action.udp_label.as_deref().unwrap(),
    ] {
        assert!(!text.contains("secret-nic-id") && !text.contains("gone"));
    }

    // A UDP side on its own adapter names it, masked like any other.
    let mut split = rule("s", 1, RuleAction::Proxy("node-a".into()));
    split.udp_action = Some(RuleAction::Proxy("node-a".into()));
    split.udp_egress = Some(proxyfilter_core::UdpEgress::Nic("udp-secret".into()));
    let rows = build_rows(&[split], &[0], &nodes, &HashMap::new(), &HashMap::new());
    assert_eq!(
        rows[0].action.udp_label.as_deref(),
        Some("UDP: 代理 · 家宽 · 指定网卡")
    );

    // Empty and overlong via_nic values only flip the flag.
    for nic_id in ["".to_owned(), "x".repeat(4096)] {
        let mut r = rule("v", 1, RuleAction::Proxy("node-a".into()));
        r.via_nic = Some(nic_id);
        let rows = build_rows(&[r], &[0], &nodes, &HashMap::new(), &HashMap::new());
        assert!(rows[0].action.via_nic);
        assert!(!rows[0].action.label.contains('x'));
    }
}

#[test]
fn host_logic_covers_all_four_combinations() {
    let cases = [
        (vec![], vec![], false, HostLogic::None),
        (vec!["a.com".into()], vec![], false, HostLogic::Single),
        (vec![], vec!["10.0.0.0/8".into()], false, HostLogic::Single),
        (
            vec!["a.com".into()],
            vec!["10.0.0.0/8".into()],
            false,
            HostLogic::And,
        ),
        (
            vec!["a.com".into()],
            vec!["10.0.0.0/8".into()],
            true,
            HostLogic::Or,
        ),
    ];
    for (domains, cidrs, any, want) in cases {
        let mut r = rule("h", 1, RuleAction::Direct);
        r.domains = domains;
        r.cidrs = cidrs;
        r.match_any_host = any;
        let rows = build_rows(&[r], &[0], &[], &HashMap::new(), &HashMap::new());
        assert_eq!(rows[0].host_logic, want);
    }
}

#[test]
fn host_items_keep_every_entry_with_classified_kinds() {
    let mut r = rule("h", 1, RuleAction::Direct);
    r.domains = (0..6).map(|i| format!("d{i}.com")).collect();
    r.cidrs = vec!["10.0.0.0/8".into(), "192.168.*.*".into()];
    let rows = build_rows(&[r], &[0], &[], &HashMap::new(), &HashMap::new());
    assert_eq!(rows[0].hosts.len(), 8);
    assert!(rows[0].hosts.iter().take(6).all(|h| h.is_domain));
    assert_eq!(rows[0].hosts[6].kind, HostKind::Cidr);
    assert_eq!(rows[0].hosts[7].kind, HostKind::Wildcard);
    assert!(rows[0].apps.is_empty() && rows[0].ports.is_empty());
}

#[test]
fn classify_host_covers_every_display_branch() {
    let cases = [
        ("example.com", HostKind::Domain),
        (".example.com", HostKind::Suffix),
        ("*.example.com", HostKind::Suffix),
        ("*tracker*", HostKind::Keyword),
        ("accounts.google.com.*", HostKind::Domain),
        ("*.google.co.*", HostKind::Suffix),
        ("*ads.*", HostKind::Keyword),
        ("127.0.0.1", HostKind::Ip),
        ("::1", HostKind::Ip),
        ("192.0.2.0/24", HostKind::Cidr),
        ("2001:db8::/32", HostKind::Cidr),
        ("10.1.0.0-10.5.255.255", HostKind::Range),
        ("2001:db8::1-2001:db8::ff", HostKind::Range),
        ("192.168.1.*", HostKind::Wildcard),
        ("10.*.*.*", HostKind::Wildcard),
        // Not a range: the right side is not an IP.
        ("a-b.example.com", HostKind::Domain),
        // Four numeric segments without a wildcard stay a domain pattern.
        ("1.2.3.4.5", HostKind::Domain),
    ];
    for (text, want) in cases {
        assert_eq!(classify_host(text), want, "{text}");
    }
}

#[test]
fn nic_label_uses_friendly_names_and_never_ids() {
    let mut nics = HashMap::new();
    nics.insert("nic-1".to_owned(), "以太网".to_owned());
    // Known id resolves to the friendly name.
    let mut via = rule("v", 1, RuleAction::Proxy("node-a".into()));
    via.via_nic = Some("nic-1".into());
    let rows = build_rows(&[via], &[0], &nodes(), &HashMap::new(), &nics);
    assert_eq!(rows[0].action.nic_label.as_deref(), Some("以太网"));
    // Unknown, empty and overlong ids collapse to the masked label.
    for bad in ["missing".to_owned(), "".to_owned(), "x".repeat(4096)] {
        let mut r = rule("v", 1, RuleAction::DirectNic(bad.clone()));
        r.via_nic = Some(bad.clone());
        let rows = build_rows(&[r], &[0], &nodes(), &HashMap::new(), &nics);
        assert_eq!(
            rows[0].action.nic_label.as_deref(),
            Some("指定网卡"),
            "{bad:?}"
        );
        if !bad.is_empty() {
            assert!(!rows[0]
                .action
                .nic_label
                .as_deref()
                .unwrap()
                .contains(&bad[..bad.len().min(8)]));
        }
    }
    // Unread interface list still yields the masked label, never the id.
    let mut r = rule("v", 1, RuleAction::Proxy("node-a".into()));
    r.via_nic = Some("nic-1".into());
    let rows = build_rows(&[r], &[0], &nodes(), &HashMap::new(), &HashMap::new());
    assert_eq!(rows[0].action.nic_label.as_deref(), Some("指定网卡"));
    // No adapter involvement -> no label at all.
    let rows = build_rows(
        &[rule("p", 1, RuleAction::Proxy("node-a".into()))],
        &[0],
        &nodes(),
        &HashMap::new(),
        &nics,
    );
    assert_eq!(rows[0].action.nic_label, None);
}

#[test]
fn nic_names_keeps_only_up_interfaces_with_friendly_fallback() {
    use proxyfilter_core::NetworkInterfaceInfo;
    let info = |id: &str, friendly: &str, up: bool| NetworkInterfaceInfo {
        id: id.into(),
        luid: 0,
        if_index: 0,
        name: format!("if-{id}"),
        friendly_name: friendly.into(),
        ipv4: vec![],
        ipv6: vec![],
        gateway: None,
        mac: None,
        speed_mbps: 0,
        is_up: up,
        is_physical: true,
    };
    let list = vec![
        info("a", "以太网", true),
        info("b", "", true),
        info("c", "已断开", false),
    ];
    let names = nic_names(&list);
    assert_eq!(names.get("a").map(String::as_str), Some("以太网"));
    assert_eq!(names.get("b").map(String::as_str), Some("if-b"));
    assert!(!names.contains_key("c"));
}

#[test]
fn hit_ratio_is_safe_for_zero_single_and_overflow() {
    let rules = vec![
        rule("a", 2, RuleAction::Direct),
        rule("b", 1, RuleAction::Direct),
    ];
    // Empty ledger -> 0.
    let rows = build_rows(&rules, &[0, 1], &[], &HashMap::new(), &HashMap::new());
    assert_eq!(rows[0].hit_ratio, 0.0);
    // The busiest rule takes the whole bar; others scale against it.
    let mut hits = HashMap::new();
    hits.insert("a".to_owned(), 10);
    hits.insert("b".to_owned(), 30);
    let rows = build_rows(&rules, &[0, 1], &[], &hits, &HashMap::new());
    assert!((rows[0].hit_ratio - 1.0 / 3.0).abs() < f32::EPSILON);
    assert!((rows[1].hit_ratio - 1.0).abs() < f32::EPSILON);
    // Saturating arithmetic: huge counts cannot wrap into a negative ratio.
    let rows = build_rows(
        &rules,
        &[0, 1],
        &[],
        &HashMap::from([("a".into(), u64::MAX), ("b".into(), u64::MAX)]),
        &HashMap::new(),
    );
    assert!(rows.iter().all(|r| (0.0..=1.0).contains(&r.hit_ratio)));
    // Missing-node action and disabled rules still render.
    let mut disabled = rule("off", 0, RuleAction::Proxy("gone".into()));
    disabled.enabled = false;
    let rows = build_rows(&[disabled], &[0], &[], &HashMap::new(), &HashMap::new());
    assert!(!rows[0].enabled && rows[0].action.label.contains("目标缺失"));
}

#[test]
fn clone_spec_preserves_fields_with_fresh_identity() {
    let mut original = rule("orig", 7, RuleAction::Proxy("node-a".into()));
    original.name = "n".repeat(60);
    original.domains = vec!["example.com".into()];
    original.udp_action = Some(RuleAction::Block);
    original.via_nic = Some("nic".into());
    original.match_any_host = true;
    original.hit_count = 99;
    let clone = clone_spec(&original, "clone-1".into());
    assert_eq!(clone.id, "clone-1");
    assert_ne!(clone.id, original.id);
    assert!(clone.name.starts_with("副本 · "));
    assert!(clone.name.chars().count() <= 48);
    assert_eq!(clone.domains, original.domains);
    assert_eq!(clone.udp_action, original.udp_action);
    assert_eq!(clone.via_nic, original.via_nic);
    assert!(clone.match_any_host);
    assert_eq!(clone.hit_count, 0);
    assert_eq!(clone.priority, original.priority);
}

#[test]
fn clone_insert_and_reorder_keep_evaluation_order_and_validate() {
    use proxyfilter_core::rules::validate_rules;
    use proxyfilter_core::{evaluation_order, insert_rule_with_default, move_entry, Move, Place};
    let mut rules = vec![
        rule("a", 30, RuleAction::Direct),
        rule("b", 20, RuleAction::Block),
        rule("c", 10, RuleAction::DirectNic("nic".into())),
    ];
    let mut default_prio = None;
    // Clone lands immediately after its source in evaluation order.
    let clone = clone_spec(&rules[1], "clone-b".into());
    insert_rule_with_default(&mut rules, &mut default_prio, clone, Place::After("b")).unwrap();
    let ids: Vec<String> = evaluation_order(&rules)
        .iter()
        .map(|&i| rules[i].id.clone())
        .collect();
    assert_eq!(ids, ["a", "b", "clone-b", "c"]);
    // Reorder through the same API the toolbar uses, then re-validate.
    assert!(move_entry(&mut rules, &mut default_prio, "c", Move::Top).unwrap());
    let ids: Vec<String> = evaluation_order(&rules)
        .iter()
        .map(|&i| rules[i].id.clone())
        .collect();
    assert_eq!(ids, ["c", "a", "b", "clone-b"]);
    validate_rules(&rules, &[], &RuleAction::Direct).unwrap();
    // Boundary moves report no-change instead of erroring.
    assert!(!move_entry(&mut rules, &mut default_prio, "c", Move::Top).unwrap());
    assert!(move_entry(&mut rules, &mut default_prio, "missing", Move::Up).is_err());
}
