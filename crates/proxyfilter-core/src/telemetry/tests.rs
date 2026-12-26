mod limits;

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
        rule_source: crate::RuleSource::User,
        action_label: "test".into(),
        engine_used: EngineMode::MixedInbound,
        nic_name: String::new(),
        up_bytes: 0,
        down_bytes: 0,
        rtt_ms: 0,
        lifetime_ms: 20,
        state: ConnectionState::Active,
        failure: None,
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
    assert_eq!(live.active_tcp_connections, 1);
    assert_eq!(live.active_udp_connections, 1);
    assert_eq!(live.route_flows.len(), 2);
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
    assert_eq!(live.history[0].active_connections, 2);
    assert_eq!(live.current_up_bps, 1536);
    assert_eq!(live.app_summaries[0].down_bps, 3584);
    udp.add_bytes(0, 1);
    udp.close();
    tcp.fail();
    let end = store.snapshot(10);
    assert_eq!(end.total_connections, 2);
    assert_eq!(end.active_connections, 0);
    assert_eq!(end.active_tcp_connections, 0);
    assert_eq!(end.active_udp_connections, 0);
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
    let snap = store.snapshot(10);
    assert_eq!(snap.direct_up_bytes, 12);
    assert_eq!(snap.error_connections, 1);
    assert!(snap.recent_connections.is_empty());
    assert!(snap.app_summaries.is_empty());
    assert!(snap.history.is_empty());
    store
        .begin_flow(row(), 9, &RuleAction::Direct, true)
        .block();
    let snap = store.snapshot(10);
    assert_eq!(snap.active_connections, 0);
    assert_eq!(snap.total_connections, 2);
    assert_eq!(snap.blocked_connections, 1);
    assert_eq!(snap.total_up_bytes, 12);
    assert_eq!(snap.avg_rule_eval_ns, 10);
}

#[test]
fn clear_while_live_keeps_future_bytes_and_lifecycle() {
    let store = Arc::new(TelemetryStore::new());
    let guard = store.begin_flow(row(), 1, &RuleAction::Proxy("node".into()), true);
    guard.add_bytes(11, 12);
    store.sample("before".into(), Duration::from_secs(1));
    guard.add_bytes(13, 14);
    store.clear_all();
    let clear = store.snapshot(1);
    assert_eq!(clear.total_up_bytes, 0);
    assert_eq!(clear.active_connections, 1);
    assert_eq!(clear.app_summaries[0].active_conns, 1);
    assert_eq!(clear.recent_connections[0].down_bytes, 0);
    assert_eq!(clear.current_up_bps, 0);
    guard.add_bytes(1, 2);
    guard.close();
    let after = store.snapshot(1);
    assert_eq!(after.active_connections, 0);
    assert_eq!(after.total_connections, 1);
    assert_eq!(after.closed_connections, 1);
    assert_eq!(after.recent_connections[0].down_bytes, 2);
    assert_eq!(after.app_summaries[0].up_bytes, 1);
    assert_eq!(after.per_proxy_bytes["node"], 3);
    store.clear_all();
    assert!(store.snapshot(10).app_summaries.is_empty());
}

#[test]
fn old_rule_names_remain_literal_and_new_sources_round_trip() {
    let mut event = row();
    event.rule_name = "默认兜底策略".into();
    event.rule_source = crate::RuleSource::Default;
    let mut json = serde_json::to_value(event).unwrap();
    let current: ConnectionRecord = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(current.rule_source, crate::RuleSource::Default);
    json.as_object_mut().unwrap().remove("rule_source");
    let old: ConnectionRecord = serde_json::from_value(json).unwrap();
    assert_eq!(old.rule_source, crate::RuleSource::User);
    assert_eq!(old.rule_name, current.rule_name);
}

#[test]
fn proxy_flows_failing_before_a_reply_are_reported_once_for_health_checks() {
    let store = Arc::new(TelemetryStore::new());
    let dead = RuleAction::Proxy("dead".to_owned());
    let alive = RuleAction::Proxy("alive".to_owned());
    store.begin_flow(row(), 1, &dead, true).fail();
    store.begin_flow(row(), 1, &dead, true).fail();
    let replied = store.begin_flow(row(), 1, &alive, true);
    replied.add_bytes(1, 5);
    replied.fail();
    store.begin_flow(row(), 1, &alive, true).close();
    store.begin_flow(row(), 1, &RuleAction::Direct, true).fail();
    assert_eq!(store.take_upstream_failures(), vec!["dead".to_owned()]);
    assert!(store.take_upstream_failures().is_empty());
}

#[test]
fn a_resent_syn_is_one_blocked_attempt() {
    let store = Arc::new(TelemetryStore::new());
    let block = |at: u64, src: &str| {
        store
            .begin_flow(
                ConnectionRecord {
                    timestamp_ms: at,
                    src_addr: src.into(),
                    ..row()
                },
                1,
                &RuleAction::Block,
                true,
            )
            .block()
    };
    assert!(block(1_000, "10.0.0.2:40000"));
    // The client's TCP stack resends the same SYN after 1, 3, 7, 15 and 31 s.
    for at in [2_000, 4_000, 8_000, 16_000, 32_000] {
        assert!(!block(at, "10.0.0.2:40000"));
    }
    // A new socket is a new attempt, and so is the same one much later.
    assert!(block(4_500, "10.0.0.2:40001"));
    assert!(block(120_000, "10.0.0.2:40000"));
    let snap = store.snapshot(10);
    assert_eq!(snap.blocked_connections, 3);
    assert_eq!(snap.recent_connections.len(), 3);
    assert_eq!(snap.active_connections, 0);
    assert_eq!(snap.total_connections, 3);
    assert_eq!(snap.route_flows[0].total_conns, 3);
}

#[test]
fn a_resent_datagram_still_counts() {
    let store = Arc::new(TelemetryStore::new());
    for _ in 0..2 {
        assert!(store
            .begin_flow(
                ConnectionRecord {
                    protocol: TransportProtocol::Udp,
                    ..row()
                },
                1,
                &RuleAction::Block,
                true,
            )
            .block());
    }
    assert_eq!(store.snapshot(10).blocked_connections, 2);
}

#[test]
fn replied_flag_survives_clear_all_and_overflow_slots() {
    let store = Arc::new(TelemetryStore::new());
    let g = store.begin_flow(row(), 1, &RuleAction::Proxy("n1".into()), false);
    g.add_bytes(10, 20);
    store.clear_all();
    g.fail();
    assert!(store.take_upstream_failures().is_empty());

    // Fill active ring to capacity so the next flow gets `slot == None`.
    let mut guards = Vec::with_capacity(RING_CAPACITY);
    for _ in 0..RING_CAPACITY {
        guards.push(store.begin_flow(row(), 1, &RuleAction::Direct, true));
    }
    let overflow = store.begin_flow(row(), 1, &RuleAction::Proxy("n2".into()), false);
    overflow.add_bytes(5, 15);
    overflow.fail();
    drop(guards);
    assert!(store.take_upstream_failures().is_empty());
}

#[test]
fn backwards_clock_jump_does_not_fold_distinct_blocked_attempts() {
    let store = Arc::new(TelemetryStore::new());
    let block = |at: u64| {
        store
            .begin_flow(
                ConnectionRecord {
                    timestamp_ms: at,
                    src_addr: "10.0.0.2:40000".into(),
                    ..row()
                },
                1,
                &RuleAction::Block,
                true,
            )
            .block()
    };
    assert!(block(5_000_000));
    // Wall clock adjusted backwards by > BLOCK_RETRY_MS must still record as a distinct attempt.
    assert!(block(1_000_000));
    assert_eq!(store.snapshot(10).blocked_connections, 2);
}
