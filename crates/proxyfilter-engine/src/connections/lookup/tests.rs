//! Behavior tests for the pure, read-only connection lookup filters.
use super::{find, owner_known, role, EndpointQuery, SocketQuery, SocketRole, StateQuery};
use crate::connections::{SocketState, SystemConnection};
use proxyfilter_core::TransportProtocol;
use std::net::IpAddr;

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

fn query() -> SocketQuery {
    SocketQuery {
        tcp: true,
        udp: true,
        ..SocketQuery::default()
    }
}

#[test]
fn remote_address_and_family_require_an_actual_peer() {
    let listener = item(
        TransportProtocol::Tcp,
        "127.0.0.1:7890",
        None,
        Some(SocketState::Listen),
        1,
        "local",
    );
    for remote in [
        EndpointQuery {
            use_remote: true,
            addr: Some("::1".parse().unwrap()),
            ..Default::default()
        },
        EndpointQuery {
            use_remote: true,
            family: super::AddressFamilyQuery::V6,
            ..Default::default()
        },
        EndpointQuery {
            use_remote: true,
            ..Default::default()
        },
    ] {
        assert!(!super::matches(
            &listener,
            &SocketQuery { remote, ..query() }
        ));
    }
    assert!(super::matches(&listener, &query()));
}

#[test]
fn port_query_distinguishes_listener_local_peer_and_udp() {
    let rows = [
        item(
            TransportProtocol::Tcp,
            "127.0.0.1:7890",
            None,
            Some(SocketState::Listen),
            10,
            "proxy.exe",
        ),
        item(
            TransportProtocol::Tcp,
            "127.0.0.1:51000",
            Some("192.0.2.8:443"),
            Some(SocketState::Established),
            11,
            "browser.exe",
        ),
        item(
            TransportProtocol::Udp,
            "[::1]:5353",
            None,
            None,
            12,
            "resolver.exe",
        ),
    ];
    let local = SocketQuery {
        local: EndpointQuery {
            port: Some(7890),
            ..EndpointQuery::default()
        },
        ..query()
    };
    assert_eq!(find(&rows, &local), vec![0usize]);

    let remote = SocketQuery {
        remote: EndpointQuery {
            port: Some(443),
            use_remote: true,
            ..EndpointQuery::default()
        },
        ..query()
    };
    assert_eq!(find(&rows, &remote), vec![1]);

    let udp = SocketQuery {
        udp: true,
        tcp: false,
        ..query()
    };
    assert_eq!(find(&rows, &udp), vec![2]);
    assert_eq!(role(&rows[0]), SocketRole::Listen);
    assert_eq!(role(&rows[1]), SocketRole::Established);
    assert_eq!(role(&rows[2]), SocketRole::Udp);
}

#[test]
fn exact_local_and_remote_addresses_ignore_wildcards_and_canonicalize_v6() {
    let rows = [
        item(
            TransportProtocol::Tcp,
            "0.0.0.0:7890",
            None,
            Some(SocketState::Listen),
            1,
            "wildcard.exe",
        ),
        item(
            TransportProtocol::Tcp,
            "[::ffff:127.0.0.1]:7890",
            None,
            Some(SocketState::Listen),
            2,
            "mapped.exe",
        ),
        item(
            TransportProtocol::Tcp,
            "127.0.0.1:51000",
            Some("[::1]:443"),
            Some(SocketState::Established),
            3,
            "v6.exe",
        ),
    ];
    let local = SocketQuery {
        local: EndpointQuery {
            addr: Some("127.0.0.1".parse::<IpAddr>().unwrap()),
            port: Some(7890),
            ..EndpointQuery::default()
        },
        ..query()
    };
    assert_eq!(
        find(&rows, &local),
        vec![1],
        "wildcard is not an exact host match"
    );

    let remote = SocketQuery {
        remote: EndpointQuery {
            addr: Some("::1".parse().unwrap()),
            port: Some(443),
            use_remote: true,
            ..EndpointQuery::default()
        },
        ..query()
    };
    assert_eq!(find(&rows, &remote), vec![2]);
}

#[test]
fn state_multiselect_and_protocol_never_widen_silently() {
    let rows = [
        item(
            TransportProtocol::Tcp,
            "127.0.0.1:1",
            None,
            Some(SocketState::Listen),
            1,
            "a",
        ),
        item(
            TransportProtocol::Tcp,
            "127.0.0.1:2",
            None,
            Some(SocketState::Established),
            2,
            "b",
        ),
        item(
            TransportProtocol::Tcp,
            "127.0.0.1:3",
            None,
            Some(SocketState::Connecting),
            3,
            "c",
        ),
        item(TransportProtocol::Udp, "127.0.0.1:4", None, None, 4, "d"),
    ];
    assert_eq!(
        find(
            &rows,
            &SocketQuery {
                state: StateQuery::Listen,
                ..query()
            }
        ),
        [0]
    );
    assert_eq!(
        find(
            &rows,
            &SocketQuery {
                state: StateQuery::Established,
                ..query()
            }
        ),
        [1]
    );
    assert_eq!(
        find(
            &rows,
            &SocketQuery {
                state: StateQuery::Active,
                ..query()
            }
        ),
        [2]
    );
    assert_eq!(
        find(
            &rows,
            &SocketQuery {
                state: StateQuery::Udp,
                ..query()
            }
        ),
        [3]
    );
    let tcp_only = SocketQuery {
        tcp: true,
        udp: false,
        ..query()
    };
    assert_eq!(find(&rows, &tcp_only), vec![0, 1, 2]);
    let none = SocketQuery::default();
    assert!(
        find(&rows, &none).is_empty(),
        "no protocol selected matches none"
    );
}

#[test]
fn exact_queries_canonicalize_ipv4_mapped_addresses() {
    let rows = [
        item(
            TransportProtocol::Tcp,
            "[::ffff:127.0.0.1]:8080",
            None,
            Some(SocketState::Listen),
            1,
            "mapped.exe",
        ),
        item(
            TransportProtocol::Tcp,
            "127.0.0.1:8080",
            None,
            Some(SocketState::Listen),
            2,
            "plain.exe",
        ),
        item(
            TransportProtocol::Udp,
            "[::1]:8080",
            None,
            None,
            3,
            "v6.exe",
        ),
    ];
    let ipv4 = SocketQuery {
        local: EndpointQuery {
            addr: Some("127.0.0.1".parse::<IpAddr>().unwrap()),
            port: Some(8080),
            ..EndpointQuery::default()
        },
        ..query()
    };
    assert_eq!(
        find(&rows, &ipv4),
        vec![0, 1],
        "mapped and plain IPv4 are the same host"
    );
    let ipv6 = SocketQuery {
        local: EndpointQuery {
            family: super::AddressFamilyQuery::V6,
            ..EndpointQuery::default()
        },
        ..query()
    };
    assert_eq!(
        find(&rows, &ipv6),
        vec![2],
        "mapped v4 is not a native IPv6 host"
    );
}

#[test]
fn port_range_and_address_family_filter_together() {
    let rows = [
        item(
            TransportProtocol::Tcp,
            "127.0.0.1:79",
            None,
            Some(SocketState::Listen),
            1,
            "a",
        ),
        item(
            TransportProtocol::Tcp,
            "127.0.0.1:80",
            None,
            Some(SocketState::Listen),
            2,
            "b",
        ),
        item(TransportProtocol::Udp, "[::1]:81", None, None, 3, "c"),
        item(TransportProtocol::Udp, "127.0.0.1:82", None, None, 4, "d"),
    ];
    let range = SocketQuery {
        local: EndpointQuery {
            range: super::PortRange {
                first: Some(80),
                last: Some(82),
            },
            ..EndpointQuery::default()
        },
        ..query()
    };
    assert_eq!(find(&rows, &range), vec![1, 2, 3]);
    let v4 = SocketQuery {
        local: EndpointQuery {
            range: super::PortRange {
                first: Some(80),
                last: Some(82),
            },
            family: super::AddressFamilyQuery::V4,
            ..EndpointQuery::default()
        },
        ..query()
    };
    assert_eq!(find(&rows, &v4), vec![1, 3]);
}

#[test]
fn process_and_pid_find_ports_and_preserve_unknown_owners() {
    let rows = [
        item(
            TransportProtocol::Tcp,
            "127.0.0.1:1001",
            None,
            Some(SocketState::Listen),
            42,
            "Proxy.EXE",
        ),
        item(
            TransportProtocol::Tcp,
            "127.0.0.1:1002",
            None,
            Some(SocketState::Listen),
            42,
            "Proxy.EXE",
        ),
        item(
            TransportProtocol::Tcp,
            "127.0.0.1:1003",
            None,
            Some(SocketState::Listen),
            0,
            "",
        ),
        item(
            TransportProtocol::Tcp,
            "127.0.0.1:1004",
            None,
            Some(SocketState::Listen),
            77,
            "",
        ),
    ];
    let by_name = SocketQuery {
        process: Some("proxy.exe".into()),
        ..query()
    };
    assert_eq!(find(&rows, &by_name), vec![0, 1]);
    let by_pid = SocketQuery {
        pid: Some(42),
        ..query()
    };
    assert_eq!(find(&rows, &by_pid), vec![0, 1]);
    let unknown = SocketQuery {
        pid: Some(0),
        ..query()
    };
    assert_eq!(find(&rows, &unknown), vec![2]);
    assert!(!owner_known(&rows[2]));
    assert!(!owner_known(&rows[3]));
    assert!(owner_known(&rows[0]));
}
