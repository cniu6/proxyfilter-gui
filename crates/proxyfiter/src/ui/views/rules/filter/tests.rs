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
        preferred_engine: None,
        anti_cheat_safe: false,
        via_nic: None,
        udp_action: None,
        match_any_host: false,
        notes: String::new(),
        tags: Vec::new(),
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
        TransportProtocol::Any,
        ""
    ));
}

#[test]
fn reorder_is_disabled_by_any_narrowing() {
    assert!(reorder_enabled(RuleFilter::All, TransportProtocol::Any, ""));
    assert!(!reorder_enabled(
        RuleFilter::Proxy,
        TransportProtocol::Any,
        ""
    ));
    assert!(!reorder_enabled(
        RuleFilter::All,
        TransportProtocol::Tcp,
        ""
    ));
    assert!(!reorder_enabled(
        RuleFilter::All,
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
fn page_for_position_maps_evaluation_index_to_page() {
    assert_eq!(page_for_position(0, 12), 0);
    assert_eq!(page_for_position(11, 12), 0);
    assert_eq!(page_for_position(12, 12), 1);
    assert_eq!(page_for_position(25, 12), 2);
    assert_eq!(page_for_position(usize::MAX, 0), usize::MAX);
}

#[test]
fn page_size_follows_the_list_style() {
    use crate::ui::views::rules::RuleStyle;
    assert_eq!(
        page_size(RuleStyle::Classic),
        crate::ui::controls::PAGE_SIZE
    );
    assert_eq!(page_size(RuleStyle::Cards), crate::ui::controls::PAGE_SIZE);
    assert_eq!(page_size(RuleStyle::Compact), 24);
    assert_eq!(page_size(RuleStyle::Flow), 10);
}
