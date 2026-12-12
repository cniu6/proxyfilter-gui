use super::*;
use crate::telemetry::usage::MAX_KEYS;

#[test]
fn full_live_and_event_tables_preserve_all_route_and_app_bytes() {
    let store = Arc::new(TelemetryStore::new());
    let count = RING_CAPACITY + 17;
    let mut flows = Vec::new();
    for i in 0..count {
        let guard = store.begin_flow(
            ConnectionRecord {
                id: i as u64,
                process_path: format!("/app/{i}/reader.exe"),
                ..row()
            },
            1,
            &RuleAction::Proxy(format!("p{i}")),
            true,
        );
        guard.add_bytes(2, 1);
        flows.push(guard);
    }
    let live = store.snapshot(usize::MAX);
    assert_eq!(live.active_connections, count);
    assert_eq!(live.recent_connections.len(), RING_CAPACITY);
    assert_eq!(live.app_summaries.len(), MAX_KEYS);
    assert_eq!(live.per_proxy_bytes.len(), MAX_KEYS);
    assert_eq!(live.total_up_bytes, count as u64 * 2);
    for flow in flows {
        flow.close();
    }
    let end = store.snapshot(usize::MAX);
    assert_eq!(end.active_connections, 0);
    assert_eq!(end.recent_connections.len(), RING_CAPACITY);
    assert_eq!(end.closed_connections, count as u64);
    assert_eq!(end.proxy_down_bytes, count as u64);
    assert_eq!(
        end.app_summaries
            .iter()
            .map(|app| app.up_bytes)
            .sum::<u64>(),
        count as u64 * 2
    );
    assert_eq!(end.per_proxy_bytes.values().sum::<u64>(), count as u64 * 3);
    let saved = store.usage_ledger();
    let next = TelemetryStore::new();
    next.restore_ledger(&saved);
    let restored = next.usage_ledger();
    assert_eq!(restored.per_app_up_bytes, saved.per_app_up_bytes);
    assert_eq!(restored.per_proxy_bytes, saved.per_proxy_bytes);
    for i in 0..RING_CAPACITY + 2 {
        store.record_connection(
            ConnectionRecord {
                id: i as u64,
                state: ConnectionState::Blocked,
                ..row()
            },
            0,
        );
    }
    let recent = store.snapshot(usize::MAX).recent_connections;
    assert_eq!(recent.len(), RING_CAPACITY);
    assert_eq!(recent.last().unwrap().id, 2);
    assert_eq!(recent[0].id, RING_CAPACITY as u64 + 1);
}

#[test]
fn chart_log_payloads_and_numeric_counters_are_bounded() {
    let store = Arc::new(TelemetryStore::new());
    let flow = store.begin_flow(
        ConnectionRecord {
            dst_host: "example.test\n\r".repeat(1024),
            process_path: "超长路径".repeat(1024),
            ..row()
        },
        0,
        &RuleAction::Direct,
        true,
    );
    flow.add_bytes(u64::MAX, u64::MAX);
    flow.add_bytes(1, 2);
    flow.close();
    for i in 0..CHART_POINTS + 2 {
        store.sample(
            format!("{i}:{}", "样本".repeat(100)),
            Duration::from_millis(1),
        );
    }
    let snap = store.snapshot(1);
    let log = &snap.recent_connections[0];
    assert_eq!(snap.total_up_bytes, u64::MAX);
    assert_eq!(snap.direct_down_bytes, u64::MAX);
    assert!(log.dst_host.len() <= 512);
    assert!(log.process_path.len() <= 1024);
    assert_eq!(format_proxifier_log_line(log).lines().count(), 1);
    assert_eq!(snap.history.len(), CHART_POINTS);
    assert!(snap.history[0].tick_label.starts_with("2:"));
    assert!(snap.history.iter().all(|p| p.tick_label.len() <= 64));
    assert_eq!(store.usage_ledger().per_app_up_bytes["<其他>"], u64::MAX);
}

#[test]
fn simultaneous_upload_download_and_checkpoint_do_not_lose_or_replay_writes() {
    let store = Arc::new(TelemetryStore::new());
    let flow = store.begin_flow(row(), 3, &RuleAction::Proxy("node".into()), true);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for _ in 0..20_000 {
                flow.add_bytes(1, 0);
            }
        });
        scope.spawn(|| {
            for _ in 0..30_000 {
                flow.add_bytes(0, 2);
            }
        });
        for _ in 0..100 {
            let ledger = store.usage_ledger();
            assert_eq!(
                ledger.proxy_up_bytes + ledger.proxy_down_bytes,
                ledger.per_proxy_bytes.values().sum::<u64>()
            );
            let snapshot = store.snapshot(1);
            assert_eq!(snapshot.total_up_bytes, snapshot.app_summaries[0].up_bytes);
            assert_eq!(
                snapshot.total_down_bytes,
                snapshot.recent_connections[0].down_bytes
            );
            store.sample(String::new(), Duration::from_secs(1));
        }
    });
    flow.close();
    let end = store.snapshot(1);
    assert_eq!((end.proxy_up_bytes, end.proxy_down_bytes), (20_000, 60_000));
    assert_eq!(end.per_proxy_bytes["node"], 80_000);
    assert_eq!(end.closed_connections, 1);
}

#[test]
fn restoring_the_other_bucket_first_preserves_the_last_application_and_node() {
    let mut ledger = crate::UsageLedger::default();
    // Restoration reads the upload map first. The reserved key is already
    // present when the final (511th) download-only identity arrives.
    ledger.per_app_up_bytes.insert("<其他>".to_owned(), 1);
    ledger.per_proxy_bytes.insert("<其他>".to_owned(), 1);
    for index in 1..MAX_KEYS {
        ledger.per_app_down_bytes.insert(format!("app{index}"), 1);
        ledger.per_proxy_bytes.insert(format!("node{index}"), 1);
    }
    let store = TelemetryStore::new();
    store.restore_ledger(&ledger);
    let saved = store.usage_ledger();
    assert_eq!(saved.per_app_down_bytes.len(), MAX_KEYS);
    assert_eq!(saved.per_app_down_bytes["<其他>"], 0);
    assert_eq!(saved.per_proxy_bytes, ledger.per_proxy_bytes);
}

#[test]
fn public_log_output_is_one_line_and_distinguishes_ipv6_ports() {
    let mut event = ConnectionRecord {
        process_name: "reader\n.exe".to_owned(),
        dst_host: "::1".into(),
        is_ipv6: true,
        protocol: TransportProtocol::Udp,
        rule_name: "a\r\nb".into(),
        ..row()
    };
    for (state, expected) in [
        (ConnectionState::Active, "活跃"),
        (ConnectionState::Blocked, "已阻断"),
        (ConnectionState::Closed, "已关闭"),
        (ConnectionState::Error, "失败"),
    ] {
        event.state = state;
        let line = format_proxifier_log_line(&event);
        assert_eq!(line.lines().count(), 1);
        assert!(line.contains("[::1]:443"));
        assert!(line.contains("UDP"));
        assert!(line.contains(expected));
    }
}
