use super::{
    action_nic_need, default_udp_kind, draft_nic, nic_conflict, resolve_actions, udp_node_ok,
    ActionPick, ActionSpec, NicNeed, NicSel,
};
use crate::ui::rule_draft::validation::{blank, Slot};
use proxyfilter_core::{ProxyNode, ProxyProtocol, RoutingRule, RuleAction};

fn spec(pick: ActionPick) -> ActionSpec {
    ActionSpec {
        pick,
        node: None,
        candidates: Vec::new(),
        max_latency: String::new(),
        fallback: false,
        direct_nic: None,
    }
}

fn proxy_spec(id: &str) -> ActionSpec {
    ActionSpec {
        node: Some(id.to_owned()),
        ..spec(ActionPick::Proxy)
    }
}

fn adaptive_spec() -> ActionSpec {
    ActionSpec {
        pick: ActionPick::Adaptive,
        candidates: vec!["node-a".into(), "node-b".into()],
        max_latency: "250".into(),
        fallback: true,
        ..spec(ActionPick::Adaptive)
    }
}

fn rule(action: RuleAction, via_nic: Option<&str>, udp: Option<RuleAction>) -> RoutingRule {
    let mut rule = blank("r".into());
    rule.action = action;
    rule.via_nic = via_nic.map(str::to_owned);
    rule.udp_action = udp;
    rule.protocol = proxyfilter_core::TransportProtocol::Any;
    rule
}

#[test]
fn spec_round_trips_every_action_branch() {
    for (action, pick) in [
        (RuleAction::Direct, ActionPick::Direct),
        (RuleAction::Block, ActionPick::Block),
        (RuleAction::Proxy("n1".into()), ActionPick::Proxy),
        (
            RuleAction::AdaptiveGroup {
                candidates: vec!["a".into(), "b".into()],
                fallback_direct: true,
                max_latency_ms: 250,
            },
            ActionPick::Adaptive,
        ),
    ] {
        let spec = ActionSpec::from_action(&action);
        assert_eq!(spec.pick, pick);
        let back = spec.to_action(&NicSel::Any, Slot::Action).unwrap();
        assert_eq!(back, action);
    }
    // DirectNic collapses to Direct; the nic id round-trips via NicSel.
    let spec = ActionSpec::from_action(&RuleAction::DirectNic("eth0".into()));
    assert_eq!(spec.pick, ActionPick::Direct);
    assert_eq!(
        spec.to_action(&NicSel::Id("eth0".into()), Slot::Action)
            .unwrap(),
        RuleAction::DirectNic("eth0".into())
    );
}

#[test]
fn adaptive_latency_and_candidates_are_validated_without_echo() {
    let mut bad = adaptive_spec();
    bad.candidates.clear();
    let issue = bad.to_action(&NicSel::Any, Slot::Action).unwrap_err();
    assert_eq!(issue.slot, Slot::Action);
    assert!(!issue.text().contains("node-a"));
    for raw in ["", "0", "-5", "1.5", "abc"] {
        let mut bad = adaptive_spec();
        bad.max_latency = raw.to_owned();
        assert!(bad.to_action(&NicSel::Any, Slot::Action).is_err(), "{raw}");
    }
    let mut missing = spec(ActionPick::Proxy);
    assert!(missing.to_action(&NicSel::Any, Slot::Action).is_err());
    missing.node = Some("n".into());
    assert!(missing.to_action(&NicSel::Any, Slot::UdpAction).is_ok());
}

#[test]
fn nic_mapping_covers_the_four_cases() {
    let id = NicSel::Id("eth0".into());
    assert_eq!(
        spec(ActionPick::Direct)
            .to_action(&id, Slot::Action)
            .unwrap(),
        RuleAction::DirectNic("eth0".into())
    );
    assert_eq!(
        proxy_spec("n")
            .to_action(&NicSel::Any, Slot::Action)
            .unwrap(),
        RuleAction::Proxy("n".into())
    );
    assert_eq!(
        spec(ActionPick::Block)
            .to_action(&id, Slot::Action)
            .unwrap(),
        RuleAction::Block
    );
    // via_nic only comes from proxied kinds under an explicit nic.
    assert_eq!(spec(ActionPick::Direct).via_nic(&id), None);
    assert_eq!(spec(ActionPick::Block).via_nic(&id), None);
    assert_eq!(proxy_spec("n").via_nic(&id).as_deref(), Some("eth0"));
    assert_eq!(proxy_spec("n").via_nic(&NicSel::Any), None);
    assert_eq!(adaptive_spec().via_nic(&id).as_deref(), Some("eth0"));
}

#[test]
fn resolve_actions_shares_one_via_nic() {
    let id = NicSel::Id("eth0".into());
    let (action, udp, via) =
        resolve_actions(&proxy_spec("tcp"), Some(&spec(ActionPick::Direct)), &id).unwrap();
    assert_eq!(action, RuleAction::Proxy("tcp".into()));
    assert_eq!(udp, Some(RuleAction::DirectNic("eth0".into())));
    assert_eq!(via.as_deref(), Some("eth0"));
    // Errors keep their own slot.
    let err = resolve_actions(&proxy_spec("tcp"), Some(&spec(ActionPick::Proxy)), &id).unwrap_err();
    assert_eq!(err.slot, Slot::UdpAction);
}

#[test]
fn nic_conflict_only_when_egresses_differ() {
    let proxied =
        |via: Option<&str>, udp: Option<RuleAction>| rule(RuleAction::Proxy("n".into()), via, udp);
    // Same adapter on both sides: representable.
    assert!(!nic_conflict(&proxied(
        Some("a"),
        Some(RuleAction::DirectNic("a".into())),
    )));
    assert!(!nic_conflict(&proxied(
        Some("a"),
        Some(RuleAction::Proxy("u".into()))
    )));
    // Different adapters, or default-vs-adapter: not representable.
    assert!(nic_conflict(&proxied(
        Some("a"),
        Some(RuleAction::DirectNic("b".into())),
    )));
    assert!(nic_conflict(&proxied(Some("a"), Some(RuleAction::Direct))));
    assert!(nic_conflict(&rule(
        RuleAction::Direct,
        None,
        Some(RuleAction::DirectNic("b".into())),
    )));
    // Block ignores the nic and never conflicts.
    assert!(!nic_conflict(&rule(
        RuleAction::Block,
        None,
        Some(RuleAction::Proxy("u".into())),
    )));
    // via_nic applies to whichever side is proxied.
    let mixed = rule(
        RuleAction::DirectNic("a".into()),
        Some("b"),
        Some(RuleAction::Proxy("u".into())),
    );
    assert!(nic_conflict(&mixed));
    assert_eq!(
        action_nic_need(&mixed.action, mixed.via_nic.as_deref()),
        NicNeed::Specific("a".into())
    );
    // No udp_action can never conflict.
    assert!(!nic_conflict(&proxied(Some("a"), None)));
}

#[test]
fn draft_nic_prefers_the_first_explicit_adapter() {
    assert_eq!(
        draft_nic(&rule(RuleAction::Proxy("n".into()), Some("eth0"), None)),
        NicSel::Id("eth0".into())
    );
    assert_eq!(
        draft_nic(&rule(RuleAction::DirectNic("lan".into()), None, None)),
        NicSel::Id("lan".into())
    );
    assert_eq!(
        draft_nic(&rule(RuleAction::Proxy("n".into()), None, None)),
        NicSel::Any
    );
}

#[test]
fn udp_candidates_require_socks5_with_udp() {
    let node = |protocol, udp| ProxyNode {
        id: "n".into(),
        name: "n".into(),
        protocol,
        host: "h".into(),
        port: 1,
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        supports_udp: udp,
        bind_nic_id: None,
        tags: vec![],
        latency_ms: None,
        healthy: false,
    };
    assert!(udp_node_ok(&node(ProxyProtocol::Socks5, true)));
    assert!(!udp_node_ok(&node(ProxyProtocol::Socks5, false)));
    assert!(!udp_node_ok(&node(ProxyProtocol::Shadowsocks, true)));
    assert!(!udp_node_ok(&node(ProxyProtocol::Http, true)));
}

#[test]
fn default_udp_kind_never_starts_on_a_proxied_kind() {
    assert_eq!(default_udp_kind(ActionPick::Direct), ActionPick::Direct);
    assert_eq!(default_udp_kind(ActionPick::Block), ActionPick::Block);
    assert_eq!(default_udp_kind(ActionPick::Proxy), ActionPick::Block);
    assert_eq!(default_udp_kind(ActionPick::Adaptive), ActionPick::Block);
}
