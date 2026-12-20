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
