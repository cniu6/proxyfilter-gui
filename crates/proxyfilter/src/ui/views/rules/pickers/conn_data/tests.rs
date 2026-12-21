//! Pure-logic coverage for the connection pickers: term extraction, the
//! 「用作条件」 mapping, system-table filters and the UI row cap.
use super::recent::recent_rows;
use super::system::{sys_view, SYS_ROW_LIMIT};
use super::{CondFlags, PickedKey};
use proxyfilter_core::{
    ConnectionRecord, ConnectionState, EngineMode, RuleAction, RuleSource, TransportProtocol,
};
use proxyfilter_engine::{ConnectionTable, SocketState, SystemConnection};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

fn record(id: u64, host: &str, ip: Option<IpAddr>, port: u16) -> ConnectionRecord {
    ConnectionRecord {
        id,
        timestamp_ms: 0,
        pid: 42,
        process_name: "chrome.exe".into(),
        process_path: String::new(),
        protocol: TransportProtocol::Tcp,
        is_ipv6: false,
        src_addr: String::new(),
        dst_host: host.into(),
        dst_ip: ip,
        dst_port: port,
        rule_name: "直连".into(),
        rule_source: RuleSource::User,
        action_label: "直连".into(),
        engine_used: EngineMode::MixedInbound,
        nic_name: String::new(),
        up_bytes: 0,
        down_bytes: 0,
        rtt_ms: 0,
        lifetime_ms: 0,
        state: ConnectionState::Active,
        failure: None,
    }
}

fn conn(
    protocol: TransportProtocol,
    remote: Option<SocketAddr>,
    state: Option<SocketState>,
    process: &str,
) -> SystemConnection {
    SystemConnection {
        protocol,
        local: "192.168.1.2:50000".parse().unwrap(),
        remote,
        state,
        pid: 77,
        process: process.into(),
    }
}

#[test]
fn recent_target_prefers_domain_then_ip() {
    let ip: IpAddr = Ipv4Addr::new(93, 184, 216, 34).into();
    // Domain host wins even when an address was resolved.
    let rows = recent_rows(&[record(1, "example.com", Some(ip), 443)], "");
    assert_eq!(rows[0].picked.host_term.as_deref(), Some("example.com"));
    // An IP-shaped host falls back to the canonical address text.
    let rows = recent_rows(&[record(2, "93.184.216.34", Some(ip), 443)], "");
    assert_eq!(rows[0].picked.host_term.as_deref(), Some("93.184.216.34"));
    // No host text at all still yields the resolved address.
    let rows = recent_rows(&[record(3, "", Some(ip), 443)], "");
    assert_eq!(rows[0].picked.host_term.as_deref(), Some("93.184.216.34"));
    assert_eq!(rows[0].picked.port_term, Some(443));
    assert_eq!(rows[0].picked.app_term.as_deref(), Some("chrome.exe"));
    assert_eq!(rows[0].picked.key, PickedKey::Recent(3));
    assert!(rows[0].picked.has_terms());
}

#[test]
fn recent_rows_without_usable_terms_stay_unpickable() {
    let mut row = record(9, "", None, 0);
    row.pid = 0;
    row.process_name = "<未知进程>".into();
    let rows = recent_rows(&[row], "");
    assert!(!rows[0].picked.has_terms());
    // The display labels still render.
    assert_eq!(rows[0].process_label, "未识别进程");
}

#[test]
fn recent_search_filters_display_fields() {
    let rows = vec![
        record(1, "example.com", None, 443),
        record(2, "other.org", None, 80),
    ];
    assert_eq!(recent_rows(&rows, "example").len(), 1);
    assert_eq!(recent_rows(&rows, "CHROME").len(), 2);
    assert_eq!(recent_rows(&rows, "443").len(), 1);
    assert!(recent_rows(&rows, "zzz").is_empty());
}

#[test]
fn additions_follow_the_checked_conditions_only() {
    let rows = recent_rows(&[record(1, "example.com", None, 443)], "");
    let picked = &rows[0].picked;
    let all = picked.additions(&CondFlags::new());
    assert_eq!(all.apps, ["chrome.exe"]);
    assert_eq!(all.hosts, ["example.com"]);
    assert_eq!(all.ports, ["443"]);
    assert_eq!(all.protocol, None, "protocol is opt-in");
    let none = picked.additions(&CondFlags {
        app: false,
        target: false,
        port: false,
        protocol: false,
    });
    assert!(none.apps.is_empty() && none.hosts.is_empty() && none.ports.is_empty());
    // QUIC rows never narrow the draft protocol.
    let mut quic = record(2, "v.example", None, 443);
    quic.protocol = TransportProtocol::Quic;
    let picked = &recent_rows(&[quic], "")[0].picked;
    let terms = picked.additions(&CondFlags {
        protocol: true,
        ..CondFlags::new()
    });
    assert_eq!(terms.protocol, None);
    let mut udp = record(3, "d.example", None, 53);
    udp.protocol = TransportProtocol::Udp;
    let picked = &recent_rows(&[udp], "")[0].picked;
    let terms = picked.additions(&CondFlags {
        protocol: true,
        ..CondFlags::new()
    });
    assert_eq!(terms.protocol, Some(TransportProtocol::Udp));
}

#[test]
fn system_filters_and_paging_stay_bounded() {
    let remote: SocketAddr = "93.184.216.34:443".parse().unwrap();
    let loopback: SocketAddr = "127.0.0.1:80".parse().unwrap();
    let items = vec![
        conn(
            TransportProtocol::Tcp,
            Some(remote),
            Some(SocketState::Established),
            "chrome.exe",
        ),
        conn(
            TransportProtocol::Tcp,
            Some(loopback),
            Some(SocketState::Listen),
            "svc.exe",
        ),
        conn(TransportProtocol::Udp, Some(remote), None, ""),
        conn(
            TransportProtocol::Tcp,
            Some(remote),
            Some(SocketState::Connecting),
            "sync.exe",
        ),
    ];
    let table = ConnectionTable {
        items,
        truncated: true,
        unknown_owners: 1,
    };
    // 仅已建立 keeps established TCP and all UDP, drops listen/connect.
    let view = sys_view(&table, true, false, "", 0, 12);
    assert_eq!(view.total, 2);
    assert!(view.truncated && view.unknown_owners == 1);
    assert_eq!(view.rows[0].picked.app_term.as_deref(), Some("chrome.exe"));
    assert_eq!(
        view.rows[0].picked.host_term.as_deref(),
        Some("93.184.216.34")
    );
    // 排除回环 removes the loopback listener row.
    let view = sys_view(&table, false, true, "", 0, 12);
    assert_eq!(view.total, 3);
    assert!(view
        .rows
        .iter()
        .all(|row| row.process_label != "svc.exe · PID 77"));
    // Search matches process, address and port text.
    assert_eq!(sys_view(&table, false, false, "chrome", 0, 12).total, 1);
    assert_eq!(sys_view(&table, false, false, "443", 0, 12).total, 3);
    assert_eq!(sys_view(&table, false, false, "nomatch", 0, 12).total, 0);
    // Paging slices the filtered set.
    let view = sys_view(&table, false, false, "", 1, 2);
    assert_eq!(view.total, 4);
    assert_eq!(view.rows.len(), 2);
}

#[test]
fn system_row_cap_counts_before_slicing() {
    let base: SocketAddr = "10.0.0.1:1".parse().unwrap();
    let items = (0..SYS_ROW_LIMIT + 5)
        .map(|i| {
            let mut item = conn(
                TransportProtocol::Tcp,
                Some(SocketAddr::new(base.ip(), base.port() + i as u16)),
                Some(SocketState::Established),
                "app.exe",
            );
            item.pid = i as u32 + 1;
            item
        })
        .collect();
    let table = ConnectionTable {
        items,
        truncated: false,
        unknown_owners: 0,
    };
    let view = sys_view(&table, false, false, "", 0, 12);
    assert_eq!(view.total, SYS_ROW_LIMIT);
    assert!(view.capped);
    assert_eq!(view.rows.len(), 12);
    // The cap bounds materialization even when paging deep.
    let deep = sys_view(&table, false, false, "", SYS_ROW_LIMIT - 1, 12);
    assert_eq!(deep.rows.len(), 1);
}

#[test]
fn picked_seed_is_a_block_draft_with_row_conditions() {
    let rows = recent_rows(&[record(1, "example.com", None, 443)], "");
    let seed = rows[0].picked.seed();
    assert_eq!(seed.name, "chrome.exe · example.com:443");
    assert_eq!(seed.apps, "chrome.exe");
    assert_eq!(seed.hosts, "example.com");
    assert_eq!(seed.ports, "443");
    assert_eq!(seed.protocol, TransportProtocol::Tcp);
    assert!(matches!(seed.action, RuleAction::Block));
    // Names cap at a readable length.
    let long = "a".repeat(200);
    let mut row = record(2, &long, None, 1);
    row.process_name = long.clone();
    let rows = recent_rows(&[row], "");
    assert!(rows[0].picked.seed_name.chars().count() <= 80);
    assert!(rows[0].picked.seed_name.ends_with('…'));
}
