use super::{
    display, filter_and_sort_rows, matches_filter, ConnSort, ConnStateFilter, ProtoFilter,
};
use crate::ui::tokens::LOG_LINE_LIMIT;
use proxyfilter_core::{
    ConnectionRecord, ConnectionState, EngineMode, RuleAction, TransportProtocol,
};

pub(super) fn row(id: u64) -> ConnectionRecord {
    ConnectionRecord {
        id,
        timestamp_ms: 86_400_000 + 65_000,
        pid: 0,
        process_name: "mixed-client".into(),
        process_path: "private/path".into(),
        protocol: TransportProtocol::Udp,
        is_ipv6: true,
        src_addr: "private/source".into(),
        dst_host: "::1".into(),
        dst_ip: None,
        dst_port: 443,
        rule_name: "<未知进程>".into(),
        rule_source: proxyfilter_core::RuleSource::User,
        action_label: "阻断".into(),
        engine_used: EngineMode::MixedInbound,
        nic_name: "private/adapter".into(),
        up_bytes: 0,
        down_bytes: 0,
        rtt_ms: 0,
        lifetime_ms: 65_000,
        state: ConnectionState::Blocked,
        failure: None,
    }
}

#[test]
fn show_an_unambiguous_target_and_port() {
    assert_eq!(display::endpoint("example.org", 443), "example.org:443");
    assert_eq!(display::endpoint("::1", 80), "[::1]:80");
    assert_eq!(display::endpoint("[::1]", 80), "[::1]:80");
}

#[test]
fn udp_443_is_not_inferred_to_be_quic() {
    let item = row(1);
    assert!(matches_filter(ProtoFilter::All, item.protocol));
    assert!(matches_filter(ProtoFilter::Udp, item.protocol));
    assert!(!matches_filter(ProtoFilter::Quic, item.protocol));
    assert!(!matches_filter(ProtoFilter::Tcp, item.protocol));
    assert!(matches_filter(ProtoFilter::Quic, TransportProtocol::Quic));
}

#[test]
fn logs_are_bounded_and_process_normalization_leaves_the_rule_intact() {
    crate::i18n::with_locale(crate::i18n::Locale::Zh, || {
        let mut item = row(1);
        let expected_time = chrono::DateTime::from_timestamp_millis(item.timestamp_ms as i64)
            .unwrap()
            .with_timezone(&chrono::Local)
            .format("%H:%M:%S");
        let expected_prefix = format!("[{expected_time}] 未识别进程 · UDP [::1]:443");
        for name in ["mixed-client", "", "<未知进程>"] {
            item.process_name = name.into();
            let logs = display::logs(&[&item; LOG_LINE_LIMIT + 1], &Default::default());
            assert_eq!(logs.len(), LOG_LINE_LIMIT);
            let line = &logs[0];
            assert!(line.starts_with(&expected_prefix));
            assert!(line.contains("[<未知进程>]"));
            assert!(!line.contains("private/"));
            assert_eq!(display::process(&item), "未识别进程");
        }
        item.pid = 42;
        item.process_name = "mixed-client".into();
        assert_eq!(display::process(&item), "mixed-client · PID 42");
        item.rule_name = "规则\r\n追加行".into();
        assert!(!display::logs(&[&item], &Default::default())[0].contains(['\n', '\r']));
    });
}

#[test]
fn duration_and_setup_are_distinct_for_failed_connections() {
    let mut item = row(1);
    item.state = ConnectionState::Error;
    assert_eq!(display::elapsed(item.lifetime_ms), "1分05秒");
    assert_eq!(display::elapsed(0), "0 ms");
    assert_eq!(display::elapsed(999), "999 ms");
    assert_eq!(display::elapsed(1_025), "1.02 秒");
    assert_eq!(display::elapsed(3_600_000), "1时00分");
    assert_eq!(display::elapsed(86_400_000), "1天00时");
    assert_eq!(display::setup(0), "未记录或不足 1 ms");
    assert_eq!(display::setup(7), "7 ms");
    item.dst_host = "x".repeat(512);
    let fields = display::details(&item);
    let expected = format!("{}:443", item.dst_host);
    assert!(fields.iter().any(|(_, value)| *value == expected));
    assert_eq!(display::state_label(item.state), "失败");
    assert!(fields.iter().any(|(_, value)| value == "未记录具体原因"));
    assert!(fields.iter().any(|(_, value)| value == "<未知进程>"));
    assert!(!fields.iter().any(|(_, value)| value.contains("private/")));
}

#[test]
fn adapter_action_is_private_even_when_the_engine_includes_its_id() {
    let mut item = row(1);
    item.action_label = RuleAction::DirectNic("QA-NIC-ONLY".into()).summary();
    item.rule_name = "指定网卡直连 -> 策略说明".into();
    assert_eq!(display::action(&item), "指定网卡直连");
    let fields = display::details(&item);
    assert!(!fields.iter().any(|(_, value)| value.contains("private/")));
    assert!(!fields
        .iter()
        .any(|(_, value)| value.contains("QA-NIC-ONLY")));
    let lines = display::logs(&[&item], &Default::default());
    assert!(!lines[0].contains("private/"));
    assert!(!lines[0].contains("QA-NIC-ONLY"));
    assert!(lines[0].contains("指定网卡直连 [指定网卡直连 -> 策略说明]"));
    assert!(item.action_label.contains("QA-NIC-ONLY"));
    for id in [String::new(), "x".repeat(600)] {
        item.action_label = RuleAction::DirectNic(id).summary();
        item.action_label.truncate(512);
        assert_eq!(display::action(&item), "指定网卡直连");
        assert!(display::logs(&[&item], &Default::default())[0]
            .contains("指定网卡直连 [指定网卡直连 -> 策略说明]"));
    }
}

#[test]
fn non_adapter_actions_keep_the_original_summary() {
    let mut item = row(1);
    // A proxy can also specify an outbound interface; its action is still proxy.
    item.nic_name = "QA-NIC-ONLY".into();
    for action in [
        RuleAction::Direct,
        RuleAction::Block,
        RuleAction::Proxy("指定网卡直连 -> 示例".into()),
        RuleAction::AdaptiveGroup {
            candidates: vec!["a".into()],
            fallback_direct: false,
            max_latency_ms: 100,
        },
    ] {
        item.action_label = action.summary();
        assert_eq!(display::action(&item), item.action_label);
        assert!(display::details(&item)
            .iter()
            .any(|(label, value)| *label == "动作" && *value == item.action_label));
        let lines = display::logs(&[&item], &Default::default());
        assert!(lines[0].contains(&item.action_label));
        assert!(!lines[0].contains("QA-NIC-ONLY"));
    }
}

#[test]
fn switching_locale_relabels_existing_records_but_never_user_content() {
    use crate::i18n::{with_locale, Locale};
    use proxyfilter_core::RuleSource;
    let mut item = row(8);
    item.process_name = "默认兜底策略".to_owned();
    item.rule_name = "DNS 重复查询".to_owned();
    item.action_label = RuleAction::DirectNic("QA-NIC-ONLY".into()).summary();
    item.engine_used = EngineMode::WinDivert;
    let source = item.clone();
    with_locale(Locale::En, || {
        assert_eq!(display::elapsed(1_025), "1.02 s");
        assert_eq!(display::elapsed(65_000), "1m 05s");
        assert_eq!(display::elapsed(86_400_000), "1d 00h");
        assert_eq!(display::process(&item), "默认兜底策略");
        assert_eq!(display::rule(&item), "DNS 重复查询");
        let line = &display::logs(&[&item], &Default::default())[0];
        assert!(line.contains("Blocked · Direct via interface [DNS 重复查询]"));
        assert!(line.ends_with("65000 ms"));
        assert!(!line.contains("QA-NIC-ONLY"));
        assert!(!line.contains("private/"));
        assert!(display::details(&item)
            .iter()
            .any(|(_, v)| v == "UDP · WinDivert"));
        item.rule_source = RuleSource::DnsQuestionLoop;
        assert_eq!(display::rule(&item), "Repeated DNS query");
        item.rule_source = RuleSource::Default;
        assert_eq!(display::rule(&item), "Default policy");
    });
    with_locale(Locale::Zh, || {
        assert_eq!(display::rule(&item), "默认兜底策略");
        assert_eq!(display::action(&item), "指定网卡直连");
    });
    assert_eq!(source.action_label, item.action_label);
    assert_eq!(source.rule_name, item.rule_name);
}

#[test]
fn localized_log_cleans_each_field_and_preserves_proxy_ids() {
    crate::i18n::with_locale(crate::i18n::Locale::En, || {
        let mut item = row(8);
        item.rule_name = "my\r\nrule\u{2028}name".into();
        item.dst_host = "target\u{2029}host".into();
        item.action_label = RuleAction::Proxy("指定网卡直连 -> 自定义".to_owned()).summary();
        let line = &display::logs(&[&item], &Default::default())[0];
        assert!(!line.contains(['\n', '\r', '\u{2028}', '\u{2029}']));
        assert!(line.contains("Unknown process"));
        assert!(line.contains("Proxy → 指定网卡直连 -> 自定义 [my  rule name]"));
        assert!(!line.contains("private/"));
    });
}

#[test]
fn state_filter_search_and_sort_order_connections_cleanly() {
    let mut a = row(1);
    a.process_name = "curl.exe".into();
    a.dst_host = "api.github.com".into();
    a.protocol = TransportProtocol::Tcp;
    a.state = ConnectionState::Active;
    a.down_bytes = 500;
    a.up_bytes = 100;
    a.lifetime_ms = 200;

    let mut b = row(2);
    b.process_name = "chrome.exe".into();
    b.dst_host = "example.com".into();
    b.protocol = TransportProtocol::Tcp;
    b.state = ConnectionState::Closed;
    b.down_bytes = 2000;
    b.up_bytes = 400;
    b.lifetime_ms = 50;

    let mut c = row(3);
    c.process_name = "discord.exe".into();
    c.dst_host = "voice.example.org".into();
    c.protocol = TransportProtocol::Udp;
    c.state = ConnectionState::Blocked;
    c.down_bytes = 0;
    c.up_bytes = 0;
    c.lifetime_ms = 10;

    let all = vec![a, b, c];
    let blocked = filter_and_sort_rows(
        &all,
        ProtoFilter::All,
        ConnStateFilter::Blocked,
        "",
        ConnSort::Default,
        true,
        |_| Default::default(),
    );
    assert_eq!(blocked.len(), 1);
    assert_eq!(blocked[0].id, 3);

    let searched = filter_and_sort_rows(
        &all,
        ProtoFilter::Tcp,
        ConnStateFilter::All,
        "chrome",
        ConnSort::Default,
        true,
        |_| Default::default(),
    );
    assert_eq!(searched.len(), 1);
    assert_eq!(searched[0].id, 2);

    let sorted_down_desc = filter_and_sort_rows(
        &all,
        ProtoFilter::All,
        ConnStateFilter::All,
        "",
        ConnSort::DownBytes,
        true,
        |_| Default::default(),
    );
    assert_eq!(
        sorted_down_desc.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![2, 1, 3]
    );

    let sorted_app_asc = filter_and_sort_rows(
        &all,
        ProtoFilter::All,
        ConnStateFilter::All,
        "",
        ConnSort::App,
        false,
        |_| Default::default(),
    );
    assert_eq!(
        sorted_app_asc.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![2, 1, 3]
    );

    let sorted_proto = filter_and_sort_rows(
        &all,
        ProtoFilter::All,
        ConnStateFilter::All,
        "",
        ConnSort::Protocol,
        false,
        |_| Default::default(),
    );
    assert_eq!(sorted_proto.len(), 3);

    let sorted_state = filter_and_sort_rows(
        &all,
        ProtoFilter::All,
        ConnStateFilter::All,
        "",
        ConnSort::State,
        false,
        |_| Default::default(),
    );
    assert_eq!(sorted_state[0].state, ConnectionState::Active);
}

#[test]
fn text_log_names_the_node_instead_of_its_id() {
    let mut item = row(7);
    item.action_label = RuleAction::Proxy("node-18f2".into()).summary();
    let names = [("node-18f2".to_owned(), "A-socks".to_owned())]
        .into_iter()
        .collect();
    let line = &display::logs(&[&item], &names)[0];
    assert!(line.contains("A-socks"), "{line}");
    assert!(!line.contains("node-18f2"), "{line}");
}

#[test]
fn a_failed_log_line_says_why() {
    let mut item = row(8);
    item.state = ConnectionState::Error;
    item.failure = Some(proxyfilter_core::FailureReason::Refused);
    let line = &display::logs(&[&item], &Default::default())[0];
    assert!(line.contains(display::failure(item.failure)), "{line}");
}

#[test]
fn a_search_takes_alternatives_and_numbers_mean_pid_or_port() {
    let mut a = row(1);
    a.pid = 5120;
    a.process_name = "web".into();
    a.dst_host = "one.example".into();
    let mut b = row(2);
    b.pid = 8;
    b.process_name = "chat".into();
    b.dst_host = "two.example".into();
    b.dst_port = 5120;
    let all = [a, b];
    let ids = |text: &str| -> Vec<u64> {
        filter_and_sort_rows(
            &all,
            ProtoFilter::All,
            ConnStateFilter::All,
            text,
            ConnSort::Default,
            true,
            |_| Default::default(),
        )
        .iter()
        .map(|row| row.id)
        .collect()
    };
    assert_eq!(ids("5120"), [1, 2]);
    assert_eq!(ids("8"), [2], "a PID is matched whole");
    assert_eq!(ids("ONE | chat"), [1, 2]);
    assert_eq!(ids("two"), [2]);
}

#[test]
fn hover_freeze_freezes_snapshot_and_speeds_until_exit() {
    use std::time::{Duration, Instant};

    let mut view = super::View::new(&crate::ui::prefs::UiPrefs::default());
    let t0 = Instant::now();
    let mut r1 = row(1);
    r1.state = ConnectionState::Active;
    r1.down_bytes = 0;
    r1.up_bytes = 0;
    view.speeds.sample(t0, &[r1.clone()]);

    r1.down_bytes = 1000;
    r1.up_bytes = 500;
    view.speeds
        .sample(t0 + Duration::from_secs(1), &[r1.clone()]);
    let initial_speed = view.speed(1);
    assert_eq!(initial_speed.down, 1000);
    assert_eq!(initial_speed.up, 500);

    let mut snapshot = 10u64;
    let mut frozen = None;

    // Entering hover with hold_order enabled freezes both snapshot and speeds.
    view.hovered = true;
    assert!(view.hover_frozen(true));
    view.sync_hold(true, true, &mut frozen, &snapshot);
    assert_eq!(frozen, Some(10));

    // Subsequent live updates do not alter frozen snapshot or speed.
    snapshot = 20;
    r1.down_bytes = 5000;
    r1.up_bytes = 2500;
    view.speeds
        .sample(t0 + Duration::from_secs(2), &[r1.clone()]);
    view.sync_hold(true, true, &mut frozen, &snapshot);
    assert_eq!(frozen, Some(10));
    assert_eq!(view.speed(1), initial_speed);

    // Leaving hover releases both snapshot and speeds back to live values.
    view.hovered = false;
    assert!(!view.hover_frozen(true));
    view.sync_hold(true, true, &mut frozen, &snapshot);
    assert_eq!(frozen, None);
    assert_eq!(view.frozen_speeds, None);
    assert_eq!(view.speed(1).down, 4000);
    assert_eq!(view.speed(1).up, 2000);

    // Log view and disabled hold_order do not hover-freeze.
    view.hovered = true;
    view.log = true;
    assert!(!view.hover_frozen(true));
    view.sync_hold(true, true, &mut frozen, &snapshot);
    assert_eq!(frozen, None);

    view.log = false;
    assert!(!view.hover_frozen(false));
    view.sync_hold(false, true, &mut frozen, &snapshot);
    assert_eq!(frozen, None);
}
