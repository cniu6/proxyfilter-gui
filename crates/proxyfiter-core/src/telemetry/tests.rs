use super::*;
use crate::model::{EngineMode, RuleAction, TransportProtocol};
use std::sync::Arc;
use std::time::Duration;

fn row() -> ConnectionRecord {
    ConnectionRecord {
        id: 1,
        timestamp_ms: 100,
        pid: 4,
        process_name: "reader.exe".into(),
        process_path: r"C:\tools\reader.exe".into(),
        protocol: TransportProtocol::Tcp,
        is_ipv6: false,
        src_addr: "127.0.0.1:30123".into(),
        dst_host: "example.test".into(),
        dst_ip: None,
        dst_port: 443,
        rule_name: "test".into(),
        action_label: "test".into(),
        engine_used: EngineMode::MixedInbound,
        nic_name: String::new(),
        up_bytes: 0,
        down_bytes: 0,
        rtt_ms: 0,
        lifetime_ms: 20,
        state: ConnectionState::Active,
    }
}

#[test]
fn live_and_terminal_bytes_are_counted_once_per_route() {
    let store = Arc::new(TelemetryStore::new());
    let tcp = store.begin_flow(row(), 10, &RuleAction::Direct, true);
    let udp = store.begin_flow(
        ConnectionRecord {
            protocol: TransportProtocol::Udp,
            ..row()
        },
        30,
        &RuleAction::Proxy("p1".into()),
        true,
    );
    tcp.set_rtt_ms(8);
    tcp.add_bytes(1024, 3072);
    udp.add_bytes(2048, 4096);
    let live = store.snapshot(2);
    assert_eq!(live.total_connections, 2);
    assert_eq!(live.active_connections, 2);
    assert_eq!(live.app_summaries[0].active_conns, 2);
    assert_eq!(live.recent_connections[1].rtt_ms, 8);
    assert_eq!(live.recent_connections[1].down_bytes, 3072);
    assert_eq!(live.recent_connections[0].up_bytes, 2048);
    assert_eq!(live.per_proxy_bytes["p1"], 6144);
    assert_eq!(live.avg_rule_eval_ns, 20);
    assert!(live.history.is_empty());
    store.sample("0".into(), Duration::ZERO);
    store.sample("1".into(), Duration::from_secs(2));
    let live = store.snapshot(0);
    assert!(live.recent_connections.is_empty());
    assert_eq!(live.history.len(), 1);
    assert_eq!(live.history[0].direct_kbps, 2.0);
    assert_eq!(live.history[0].proxy_kbps, 3.0);
    assert_eq!(live.current_up_bps, 1536);
    assert_eq!(live.app_summaries[0].down_bps, 3584);
    udp.add_bytes(0, 1);
    udp.close();
    tcp.fail();
    let end = store.snapshot(10);
    assert_eq!(end.total_connections, 2);
    assert_eq!(end.active_connections, 0);
    assert_eq!(end.closed_connections, 1);
    assert_eq!(end.error_connections, 1);
    assert_eq!(end.recent_connections.len(), 2);
    assert_eq!(end.recent_connections[0].state, ConnectionState::Error);
    assert_eq!(end.recent_connections[1].down_bytes, 4097);
    assert_eq!(end.per_proxy_bytes["p1"], 6145);
    assert_eq!((end.total_up_bytes, end.total_down_bytes), (3072, 7169));
    assert_eq!((end.direct_up_bytes, end.proxy_down_bytes), (1024, 4097));
    assert_eq!(end.app_summaries[0].active_conns, 0);
    assert_eq!(end.app_summaries[0].down_bytes, 7169);
    store.sample("2".into(), Duration::from_secs(1));
    assert_eq!(store.snapshot(0).current_down_bps, 1);
}

#[test]
fn denial_and_cancellation_do_not_leak_active_rows_or_hidden_direct_info() {
    let store = Arc::new(TelemetryStore::new());
    let direct = store.begin_flow(row(), 11, &RuleAction::DirectNic("id".into()), false);
    direct.add_bytes(12, 30);
    let snap = store.snapshot(10);
    assert_eq!(snap.active_connections, 1);
    assert!(snap.recent_connections.is_empty());
    assert!(snap.app_summaries.is_empty());
    drop(direct);
    store.seed_demo_data();
    let snap = store.snapshot(10);
    assert_eq!(snap.direct_up_bytes, 12);
    assert_eq!(snap.error_connections, 1);
    assert!(snap.recent_connections.is_empty());
    assert!(snap.app_summaries.is_empty());
    assert!(snap.history.is_empty());
    store.record_connection(
        ConnectionRecord {
            state: ConnectionState::Blocked,
            up_bytes: 123,
            ..row()
        },
        0,
    );
    store
        .begin_flow(row(), 9, &RuleAction::Direct, true)
        .block();
    let snap = store.snapshot(10);
    assert_eq!(snap.active_connections, 0);
    assert_eq!(snap.total_connections, 3);
    assert_eq!(snap.blocked_connections, 2);
    assert_eq!(snap.total_up_bytes, 12);
    assert_eq!(snap.avg_rule_eval_ns, 10);
}
