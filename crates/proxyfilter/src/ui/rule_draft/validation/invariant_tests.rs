use super::{blank, values_from_rule};
use crate::ui::rule_draft::action::nic_conflict;
use proxyfilter_core::{EngineMode, RuleAction, TransportProtocol};

pub(super) fn assert_same_rule(
    saved: &proxyfilter_core::RoutingRule,
    original: &proxyfilter_core::RoutingRule,
) {
    assert_eq!(saved.id, original.id);
    assert_eq!(saved.name, original.name);
    assert_eq!(saved.enabled, original.enabled);
    assert_eq!(saved.priority, original.priority);
    assert_eq!(saved.processes, original.processes);
    assert_eq!(saved.domains, original.domains);
    assert_eq!(saved.cidrs, original.cidrs);
    assert_eq!(saved.ports, original.ports);
    assert_eq!(saved.protocol, original.protocol);
    assert_eq!(saved.preferred_engine, original.preferred_engine);
    assert_eq!(saved.action, original.action);
    assert_eq!(saved.anti_cheat_safe, original.anti_cheat_safe);
    assert_eq!(saved.via_nic, original.via_nic);
    assert_eq!(saved.udp_action, original.udp_action);
    assert_eq!(saved.match_any_host, original.match_any_host);
    assert_eq!(saved.hit_count, original.hit_count);
}

/// The headline invariant: opening any rule form and saving without touching
/// a control reproduces the stored `RoutingRule` field for field.
#[test]
fn open_and_save_unchanged_reproduces_every_rule_shape() {
    let mut corpus: Vec<proxyfilter_core::RoutingRule> = Vec::new();
    let mut push = |rule: proxyfilter_core::RoutingRule| corpus.push(rule);

    let mut basic = blank("basic".into());
    basic.name = "基础直连".into();
    basic.domains = vec!["example.com".into(), "*.cdn.org".into()];
    basic.action = RuleAction::Direct;
    push(basic);

    let mut legacy_and = blank("and".into());
    legacy_and.domains = vec!["a.com".into()];
    legacy_and.cidrs = vec!["10.0.0.0/8".into()];
    legacy_and.match_any_host = false;
    legacy_and.action = RuleAction::Block;
    push(legacy_and);

    let mut or = blank("or".into());
    or.domains = vec!["a.com".into()];
    or.cidrs = vec!["10.0.0.0/8".into()];
    or.match_any_host = true;
    or.action = RuleAction::Direct;
    push(or);

    let mut direct_nic = blank("nic".into());
    direct_nic.action = RuleAction::DirectNic("eth0".into());
    direct_nic.ports = vec!["443".into(), "8000-9000".into()];
    direct_nic.protocol = TransportProtocol::Tcp;
    push(direct_nic);

    let mut via = blank("via".into());
    via.action = RuleAction::Proxy("node-1".into());
    via.via_nic = Some("eth0".into());
    via.processes = vec!["chrome.exe".into()];
    push(via);

    let mut adaptive = blank("adaptive".into());
    adaptive.action = RuleAction::AdaptiveGroup {
        candidates: vec!["n1".into(), "n2".into()],
        fallback_direct: true,
        max_latency_ms: 250,
    };
    adaptive.via_nic = Some("eth0".into());
    adaptive.ports = vec!["443".into()];
    push(adaptive);

    let mut udp_split = blank("udp".into());
    udp_split.protocol = TransportProtocol::Any;
    udp_split.action = RuleAction::Proxy("tcp-node".into());
    udp_split.via_nic = Some("eth0".into());
    udp_split.udp_action = Some(RuleAction::DirectNic("eth0".into()));
    udp_split.domains = vec!["a.com".into()];
    push(udp_split);

    let mut udp_block = blank("udp-block".into());
    udp_block.action = RuleAction::Direct;
    udp_block.udp_action = Some(RuleAction::Block);
    udp_block.cidrs = vec!["10.0.0.0/8".into()];
    push(udp_block);

    let mut udp_adaptive = blank("udp-adaptive".into());
    udp_adaptive.action = RuleAction::Block;
    udp_adaptive.via_nic = Some("eth0".into());
    udp_adaptive.udp_action = Some(RuleAction::AdaptiveGroup {
        candidates: vec!["u1".into()],
        fallback_direct: false,
        max_latency_ms: 100,
    });
    udp_adaptive.protocol = TransportProtocol::Any;
    udp_adaptive.domains = vec!["a.com".into()];
    push(udp_adaptive);

    // Hand-edited conflict: TCP via eth-a, UDP direct via eth-b.
    let mut conflict = blank("conflict".into());
    conflict.action = RuleAction::Proxy("tcp-node".into());
    conflict.via_nic = Some("eth-a".into());
    conflict.udp_action = Some(RuleAction::DirectNic("eth-b".into()));
    conflict.domains = vec!["a.com".into()];
    push(conflict);

    for protocol in [TransportProtocol::Quic, TransportProtocol::Icmp] {
        let mut legacy_proto = blank(format!("proto-{protocol:?}"));
        legacy_proto.protocol = protocol;
        legacy_proto.action = RuleAction::Block;
        push(legacy_proto);
    }

    let mut messy = blank("messy".into());
    messy.name = " 边缘 名 ".into();
    messy.enabled = false;
    messy.processes = vec![
        r" D:\private;a\b.exe".into(),
        "\"C:\\Program Files\\a b\\c.exe\"".into(),
        "fire*.exe".into(),
    ];
    messy.domains = vec!["*.example.com".into()];
    messy.cidrs = vec!["192.168.*.*".into(), "::1".into()];
    messy.match_any_host = true;
    messy.ports = vec!["53".into(), "8000-9000".into()];
    messy.protocol = TransportProtocol::Any;
    messy.preferred_engine = Some(EngineMode::Tun);
    messy.anti_cheat_safe = true;
    messy.hit_count = 42;
    messy.action = RuleAction::Direct;
    push(messy);

    let mut no_conditions = blank("proto-only".into());
    no_conditions.protocol = TransportProtocol::Udp;
    no_conditions.action = RuleAction::Block;
    push(no_conditions);

    for rule in &corpus {
        let values = values_from_rule(rule);
        let saved = values
            .apply(rule.clone(), nic_conflict(rule))
            .unwrap_or_else(|issue| panic!("{} rejected: {}", rule.id, issue.text()));
        assert_same_rule(&saved, rule);
    }
}
