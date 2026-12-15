use super::invariant_tests::assert_same_rule;
use super::{action_at, blank, term_issue, values_from_rule, Cause, Slot, TermKind};
use crate::i18n::{problem, rule_editor as tr, with_locale, Locale};
use crate::ui::rule_draft::action::nic_conflict;
use proxyfilter_core::{EngineMode, RuleAction, TransportProtocol};

fn input() -> super::Values {
    let rule = blank("new".into());
    values_from_rule(&rule)
}

#[test]
fn untouched_fields_survive_exactly_including_legacy_paths() {
    let mut rule = blank("existing".into());
    rule.processes = vec![r" D:\private;a\b.exe".into(), "other.exe ".into()];
    rule.preferred_engine = Some(EngineMode::MixedInbound);
    rule.anti_cheat_safe = true;
    rule.enabled = false;
    rule.hit_count = 7;
    let saved = values_from_rule(&rule)
        .apply(rule.clone(), nic_conflict(&rule))
        .unwrap();
    assert_same_rule(&saved, &rule);
    // An actual edit recompiles only that field.
    let mut values = values_from_rule(&rule);
    values.apps = "a; b".into();
    let saved = values.apply(rule, false).unwrap();
    assert_eq!(saved.processes, ["a", "b"]);
}

#[test]
fn invalid_conditions_reuse_the_engine_parser_and_identify_the_field() {
    for spec in ["0", "65536", "10-9", "a", "443;;53", "80;"] {
        let mut values = input();
        values.ports = spec.into();
        let error = values.apply(blank("new".into()), false).unwrap_err();
        assert_eq!(error.slot, Slot::Ports);
        assert!(!error.text().is_empty() && !error.text().contains("第 1 条"));
    }
    fn expect_issue(slot: Slot, set: impl FnOnce(&mut super::Values)) {
        let mut values = input();
        set(&mut values);
        let error = values.apply(blank("new".into()), false).unwrap_err();
        assert_eq!(error.slot, slot);
        assert!(!error.text().contains("private") && !error.text().contains("1.2.3"));
    }
    expect_issue(Slot::Name, |v| v.name = String::new());
    expect_issue(Slot::Priority, |v| v.priority = "abc".into());
    expect_issue(Slot::Apps, |v| v.apps = r"D:\private\".into());
    expect_issue(Slot::Hosts, |v| v.hosts = "*.private..test".into());
    expect_issue(Slot::Hosts, |v| v.hosts = "1.2.3".into());
    expect_issue(Slot::Hosts, |v| v.hosts = "10.0.0.1;;a.com".into());
}

#[test]
fn conditions_protocol_and_action_failures_stay_distinct() {
    assert_eq!(
        input().apply(blank("new".into()), false).unwrap_err().slot,
        Slot::Conditions
    );
    let mut rule = blank("new".into());
    rule.protocol = TransportProtocol::Udp;
    assert!(values_from_rule(&rule).apply(rule, false).is_ok());
    let issue =
        action_at(&RuleAction::Proxy("missing".into()), &[], &[], Slot::Action).unwrap_err();
    assert_eq!(issue.slot, Slot::Action);
    assert!(issue.text().contains("节点不存在"));
    assert!(action_at(&RuleAction::Block, &[], &[], Slot::UdpAction).is_ok());
}

#[test]
fn stored_errors_follow_a_live_language_switch() {
    let issue =
        action_at(&RuleAction::Proxy("missing".into()), &[], &[], Slot::Action).unwrap_err();
    let zh = with_locale(Locale::Zh, || issue.text());
    let en = with_locale(Locale::En, || issue.text());
    assert_eq!(zh, with_locale(Locale::Zh, problem::missing_proxy));
    assert_eq!(en, with_locale(Locale::En, problem::missing_proxy));
    assert_ne!(zh, en);
    assert!(!zh.contains("missing") && !en.contains("missing"));
}

#[test]
fn local_errors_follow_a_live_language_switch() {
    let issue = Slot::Action.typed(Cause::Local(tr::reason_missing_proxy));
    let zh = with_locale(Locale::Zh, || issue.text());
    let en = with_locale(Locale::En, || issue.text());
    assert_eq!(zh, with_locale(Locale::Zh, tr::reason_missing_proxy));
    assert_eq!(en, with_locale(Locale::En, tr::reason_missing_proxy));
    assert_ne!(zh, en);
}

#[test]
fn hosts_merge_split_and_derive_match_any() {
    // Both lists non-empty on a fresh draft derives OR semantics.
    let mut values = input();
    values.hosts = "a.com; 10.0.0.0/8".into();
    let saved = values.apply(blank("new".into()), false).unwrap();
    assert_eq!(saved.domains, ["a.com"]);
    assert_eq!(saved.cidrs, ["10.0.0.0/8"]);
    assert!(saved.match_any_host);
    // Single-list drafts never set the flag.
    let mut values = input();
    values.hosts = "a.com".into();
    assert!(
        !values
            .apply(blank("new".into()), false)
            .unwrap()
            .match_any_host
    );
    // Legacy AND keeps its semantics on edit, flips only on explicit accept.
    let mut legacy = blank("legacy".into());
    legacy.domains = vec!["a.com".into()];
    legacy.cidrs = vec!["10.0.0.0/8".into()];
    legacy.match_any_host = false;
    let values = values_from_rule(&legacy);
    let saved = values.apply(legacy.clone(), false).unwrap();
    assert!(!saved.match_any_host);
    let mut values = values_from_rule(&legacy);
    values.legacy_and_accepted = true;
    let saved = values.apply(legacy, false).unwrap();
    assert!(saved.match_any_host);
    // Editing the text of a legacy rule keeps AND until accepted.
    let mut legacy = blank("legacy".into());
    legacy.domains = vec!["a.com".into()];
    legacy.cidrs = vec!["10.0.0.0/8".into()];
    let mut values = values_from_rule(&legacy);
    values.hosts = "b.com; 192.168.0.0/16".into();
    let saved = values.apply(legacy, false).unwrap();
    assert_eq!(saved.domains, ["b.com"]);
    assert_eq!(saved.cidrs, ["192.168.0.0/16"]);
    assert!(!saved.match_any_host);
}

#[test]
fn nic_choice_requires_a_selection_and_conflicts_preserve_actions() {
    let mut values = input();
    values.nic_any = false;
    values.nic_id = None;
    values.apps = "a.exe".into();
    let error = values.apply(blank("new".into()), false).unwrap_err();
    assert_eq!(error.slot, Slot::Nic);
    // A conflicted saved rule keeps its action triple while untouched.
    let mut rule = blank("conflict".into());
    rule.action = RuleAction::Proxy("tcp-node".into());
    rule.via_nic = Some("eth-a".into());
    rule.udp_action = Some(RuleAction::DirectNic("eth-b".into()));
    rule.protocol = TransportProtocol::Any;
    rule.domains = vec!["a.com".into()];
    let values = values_from_rule(&rule);
    let saved = values.apply(rule.clone(), true).unwrap();
    assert_eq!(saved.action, rule.action);
    assert_eq!(saved.udp_action, rule.udp_action);
    assert_eq!(saved.via_nic, rule.via_nic);
}

#[test]
fn term_issue_flags_bad_tokens_for_the_chips_preview() {
    assert!(term_issue(TermKind::App, "chrome.exe").is_none());
    assert!(term_issue(TermKind::App, r"D:\bad\").is_some());
    assert!(term_issue(TermKind::Port, "443").is_none());
    assert!(term_issue(TermKind::Port, "0").is_some());
    assert!(term_issue(TermKind::HostDomain, "a.com").is_none());
    assert!(term_issue(TermKind::HostDomain, "*.bad..").is_some());
    assert!(term_issue(TermKind::HostAddress, "10.0.0.0/8").is_none());
    assert!(term_issue(TermKind::HostAddress, "bad/45").is_some());
}
