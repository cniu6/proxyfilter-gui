use super::*;

fn rule(id: &str, action: RuleAction) -> RoutingRule {
    RoutingRule {
        id: id.into(),
        name: id.into(),
        priority: 0,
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

fn fixture() -> Vec<RoutingRule> {
    vec![
        rule("proxy", RuleAction::Proxy("n1".into())),
        rule("direct", RuleAction::Direct),
        rule("nic", RuleAction::DirectNic("nic1".into())),
        rule("block", RuleAction::Block),
    ]
}

fn ids(rules: &[RoutingRule], f: RuleFilter, p: TransportProtocol, s: &str) -> Vec<String> {
    visible_rows(rules, &[], f, p, s, &HashMap::new(), &HashMap::new())
        .into_iter()
        .map(|r| r.id)
        .collect()
}

#[test]
fn status_and_proto_combinations() {
    let rules = fixture();
    assert_eq!(
        ids(&rules, RuleFilter::All, TransportProtocol::Any, ""),
        ["proxy", "direct", "nic", "block"]
    );
    assert_eq!(
        ids(&rules, RuleFilter::Proxy, TransportProtocol::Any, ""),
        ["proxy"]
    );
    assert_eq!(
        ids(&rules, RuleFilter::Direct, TransportProtocol::Any, ""),
        ["direct", "nic"]
    );
    assert_eq!(
        ids(&rules, RuleFilter::DirectNic, TransportProtocol::Any, ""),
        ["nic"]
    );
    assert_eq!(
        ids(&rules, RuleFilter::Block, TransportProtocol::Any, ""),
        ["block"]
    );
    let mut rules = fixture();
    rules[0].protocol = TransportProtocol::Tcp;
    rules[1].protocol = TransportProtocol::Udp;
    assert_eq!(
        ids(&rules, RuleFilter::All, TransportProtocol::Tcp, ""),
        ["proxy", "nic", "block"]
    );
    assert_eq!(
        ids(&rules, RuleFilter::All, TransportProtocol::Udp, ""),
        ["direct", "nic", "block"]
    );
}

#[test]
fn search_is_case_insensitive_and_cross_field() {
    let mut rules = fixture();
    rules[0].domains = vec!["Example.COM".into()];
    rules[0].ports = vec!["443".into()];
    rules[0].processes = vec!["Game.exe".into()];
    assert_eq!(
        ids(
            &rules,
            RuleFilter::All,
            TransportProtocol::Any,
            "example.com"
        ),
        ["proxy"]
    );
    assert_eq!(
        ids(&rules, RuleFilter::All, TransportProtocol::Any, "GAME.EXE"),
        ["proxy"]
    );
    assert_eq!(
        ids(&rules, RuleFilter::All, TransportProtocol::Any, "  ").len(),
        4
    );
    assert!(ids(
        &rules,
        RuleFilter::All,
        TransportProtocol::Any,
        "no-such-thing"
    )
    .is_empty());
}

#[test]
fn disabled_filter_keeps_only_switched_off_rules() {
    let mut rules = fixture();
    rules[1].enabled = false;
    rules[3].enabled = false;
    assert_eq!(
        ids(&rules, RuleFilter::Disabled, TransportProtocol::Any, ""),
        ["direct", "block"]
    );
    // The disabled chip narrows the list, so reorder stays locked.
    assert!(!reorder_enabled(
        RuleFilter::Disabled,
        None,
        TransportProtocol::Any,
        ""
    ));
}

#[test]
fn reorder_is_disabled_by_any_narrowing() {
    assert!(reorder_enabled(
        RuleFilter::All,
        None,
        TransportProtocol::Any,
        ""
    ));
    assert!(!reorder_enabled(
        RuleFilter::Proxy,
        None,
        TransportProtocol::Any,
        ""
    ));
    assert!(!reorder_enabled(
        RuleFilter::All,
        Some("AI"),
        TransportProtocol::Any,
        ""
    ));
    assert!(!reorder_enabled(
        RuleFilter::All,
        None,
        TransportProtocol::Tcp,
        ""
    ));
    assert!(!reorder_enabled(
        RuleFilter::All,
        None,
        TransportProtocol::Any,
        " x "
    ));
}

#[test]
fn page_out_of_bounds_falls_back_in_model() {
    // Covered by model::Page tests; here ensure empty input yields no rows.
    assert!(visible_rows(
        &[],
        &[],
        RuleFilter::All,
        TransportProtocol::Any,
        "",
        &HashMap::new(),
        &HashMap::new()
    )
    .is_empty());
}

#[test]
fn group_filter_and_search_match_groups_and_tags() {
    let mut cfg = AppConfig::default();
    let mut r1 = rule("r1", RuleAction::Direct);
    r1.group = Some("AI".into());
    r1.tags = vec!["llm".into()];
    let mut r2 = rule("r2", RuleAction::Direct);
    r2.group = None;
    r2.tags = vec!["lan".into()];
    cfg.rules = vec![r1, r2];
    assert_eq!(existing_groups(&cfg.rules), vec!["AI"]);

    let rows_ai = visible_rows_with_default(
        &cfg,
        RuleFilter::All,
        Some("AI"),
        TransportProtocol::Any,
        "",
        &HashMap::new(),
        0,
        &HashMap::new(),
    );
    assert_eq!(
        rows_ai.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        ["r1"]
    );

    let rows_ungrouped = visible_rows_with_default(
        &cfg,
        RuleFilter::All,
        Some(""),
        TransportProtocol::Any,
        "",
        &HashMap::new(),
        0,
        &HashMap::new(),
    );
    assert_eq!(
        rows_ungrouped
            .iter()
            .map(|r| r.id.as_str())
            .collect::<Vec<_>>(),
        ["r2", proxyfilter_core::DEFAULT_RULE_ID]
    );

    let rows_tag = visible_rows_with_default(
        &cfg,
        RuleFilter::All,
        None,
        TransportProtocol::Any,
        "LLM",
        &HashMap::new(),
        0,
        &HashMap::new(),
    );
    assert_eq!(
        rows_tag.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        ["r1"]
    );
}

#[test]
fn target_tag_enabled_filters_and_resolved_search_work_together() {
    use proxyfilter_core::{ProxyGroup, ProxyGroupStrategy, ProxyNode, ProxyProtocol};

    let mut cfg = AppConfig {
        proxies: vec![ProxyNode {
            ipsec_psk: None,
            id: "n-hk".into(),
            name: "香港专线".into(),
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
        }],
        proxy_groups: vec![ProxyGroup {
            id: "g-ai".into(),
            name: "AI 自动组".into(),
            strategy: ProxyGroupStrategy::Manual,
            members: vec!["n-hk".into()],
            selected_member: Some("n-hk".into()),
            max_latency_ms: 2000,
            tolerance_ms: 0,
            fallback_direct: false,
            bind_nic_id: None,
            notes: String::new(),
        }],
        ..AppConfig::default()
    };
    let mut r_node = rule("r-node", RuleAction::Proxy("n-hk".into()));
    r_node.group = Some("Chat".into());
    r_node.tags = vec!["LLM".into(), "Fast".into()];
    let mut r_group = rule("r-group", RuleAction::Proxy("g-ai".into()));
    r_group.enabled = false;
    r_group.tags = vec!["llm".into()];
    let mut r_missing = rule("r-missing", RuleAction::Proxy("gone-id".into()));
    r_missing.udp_action = Some(RuleAction::Proxy("n-hk".into()));
    let mut r_adapt = rule(
        "r-adapt",
        RuleAction::AdaptiveGroup {
            candidates: vec!["n-hk".into()],
            max_latency_ms: 300,
            fallback_direct: false,
        },
    );
    r_adapt.tags = vec![];
    cfg.rules = vec![r_node, r_group, r_missing, r_adapt];

    let summary = target_summary(&cfg);
    assert_eq!(summary.missing, 1);
    assert_eq!(summary.adaptive, 1);
    assert_eq!(summary.targets.get("n-hk").copied(), Some(3));
    assert_eq!(summary.targets.get("g-ai").copied(), Some(1));

    let (untagged, tags) = tag_counts(&cfg.rules);
    assert_eq!(untagged, 2);
    assert_eq!(tags, vec![("Fast".into(), 1), ("LLM".into(), 2)]);

    let (ungrouped, groups) = group_counts(&cfg);
    assert_eq!(ungrouped, 4); // 3 ungrouped rules + built-in default
    assert_eq!(groups, vec![("Chat".into(), 1)]);

    let visible_ids = |f, g, extra, p, q| -> Vec<String> {
        visible_rows_with_extra(&cfg, f, g, extra, p, q, &HashMap::new(), 0, &HashMap::new())
            .into_iter()
            .map(|r| r.id)
            .collect()
    };

    assert_eq!(
        visible_ids(
            RuleFilter::All,
            None,
            ExtraFilters {
                target: Some(TARGET_FILTER_MISSING),
                tag: None
            },
            TransportProtocol::Any,
            ""
        ),
        ["r-missing"]
    );
    assert_eq!(
        visible_ids(
            RuleFilter::All,
            None,
            ExtraFilters {
                target: Some(TARGET_FILTER_ADAPTIVE),
                tag: None
            },
            TransportProtocol::Any,
            ""
        ),
        ["r-adapt"]
    );
    assert_eq!(
        visible_ids(
            RuleFilter::Enabled,
            None,
            ExtraFilters {
                target: Some("n-hk"),
                tag: Some("llm")
            },
            TransportProtocol::Any,
            ""
        ),
        ["r-node"]
    );
    // Multi-term search resolves proxy node name and group name cleanly.
    assert_eq!(
        visible_ids(
            RuleFilter::All,
            None,
            ExtraFilters::default(),
            TransportProtocol::Any,
            "chat 香港专线"
        ),
        ["r-node"]
    );
    assert_eq!(
        visible_ids(
            RuleFilter::All,
            None,
            ExtraFilters::default(),
            TransportProtocol::Any,
            "ai 自动组"
        ),
        ["r-group"]
    );
    assert!(has_active_filter(
        RuleFilter::All,
        None,
        ExtraFilters {
            target: Some("n-hk"),
            tag: None
        },
        TransportProtocol::Any,
        ""
    ));
    assert!(!reorder_enabled_with(
        RuleFilter::All,
        None,
        ExtraFilters {
            target: None,
            tag: Some("llm")
        },
        TransportProtocol::Any,
        ""
    ));
    // Built-in default rule is excluded from `Untagged` filter to match `tag_counts`.
    let untagged_ids = visible_ids(
        RuleFilter::All,
        None,
        ExtraFilters {
            target: None,
            tag: Some(""),
        },
        TransportProtocol::Any,
        "",
    );
    assert_eq!(untagged_ids.len(), untagged);
    assert!(!untagged_ids
        .iter()
        .any(|id| id == proxyfilter_core::DEFAULT_RULE_ID));
}
