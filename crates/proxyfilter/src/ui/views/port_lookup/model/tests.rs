//! Tests for the structured row identity, filtering and stable sorting.
use super::{live_selection, sorted, RowId, SortColumn};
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
fn one_search_matches_exact_numbers_endpoints_ranges_and_combined_terms() {
    let socket = item(
        TransportProtocol::Tcp,
        "127.0.0.1:1443",
        Some("[::1]:8080"),
        Some(SocketState::Established),
        443,
        "Web-Browser.exe",
    );
    let matches = |text: &str, endpoint| {
        super::Search::parse(text)
            .unwrap()
            .matches(&socket, endpoint)
    };
    let local = socket.local;
    let remote = socket.remote.unwrap();
    for term in [
        "",
        "443",
        "PID:443",
        "1443",
        "1440-1443",
        "127.0.0.0/8",
        "127.0.0.1:1443",
        "tcp browser PID:443",
        "web-browser.EXE",
        "established",
    ] {
        assert!(matches(term, local), "{term}");
    }
    for term in [
        "44",
        ":443",
        "PID:1443",
        "1444-2000",
        "udp",
        "browser listen",
        "127.0.0.1 :8080",
        "[::1]:8080",
    ] {
        assert!(!matches(term, local), "{term}");
    }
    assert!(matches("[::1]:8080", remote));
    assert!(matches("::1/128 :8080", remote));
    assert!(!matches("127.0.0.1 :8080", remote));
}

#[test]
fn malformed_structured_search_cannot_silently_match_everything() {
    for term in [
        "PID:",
        "pid:x",
        "4294967296",
        ":0",
        ":65536",
        "80-1",
        "1-65536",
        "127.0.0.0/33",
    ] {
        assert!(super::Search::parse(term).is_err(), "{term}");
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
    let before_rows = sorted(
        before.iter().map(super::Row::new).collect(),
        SortColumn::Local,
        false,
    );
    let after_rows = sorted(
        after.iter().map(super::Row::new).collect(),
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
    let search = super::Search::parse("browser").unwrap();
    let visible_rows: Vec<_> = rows
        .iter()
        .filter(|item| search.matches(item, item.local))
        .map(super::Row::new)
        .collect();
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
        let view = sorted(
            rows.iter().map(super::Row::new).collect(),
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
    let ascending = sorted(
        rows.iter().map(super::Row::new).collect(),
        SortColumn::Pid,
        false,
    );
    assert_eq!(ascending[0].id.pid, 9);
    let descending = sorted(
        rows.iter().map(super::Row::new).collect(),
        SortColumn::Pid,
        true,
    );
    assert_eq!(descending[0].id.pid, 100);
}
