use super::{display, matches_filter, Mode, ProtoFilter};
use crate::ui::tokens::LOG_LINE_LIMIT;
use proxyfiter_core::{
    ConnectionRecord, ConnectionState, EngineMode, RuleAction, TransportProtocol,
};

fn row(id: u64) -> ConnectionRecord {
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
        rule_source: proxyfiter_core::RuleSource::User,
        action_label: "阻断".into(),
        engine_used: EngineMode::MixedInbound,
        nic_name: "private/adapter".into(),
        up_bytes: 0,
        down_bytes: 0,
        rtt_ms: 0,
        lifetime_ms: 65_000,
        state: ConnectionState::Blocked,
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
fn selected_id_follows_reordering_and_expires_when_it_leaves_the_snapshot() {
    let (mut a, mut b) = (row(100), row(200));
    a.state = ConnectionState::Active;
    b.state = ConnectionState::Active;
    let mut mode = Mode::Details(a.id);
    mode.reconcile(&[&b, &a]);
    assert_eq!(mode, Mode::Details(a.id));
    mode.reconcile(&[&b]);
    assert_eq!(mode, Mode::List);
    let mut closed = a;
    closed.state = ConnectionState::Closed;
    mode.reconcile(&[&closed, &b]);
    assert_eq!(mode, Mode::List);
    mode = Mode::Logs;
    mode.reconcile(&[&closed]);
    assert_eq!(mode, Mode::Logs);
}

#[test]
fn logs_are_bounded_and_process_normalization_leaves_the_rule_intact() {
    let mut item = row(1);
    for name in ["mixed-client", "", "<未知进程>"] {
        item.process_name = name.into();
        let logs = display::logs(&[&item; LOG_LINE_LIMIT + 1]);
        assert_eq!(logs.len(), LOG_LINE_LIMIT);
        let line = &logs[0];
        assert!(line.starts_with("[00:01:05] 未识别进程 · UDP [::1]:443"));
        assert!(line.contains("[<未知进程>]"));
        assert!(!line.contains("private/"));
        assert_eq!(display::process(&item), "未识别进程");
    }
    item.pid = 42;
    item.process_name = "mixed-client".into();
    assert_eq!(display::process(&item), "mixed-client · PID 42");
    item.rule_name = "规则\r\n追加行".into();
    assert!(!display::logs(&[&item])[0].contains(['\n', '\r']));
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
    let lines = display::logs(&[&item]);
    assert!(!lines[0].contains("private/"));
    assert!(!lines[0].contains("QA-NIC-ONLY"));
    assert!(lines[0].contains("指定网卡直连 [指定网卡直连 -> 策略说明]"));
    assert!(item.action_label.contains("QA-NIC-ONLY"));
    for id in [String::new(), "x".repeat(600)] {
        item.action_label = RuleAction::DirectNic(id).summary();
        item.action_label.truncate(512);
        assert_eq!(display::action(&item), "指定网卡直连");
        assert!(display::logs(&[&item])[0].contains("指定网卡直连 [指定网卡直连 -> 策略说明]"));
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
        let lines = display::logs(&[&item]);
        assert!(lines[0].contains(&item.action_label));
        assert!(!lines[0].contains("QA-NIC-ONLY"));
    }
}
