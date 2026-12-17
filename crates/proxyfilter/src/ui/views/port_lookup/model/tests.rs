//! Tests for the structured row identity, filtering and stable sorting.
use super::{live_selection, visible_filtered, RowId, SortColumn};
use crate::i18n::{self, Locale};
use proxyfilter_core::TransportProtocol;
use proxyfilter_engine::{SocketState, SystemConnection};

fn item(
    protocol: TransportProtocol,
    local: &str,
    remote: Option<&str>,
    state: Option<SocketState>,
    pid: u32,
    process: &str,
) -> SystemConnection {
    SystemConnection {
        protocol,
        local: local.parse().unwrap(),
        remote: remote.map(|s| s.parse().unwrap()),
        state,
        pid,
        process: process.into(),
    }
}

#[test]
fn a_refresh_that_inserts_a_row_keeps_the_selected_socket() {
    let selected = item(
        TransportProtocol::Tcp,
        "127.0.0.1:51000",
        Some("192.0.2.1:443"),
        Some(SocketState::Established),
        11,
        "browser.exe",
    );
    let id = RowId::from(&selected);
    let before = [
        item(
            TransportProtocol::Tcp,
            "127.0.0.1:7890",
            None,
            Some(SocketState::Listen),
            10,
            "proxy.exe",
        ),
        selected.clone(),
    ];
    let after = [
        item(
            TransportProtocol::Tcp,
            "127.0.0.1:22",
            None,
            Some(SocketState::Listen),
            9,
            "ssh.exe",
        ),
        before[0].clone(),
        selected,
    ];
    let before_rows = visible_filtered(
        before.iter().map(super::Row::new).collect(),
        "",
        SortColumn::Local,
        false,
    );
    let after_rows = visible_filtered(
        after.iter().map(super::Row::new).collect(),
        "",
        SortColumn::Local,
        false,
    );
    assert_eq!(live_selection(Some(&id), &before_rows), Some(id.clone()));
    assert_eq!(live_selection(Some(&id), &after_rows), Some(id));
}

#[test]
fn filtering_removes_a_socket_that_is_no_longer_visible() {
    let rows = [item(
        TransportProtocol::Tcp,
        "127.0.0.1:7890",
        None,
        Some(SocketState::Listen),
        10,
        "proxy.exe",
    )];
    let id = RowId::from(&rows[0]);
    let visible_rows = visible_filtered(
        rows.iter().map(super::Row::new).collect(),
        "browser",
        SortColumn::Local,
        false,
    );
    assert_eq!(live_selection(Some(&id), &visible_rows), None);
}

#[test]
fn process_labels_and_copy_text_stay_privacy_bounded() {
    let rows = [item(
        TransportProtocol::Tcp,
        "127.0.0.1:1234",
        None,
        Some(SocketState::Listen),
        0,
        "",
    )];
    i18n::with_locale(Locale::En, || {
        let view = visible_filtered(
            rows.iter().map(super::Row::new).collect(),
            "",
            SortColumn::Pid,
            false,
        );
        assert_eq!(view[0].process_label(), "Unknown process");
        let copy = view[0].copy_text();
        assert!(copy.contains("127.0.0.1:1234"));
        assert!(copy.contains("Unknown process"));
        assert_eq!(copy.split('|').count(), 6);
    });
}

#[test]
fn sort_orders_by_pid_numerically_not_lexicographically() {
    let rows = [
        item(
            TransportProtocol::Tcp,
            "127.0.0.1:1",
            None,
            Some(SocketState::Listen),
            9,
            "a",
        ),
        item(
            TransportProtocol::Tcp,
            "127.0.0.1:2",
            None,
            Some(SocketState::Listen),
            100,
            "b",
        ),
    ];
    let ascending = visible_filtered(
        rows.iter().map(super::Row::new).collect(),
        "",
        SortColumn::Pid,
        false,
    );
    assert_eq!(ascending[0].id.pid, 9);
    let descending = visible_filtered(
        rows.iter().map(super::Row::new).collect(),
        "",
        SortColumn::Pid,
        true,
    );
    assert_eq!(descending[0].id.pid, 100);
}
