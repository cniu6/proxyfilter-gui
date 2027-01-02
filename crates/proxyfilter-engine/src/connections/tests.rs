//! Synthetic buffers cover parsing; the live check only uses loopback sockets.
use super::{
    finish, list_system_connections, macos_state, SocketState, SystemConnection, MAX_CONNECTIONS,
};
use proxyfilter_core::TransportProtocol;
use std::net::SocketAddr;

fn item(
    protocol: TransportProtocol,
    local: SocketAddr,
    remote: Option<SocketAddr>,
    state: Option<SocketState>,
    pid: u32,
    process: &str,
) -> SystemConnection {
    SystemConnection {
        protocol,
        local,
        remote,
        state,
        pid,
        process: process.into(),
    }
}

#[test]
fn finish_orders_established_then_connecting_udp_then_listeners() {
    let listen = "127.0.0.1:80".parse().unwrap();
    let udp = "127.0.0.1:53".parse().unwrap();
    let est = "127.0.0.1:40000".parse().unwrap();
    let syn = "127.0.0.1:40001".parse().unwrap();
    let table = finish(vec![
        item(
            TransportProtocol::Tcp,
            listen,
            None,
            Some(SocketState::Listen),
            1,
            "z.exe",
        ),
        item(TransportProtocol::Udp, udp, None, None, 2, "a.exe"),
        item(
            TransportProtocol::Tcp,
            syn,
            None,
            Some(SocketState::Connecting),
            3,
            "m.exe",
        ),
        item(
            TransportProtocol::Tcp,
            est,
            None,
            Some(SocketState::Established),
            4,
            "b.exe",
        ),
        item(
            TransportProtocol::Tcp,
            est,
            None,
            Some(SocketState::Closing),
            5,
            "c.exe",
        ),
    ]);
    let states: Vec<_> = table
        .items
        .iter()
        .map(|c| (c.protocol, c.state, c.pid))
        .collect();
    // Connecting and closing share a rank; process name orders them ("c" < "m").
    assert_eq!(
        states,
        [
            (TransportProtocol::Tcp, Some(SocketState::Established), 4),
            (TransportProtocol::Tcp, Some(SocketState::Closing), 5),
            (TransportProtocol::Tcp, Some(SocketState::Connecting), 3),
            (TransportProtocol::Udp, None, 2),
            (TransportProtocol::Tcp, Some(SocketState::Listen), 1),
        ]
    );
    assert!(!table.truncated);
    assert_eq!(table.unknown_owners, 0);
}

#[test]
fn finish_truncates_after_sorting_and_counts_unknown_owners() {
    let local: SocketAddr = "127.0.0.1:1".parse().unwrap();
    let mut items = Vec::with_capacity(MAX_CONNECTIONS + 2);
    for i in 0..MAX_CONNECTIONS + 2 {
        items.push(item(
            TransportProtocol::Tcp,
            local,
            None,
            Some(if i % 2 == 0 {
                SocketState::Established
            } else {
                SocketState::Listen
            }),
            i as u32,
            if i % 3 == 0 { "" } else { "app.exe" },
        ));
    }
    let table = finish(items);
    assert!(table.truncated);
    assert_eq!(table.items.len(), MAX_CONNECTIONS);
    // Sorting ran before truncation: established rows lead, listeners trail.
    assert_eq!(table.items[0].state, Some(SocketState::Established));
    assert_eq!(
        table.items[MAX_CONNECTIONS - 1].state,
        Some(SocketState::Listen)
    );
    assert!(table.unknown_owners > 0);
}

#[cfg(windows)]
mod kernel {
    use super::super::windows_table::{tcp_rows, tcp_state, udp_rows};
    use super::*;
    use std::mem::size_of;
    use std::net::{Ipv4Addr, Ipv6Addr, SocketAddrV4, SocketAddrV6};
    use windows::Win32::NetworkManagement::IpHelper::*;
    use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};

    fn row_words<T>(row: &T) -> Vec<u32> {
        let bytes =
            unsafe { std::slice::from_raw_parts(row as *const T as *const u8, size_of::<T>()) };
        assert_eq!(bytes.len() % size_of::<u32>(), 0);
        let (words, _) = bytes.as_chunks::<{ size_of::<u32>() }>();
        words.iter().map(|w| u32::from_ne_bytes(*w)).collect()
    }

    fn table<T>(rows: &[T]) -> Vec<u32> {
        let mut out = vec![rows.len() as u32];
        for row in rows {
            out.extend(row_words(row));
        }
        out
    }

    fn v4(addr: Ipv4Addr) -> u32 {
        u32::from_ne_bytes(addr.octets())
    }

    fn port(raw: u16) -> u32 {
        u32::from(raw.to_be())
    }

    #[test]
    fn tcp_v4_rows_decode_addresses_ports_states_and_pids() {
        let rows = [
            MIB_TCPROW_OWNER_PID {
                dwState: MIB_TCP_STATE_ESTAB.0 as u32,
                dwLocalAddr: v4(Ipv4Addr::LOCALHOST),
                dwLocalPort: port(40000),
                dwRemoteAddr: v4(Ipv4Addr::new(93, 184, 216, 34)),
                dwRemotePort: port(443),
                dwOwningPid: 777,
            },
            MIB_TCPROW_OWNER_PID {
                dwState: MIB_TCP_STATE_LISTEN.0 as u32,
                dwLocalAddr: v4(Ipv4Addr::UNSPECIFIED),
                dwLocalPort: port(8080),
                dwRemoteAddr: 0,
                dwRemotePort: 0,
                dwOwningPid: 778,
            },
        ];
        let parsed = tcp_rows(&table(&rows), u32::from(AF_INET.0));
        assert_eq!(parsed.len(), 2);
        let first = &parsed[0];
        assert_eq!(first.protocol, TransportProtocol::Tcp);
        assert_eq!(
            first.local,
            SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 40000))
        );
        assert_eq!(
            first.remote,
            Some(SocketAddr::V4(SocketAddrV4::new(
                Ipv4Addr::new(93, 184, 216, 34),
                443
            )))
        );
        assert_eq!(first.state, Some(SocketState::Established));
        assert_eq!(first.pid, 777);
        // A listener reports no remote peer even though the row carries zeros.
        let listen = &parsed[1];
        assert_eq!(listen.state, Some(SocketState::Listen));
        assert_eq!(listen.remote, None);
    }

    #[test]
    fn tcp_v6_rows_ignore_scope_ids() {
        let row = MIB_TCP6ROW_OWNER_PID {
            ucLocalAddr: Ipv6Addr::LOCALHOST.octets(),
            dwLocalScopeId: 0,
            dwLocalPort: port(5000),
            ucRemoteAddr: Ipv6Addr::LOCALHOST.octets(),
            dwRemoteScopeId: 9,
            dwRemotePort: port(5001),
            dwState: MIB_TCP_STATE_ESTAB.0 as u32,
            dwOwningPid: 55,
        };
        let parsed = tcp_rows(&table(&[row]), u32::from(AF_INET6.0));
        assert_eq!(parsed.len(), 1);
        let row = &parsed[0];
        assert_eq!(
            row.local,
            SocketAddr::V6(SocketAddrV6::new(Ipv6Addr::LOCALHOST, 5000, 0, 0))
        );
        assert_eq!(
            row.remote,
            Some(SocketAddr::V6(SocketAddrV6::new(
                Ipv6Addr::LOCALHOST,
                5001,
                0,
                0
            )))
        );
        assert_eq!(row.pid, 55);
    }

    #[test]
    fn udp_rows_have_no_remote_or_state() {
        let v4 = MIB_UDPROW_OWNER_PID {
            dwLocalAddr: v4(Ipv4Addr::LOCALHOST),
            dwLocalPort: port(5353),
            dwOwningPid: 66,
        };
        let parsed = udp_rows(&table(&[v4]), u32::from(AF_INET.0));
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].protocol, TransportProtocol::Udp);
        assert_eq!(parsed[0].remote, None);
        assert_eq!(parsed[0].state, None);
        assert_eq!(parsed[0].pid, 66);
        let v6 = MIB_UDP6ROW_OWNER_PID {
            ucLocalAddr: Ipv6Addr::LOCALHOST.octets(),
            dwLocalScopeId: 3,
            dwLocalPort: port(5353),
            dwOwningPid: 67,
        };
        let parsed = udp_rows(&table(&[v6]), u32::from(AF_INET6.0));
        assert_eq!(parsed.len(), 1);
        assert_eq!(
            parsed[0].local,
            SocketAddr::V6(SocketAddrV6::new(Ipv6Addr::LOCALHOST, 5353, 0, 0))
        );
        assert_eq!(parsed[0].remote, None);
        assert_eq!(parsed[0].state, None);
    }

    #[test]
    fn state_mapping_covers_every_tcp_state() {
        use SocketState::*;
        let cases = [
            (MIB_TCP_STATE_ESTAB.0 as u32, Established),
            (MIB_TCP_STATE_LISTEN.0 as u32, Listen),
            (MIB_TCP_STATE_SYN_SENT.0 as u32, Connecting),
            (MIB_TCP_STATE_SYN_RCVD.0 as u32, Connecting),
            (MIB_TCP_STATE_FIN_WAIT1.0 as u32, Closing),
            (MIB_TCP_STATE_FIN_WAIT2.0 as u32, Closing),
            (MIB_TCP_STATE_CLOSE_WAIT.0 as u32, Closing),
            (MIB_TCP_STATE_CLOSING.0 as u32, Closing),
            (MIB_TCP_STATE_LAST_ACK.0 as u32, Closing),
            (MIB_TCP_STATE_TIME_WAIT.0 as u32, Closing),
            (MIB_TCP_STATE_CLOSED.0 as u32, Other),
            (MIB_TCP_STATE_DELETE_TCB.0 as u32, Other),
        ];
        for (raw, expected) in cases {
            assert_eq!(tcp_state(raw), expected, "state {raw}");
        }
    }

    #[test]
    fn truncated_or_mismatched_buffers_yield_empty_not_oob() {
        let family = u32::from(AF_INET.0);
        // Declared count far beyond the buffer must not read past the end.
        assert!(tcp_rows(&[u32::MAX], family).is_empty());
        assert!(tcp_rows(&[], family).is_empty());
        // One row present, count claims five.
        let row = MIB_TCPROW_OWNER_PID {
            dwState: MIB_TCP_STATE_ESTAB.0 as u32,
            dwLocalAddr: v4(Ipv4Addr::LOCALHOST),
            dwLocalPort: port(1),
            dwRemoteAddr: 0,
            dwRemotePort: 0,
            dwOwningPid: 1,
        };
        let mut words = table(&[row]);
        words[0] = 5;
        assert!(tcp_rows(&words, family).is_empty());
        assert!(udp_rows(&[u32::MAX], family).is_empty());
    }

    #[test]
    fn ipv6_table_failure_degrades_to_empty_while_ipv4_failure_aborts() {
        use super::super::windows_table::collect;
        let inet = u32::from(AF_INET.0);
        let inet6 = u32::from(AF_INET6.0);
        // Every table readable: empty word vectors parse to zero rows.
        let all_ok = |_: u32, _: bool| Some(vec![0]);
        assert!(collect(all_ok).unwrap().is_empty());
        // IPv6 down (e.g. disabled stack): snapshot still succeeds.
        let v6_down = |family: u32, _: bool| (family == inet).then(|| vec![0]);
        assert!(collect(v6_down).unwrap().is_empty());
        // Any IPv4 failure — TCP or UDP — aborts the whole snapshot.
        let v4_down = |family: u32, _: bool| (family == inet6).then(|| vec![0]);
        assert!(collect(v4_down).is_err());
        let udp4_down =
            |family: u32, udp: bool| (family == inet && !udp || family == inet6).then(|| vec![0]);
        assert!(collect(udp4_down).is_err());
    }

    #[test]
    fn live_loopback_rows_carry_pid_and_basename_only() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr: SocketAddr = listener.local_addr().unwrap();
        let _client = std::net::TcpStream::connect(addr).unwrap();
        let (_accepted, _) = listener.accept().unwrap();
        let udp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let udp_addr = udp.local_addr().unwrap();
        let snapshot = list_system_connections().unwrap();
        let pid = std::process::id();
        let exe = std::env::current_exe().unwrap();
        let name = exe.file_name().unwrap().to_str().unwrap();
        assert!(!name.contains(['\\', '/']));
        assert!(snapshot.items.iter().any(|c| {
            c.pid == pid
                && c.state == Some(SocketState::Established)
                && c.remote == Some(addr)
                && c.process == name
        }));
        assert!(snapshot.items.iter().any(|c| {
            c.pid == pid
                && c.state == Some(SocketState::Listen)
                && c.local == addr
                && c.remote.is_none()
        }));
        assert!(snapshot.items.iter().any(|c| {
            c.pid == pid
                && c.protocol == TransportProtocol::Udp
                && c.local == udp_addr
                && c.remote.is_none()
                && c.state.is_none()
                && c.process == name
        }));
        // No row may leak a full image path.
        assert!(snapshot
            .items
            .iter()
            .all(|c| !c.process.contains(['\\', '/'])));
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn unix_live_rows_carry_pid_and_basename_only() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
    let client = std::net::TcpStream::connect(addr).unwrap();
    let (_accepted, _) = listener.accept().unwrap();
    let udp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let udp_addr = udp.local_addr().unwrap();
    let snapshot = list_system_connections().unwrap();
    let pid = std::process::id();
    let exe = std::env::current_exe().unwrap();
    let name = exe.file_name().unwrap().to_str().unwrap();
    let mine = |c: &&SystemConnection| c.pid == pid && c.process == name;
    assert!(snapshot.items.iter().filter(mine).any(|c| {
        c.state == Some(SocketState::Established)
            && c.local == client.local_addr().unwrap()
            && c.remote == Some(addr)
    }));
    assert!(snapshot.items.iter().filter(mine).any(|c| {
        c.state == Some(SocketState::Listen) && c.local == addr && c.remote.is_none()
    }));
    assert!(snapshot.items.iter().filter(mine).any(|c| {
        c.protocol == TransportProtocol::Udp
            && c.local == udp_addr
            && c.remote.is_none()
            && c.state.is_none()
    }));
    assert!(snapshot
        .items
        .iter()
        .all(|c| !c.process.contains(['\\', '/'])));
}

#[test]
fn macos_tcp_states_collapse_like_other_platforms() {
    assert_eq!(macos_state(1), SocketState::Listen);
    assert_eq!(macos_state(2), SocketState::Connecting);
    assert_eq!(macos_state(4), SocketState::Established);
    assert_eq!(macos_state(10), SocketState::Closing);
    assert_eq!(macos_state(0), SocketState::Other);
}

#[test]
fn listener_matches_endpoint_respects_address_family_boundaries() {
    use super::listener_matches_endpoint;
    let v4_any: SocketAddr = "0.0.0.0:1080".parse().unwrap();
    let v6_any: SocketAddr = "[::]:1080".parse().unwrap();
    let v6_lo: SocketAddr = "[::1]:1080".parse().unwrap();
    let v4_lo: SocketAddr = "127.0.0.1:1080".parse().unwrap();

    // An IPv4 0.0.0.0 listener cannot accept IPv6 traffic destined for ::1.
    assert!(!listener_matches_endpoint(
        v4_any,
        &[(Some("::1".parse().unwrap()), 1080)]
    ));
    // An IPv6-only loopback [::1] listener cannot accept IPv4 traffic for 0.0.0.0 or 127.0.0.1.
    assert!(!listener_matches_endpoint(
        v6_lo,
        &[(Some("0.0.0.0".parse().unwrap()), 1080)]
    ));
    assert!(!listener_matches_endpoint(
        v6_lo,
        &[(Some("127.0.0.1".parse().unwrap()), 1080)]
    ));
    // Dual-stack [::] listener CAN accept both IPv4 and IPv6 endpoints on the port.
    assert!(listener_matches_endpoint(
        v6_any,
        &[(Some("127.0.0.1".parse().unwrap()), 1080)]
    ));
    assert!(listener_matches_endpoint(
        v6_any,
        &[(Some("::1".parse().unwrap()), 1080)]
    ));
    // Same-family wildcard and loopback matches remain intact.
    assert!(listener_matches_endpoint(
        v4_any,
        &[(Some("127.0.0.1".parse().unwrap()), 1080)]
    ));
    assert!(listener_matches_endpoint(v4_lo, &[(None, 1080)]));
    assert!(listener_matches_endpoint(v6_lo, &[(None, 1080)]));
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
#[test]
fn unsupported_platform_reports_chinese_error() {
    let error = list_system_connections().unwrap_err();
    assert!(format!("{error:#}").contains("本平台尚未实现系统连接枚举"));
}

#[test]
fn owned_sockets_name_this_process_for_its_listener_and_udp_socket() {
    if !cfg!(any(windows, target_os = "linux", target_os = "macos")) {
        return;
    }
    let tcp = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let udp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let me = std::process::id();
    let sockets = super::owned_sockets().expect("a readable socket table");
    assert!(sockets
        .iter()
        .any(|s| s.listening && s.pid == me && s.local == tcp.local_addr().unwrap()));
    assert!(sockets
        .iter()
        .any(|s| !s.listening && s.pid == me && s.local == udp.local_addr().unwrap()));
}
