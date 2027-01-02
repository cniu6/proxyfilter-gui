use super::{
    default_udp_kind, draft_nic, draft_udp_nic, resolve_actions, udp_fit, udp_node_ok, ActionPick,
    ActionSpec, NicSel, UdpFit, UdpNic,
};
use crate::ui::rule_draft::validation::{blank, Slot};
use proxyfilter_core::{ProxyNode, ProxyProtocol, RoutingRule, RuleAction, UdpEgress};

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
fn a_following_udp_side_shares_the_rules_adapter() {
    let id = NicSel::Id("eth0".into());
    let direct = spec(ActionPick::Direct);
    let out = resolve_actions(&proxy_spec("tcp"), Some((&direct, &UdpNic::Follow)), &id).unwrap();
    assert_eq!(out.action, RuleAction::Proxy("tcp".into()));
    assert_eq!(out.udp_action, Some(RuleAction::DirectNic("eth0".into())));
    assert_eq!(out.via_nic.as_deref(), Some("eth0"));
    assert_eq!(out.udp_egress, None);
    // Errors keep their own slot.
    let missing = spec(ActionPick::Proxy);
    let err =
        resolve_actions(&proxy_spec("tcp"), Some((&missing, &UdpNic::Follow)), &id).unwrap_err();
    assert_eq!(err.slot, Slot::UdpAction);
    let unpicked = UdpNic::Adapter(None);
    let err = resolve_actions(&proxy_spec("tcp"), Some((&direct, &unpicked)), &id).unwrap_err();
    assert_eq!(err.slot, Slot::Nic);
}

#[test]
fn udp_can_leave_by_another_adapter_than_tcp() {
    let tcp_nic = NicSel::Id("eth0".into());
    let own = UdpNic::Adapter(Some("wlan0".into()));
    let direct = spec(ActionPick::Direct);
    let node = proxy_spec("udp");
    let tcp = proxy_spec("tcp");

    let out = resolve_actions(&tcp, Some((&direct, &own)), &tcp_nic).unwrap();
    assert_eq!(out.udp_action, Some(RuleAction::DirectNic("wlan0".into())));
    assert_eq!(
        (out.via_nic.as_deref(), out.udp_egress),
        (Some("eth0"), None)
    );

    let out = resolve_actions(&tcp, Some((&direct, &UdpNic::System)), &tcp_nic).unwrap();
    assert_eq!(out.udp_action, Some(RuleAction::Direct));
    assert_eq!(
        (out.via_nic.as_deref(), out.udp_egress),
        (Some("eth0"), None)
    );

    let out = resolve_actions(&tcp, Some((&node, &own)), &NicSel::Any).unwrap();
    assert_eq!(out.via_nic, None);
    assert_eq!(out.udp_egress, Some(UdpEgress::Nic("wlan0".into())));

    let out = resolve_actions(&tcp, Some((&node, &UdpNic::System)), &tcp_nic).unwrap();
    assert_eq!(out.via_nic.as_deref(), Some("eth0"));
    assert_eq!(out.udp_egress, Some(UdpEgress::System));

    // A blocked UDP side ignores whatever adapter was chosen for it.
    let block = spec(ActionPick::Block);
    let out = resolve_actions(&tcp, Some((&block, &UdpNic::Adapter(None))), &tcp_nic).unwrap();
    assert_eq!(out.udp_action, Some(RuleAction::Block));
    assert_eq!(out.udp_egress, None);
}

#[test]
fn every_saved_adapter_layout_loads_into_the_controls() {
    let proxy = |id: &str| RuleAction::Proxy(id.into());
    let nic = |id: &str| RuleAction::DirectNic(id.into());
    let shared = |id: &str| NicSel::Id(id.into());
    let own = |id: &str| UdpNic::Adapter(Some(id.into()));
    for (action, via, udp, tcp_nic, udp_nic) in [
        (
            proxy("n"),
            Some("a"),
            Some(nic("a")),
            shared("a"),
            UdpNic::Follow,
        ),
        (
            proxy("n"),
            Some("a"),
            Some(proxy("u")),
            shared("a"),
            UdpNic::Follow,
        ),
        (proxy("n"), Some("a"), Some(nic("b")), shared("a"), own("b")),
        (
            proxy("n"),
            Some("a"),
            Some(RuleAction::Direct),
            shared("a"),
            UdpNic::System,
        ),
        (
            RuleAction::Direct,
            None,
            Some(nic("b")),
            NicSel::Any,
            own("b"),
        ),
        (
            RuleAction::Direct,
            Some("b"),
            Some(proxy("u")),
            NicSel::Any,
            own("b"),
        ),
        (nic("a"), Some("b"), Some(proxy("u")), shared("a"), own("b")),
        (
            RuleAction::Block,
            Some("a"),
            Some(proxy("u")),
            shared("a"),
            UdpNic::Follow,
        ),
        (nic("a"), None, None, shared("a"), UdpNic::Follow),
    ] {
        let saved = rule(action, via, udp);
        assert_eq!(draft_nic(&saved), tcp_nic, "{saved:?}");
        assert_eq!(draft_udp_nic(&saved), udp_nic, "{saved:?}");
    }
    let mut saved = rule(proxy("n"), Some("a"), Some(proxy("u")));
    saved.udp_egress = Some(UdpEgress::System);
    assert_eq!(draft_udp_nic(&saved), UdpNic::System);
    saved.udp_egress = Some(UdpEgress::Nic("b".into()));
    assert_eq!(draft_udp_nic(&saved), own("b"));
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
        ipsec_psk: None,
        id: "n".into(),
        name: "n".into(),
        protocol,
        host: "h".into(),
        port: 1,
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        tls_fragment: false,
        supports_udp: udp,
        bind_nic_id: None,
        dns: Vec::new(),
        tags: vec![],
        latency_ms: None,
        healthy: false,
    };
    assert!(udp_node_ok(&node(ProxyProtocol::Socks5, true)));
    assert!(!udp_node_ok(&node(ProxyProtocol::Socks5, false)));
    assert!(!udp_node_ok(&node(ProxyProtocol::Shadowsocks, true)));
    assert!(!udp_node_ok(&node(ProxyProtocol::Http, true)));
    let fit = |protocol, udp| udp_fit(&node(protocol, udp));
    assert_eq!(fit(ProxyProtocol::Socks5, false), UdpFit::Disabled);
    assert_eq!(fit(ProxyProtocol::Http, false), UdpFit::Protocol);
    assert_eq!(fit(ProxyProtocol::Shadowsocks, true), UdpFit::Credentials);
}

#[test]
fn default_udp_kind_never_starts_on_a_proxied_kind() {
    assert_eq!(default_udp_kind(ActionPick::Direct), ActionPick::Direct);
    assert_eq!(default_udp_kind(ActionPick::Block), ActionPick::Block);
    assert_eq!(default_udp_kind(ActionPick::Proxy), ActionPick::Block);
    assert_eq!(default_udp_kind(ActionPick::Adaptive), ActionPick::Block);
}

#[test]
fn saving_turns_udp_on_only_for_picked_nodes_the_rule_uses() {
    use crate::ui::rule_draft::build::enable_picked_udp;
    let node = |id: &str| ProxyNode {
        ipsec_psk: None,
        id: id.into(),
        name: id.into(),
        protocol: ProxyProtocol::Socks5,
        host: "h".into(),
        port: 1,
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
    };
    let enabled = |saved: &RoutingRule| {
        let mut cfg = proxyfilter_core::AppConfig {
            proxies: vec![node("tcp"), node("udp"), node("other")],
            ..Default::default()
        };
        let picked = ["udp".to_owned(), "tcp".to_owned()].into();
        enable_picked_udp(&mut cfg, saved, &picked);
        cfg.proxies
            .iter()
            .filter(|n| n.supports_udp)
            .map(|n| n.id.clone())
            .collect::<Vec<_>>()
    };
    let proxy = |id: &str| RuleAction::Proxy(id.into());
    let mut saved = rule(proxy("tcp"), None, Some(proxy("udp")));
    assert_eq!(enabled(&saved), ["udp"]);
    saved.udp_action = None;
    assert!(enabled(&saved).is_empty());
    saved.protocol = proxyfilter_core::TransportProtocol::Udp;
    assert_eq!(enabled(&saved), ["tcp"]);
}
