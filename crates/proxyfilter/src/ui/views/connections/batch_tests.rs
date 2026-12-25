//! Behaviour contracts for the connections-page batch selection and clipboard
//! summary. Summary tests assume `summary` reuses `super::display` helpers so
//! the action text is localized and adapter IDs never leak.

use super::{batch, display};
use proxyfilter_core::{
    ConnectionRecord, ConnectionState, EngineMode, RuleAction, TransportProtocol,
};
use std::collections::BTreeSet;

const ORDER: [u64; 6] = [900, 301, 402, 110, 777, 65535];

fn record(id: u64) -> ConnectionRecord {
    ConnectionRecord {
        id,
        timestamp_ms: 86_400_000 + 65_000,
        pid: 42,
        process_name: "fake-browser.exe".into(),
        process_path: "C:\\Users\\secret\\AppData\\fake-browser.exe".into(),
        protocol: TransportProtocol::Tcp,
        is_ipv6: false,
        src_addr: "198.51.100.9:51000".into(),
        dst_host: "example.org".into(),
        dst_ip: None,
        dst_port: 443,
        rule_name: "Allow".into(),
        rule_source: proxyfilter_core::RuleSource::User,
        action_label: RuleAction::Proxy("node-with-token".into()).summary(),
        engine_used: EngineMode::MixedInbound,
        nic_name: "nic-CONFIDENTIAL".into(),
        up_bytes: 128,
        down_bytes: 4096,
        rtt_ms: 7,
        lifetime_ms: 65_000,
        state: ConnectionState::Active,
        failure: None,
    }
}

fn state_with(ids: &[u64]) -> batch::BatchState {
    let mut state = batch::BatchState::default();
    for id in ids {
        state.toggle(*id, false, &ORDER);
    }
    state
}

fn assert_selection(state: &batch::BatchState, ids: &[u64]) {
    let mut sorted = ids.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let expected: BTreeSet<u64> = sorted.iter().copied().collect();
    assert_eq!(state.selected, expected);
    assert_eq!(state.selected_ids(), sorted);
    assert_eq!(state.len(), expected.len());
    assert_eq!(state.is_empty(), expected.is_empty());
}

#[test]
fn connection_shift_selects_ranges_in_both_directions_and_repeats() {
    let mut state = state_with(&[301]);
    assert_eq!(state.anchor(), Some(301));

    state.toggle(110, true, &ORDER);
    assert_selection(&state, &[110, 301, 402]);
    // Repeating shift-click keeps the anchor and unions the wider range.
    state.toggle(777, true, &ORDER);
    assert_selection(&state, &[110, 301, 402, 777]);

    let mut backward = state_with(&[65535]);
    backward.toggle(900, true, &ORDER);
    assert_eq!(
        backward.selected_ids(),
        vec![110, 301, 402, 777, 900, 65535]
    );
    assert_eq!(backward.anchor(), Some(65535));
}

#[test]
fn connection_click_toggles_idempotently_and_resets_anchor() {
    let mut state = batch::BatchState::default();
    assert!(state.is_empty());
    assert_eq!(state.anchor(), None);

    state.toggle(402, true, &ORDER);
    assert_selection(&state, &[402]);
    state.toggle(402, false, &ORDER);
    assert!(state.is_empty());
    assert_eq!(state.anchor(), Some(402));

    state.toggle(900, false, &ORDER);
    state.toggle(900, false, &ORDER);
    assert_selection(&state, &[]);
    assert_eq!(state.anchor(), Some(900));

    state.clear();
    assert_selection(&state, &[]);
    // Without an anchor or a matching ordered ID, shift-click is a plain click.
    state.toggle(110, true, &[]);
    assert_selection(&state, &[110]);
}

#[test]
fn connection_visible_select_clear_and_retain_drop_hidden_records() {
    let visible = &ORDER[2..5];
    let mut state = state_with(&[900, 402, 65535]);

    state.select_visible(visible);
    assert_selection(&state, &[900, 402, 110, 777, 65535]);
    state.clear_visible(visible);
    assert_selection(&state, &[900, 65535]);

    state.retain_visible(visible);
    assert_selection(&state, &[]);
    state.toggle(301, false, &ORDER);
    state.clear();
    assert_selection(&state, &[]);

    let mut single = state_with(&[777]);
    assert!(single.is_selected(777));
    assert!(!single.is_selected(900));
    single.retain_visible(&[900]);
    assert!(single.is_empty());
}

#[test]
fn connection_summary_is_multiline_and_uses_redacted_display_helpers() {
    let a = record(11);
    let mut b = record(22);
    b.protocol = TransportProtocol::Udp;
    b.dst_host = "2001:db8::1".into();
    b.dst_port = 53;
    b.state = ConnectionState::Blocked;
    b.action_label = RuleAction::Block.summary();
    b.rule_name = "Block DNS".into();

    let summary = batch::summary(&[&a, &b]);
    let lines: Vec<&str> = summary.lines().collect();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].contains(display::process_name(&a)));
    assert!(lines[0].contains(&display::endpoint(&a.dst_host, a.dst_port)));
    // The proxy ID is redacted before the arrow, so only the safe prefix remains.
    assert!(lines[0].contains("…") && !lines[0].contains("node-with-token"));
    assert!(lines[1].contains(display::process_name(&b)));
    assert!(lines[1].contains("[2001:db8::1]:53"));
    assert!(lines[1].contains(&display::action(&b)));
    // A record ID is not a selection key in the clipboard text.
    assert!(!summary.contains("11") && !summary.contains("22"));
}

#[test]
fn connection_summary_never_exposes_paths_tokens_nics_or_raw_errors() {
    let mut item = record(33);
    item.process_path = "D:\\private\\browser.exe".into();
    item.src_addr = "user:pass@198.51.100.9:51000".into();
    item.nic_name = "nic-CONFIDENTIAL".into();
    item.rule_name = "secret-profile-rule-id".into();
    item.action_label = RuleAction::DirectNic("nic-CONFIDENTIAL".into()).summary();
    item.state = ConnectionState::Error;

    let summary = batch::summary(&[&item]);
    for (idx, marker) in [
        "D:\\private",
        "private\\browser.exe",
        "user:pass",
        "198.51.100.9",
        "51000",
        "nic-CONFIDENTIAL",
        "secret-profile-rule-id",
    ]
    .into_iter()
    .enumerate()
    {
        assert!(
            !summary.contains(marker),
            "summary leaked forbidden marker #{idx}: {summary}"
        );
    }
    assert!(summary.contains(&display::action(&item)));
    // Source address, rule name, process path and interface ID are all absent.
    assert!(!summary.contains('@'));
    assert!(!summary.contains('\n'));
    assert!(!summary.contains('\r'));
}

#[test]
fn connection_summary_keeps_adaptive_group_counts_but_redacts_members() {
    let mut item = record(44);
    item.action_label = RuleAction::AdaptiveGroup {
        candidates: vec!["secret-node-a".into(), "secret-node-b".into()],
        fallback_direct: false,
        max_latency_ms: 1200,
    }
    .summary();
    let summary = batch::summary(&[&item]);
    assert_eq!(summary.lines().count(), 1);
    assert!(summary.contains(&display::action(&item)));
    assert!(!summary.contains("secret-node-a") && !summary.contains("secret-node-b"));
}
