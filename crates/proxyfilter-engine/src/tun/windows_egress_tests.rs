use super::{covers_probe, discover_live_default, select_best_egress, EgressCandidate};
use crate::tun::device::OutboundGuard;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use windows::Win32::Networking::WinSock::AF_INET;

#[test]
fn select_best_egress_prefers_lowest_cost_then_hardware_nic() {
    assert_eq!(select_best_egress(&[]), None);
    let virtual_fast = EgressCandidate {
        if_index: 10,
        luid: 100,
        prefix_len: 0,
        cost: 2,
        is_hardware: false,
        source: IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2)),
        next_hop: Some(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1))),
        mtu: Some(1500),
    };
    let wifi = EgressCandidate {
        if_index: 22,
        luid: 220,
        prefix_len: 0,
        cost: 2,
        is_hardware: true,
        source: IpAddr::V4(Ipv4Addr::new(172, 25, 233, 207)),
        next_hop: Some(IpAddr::V4(Ipv4Addr::new(172, 25, 233, 65))),
        mtu: Some(1500),
    };
    let ethernet = EgressCandidate {
        if_index: 14,
        luid: 140,
        prefix_len: 0,
        cost: 10,
        is_hardware: true,
        source: IpAddr::V4(Ipv4Addr::new(192, 168, 124, 3)),
        next_hop: Some(IpAddr::V4(Ipv4Addr::new(192, 168, 124, 1))),
        mtu: Some(1500),
    };
    let picked = select_best_egress(&[virtual_fast, ethernet, wifi]).unwrap();
    assert_eq!(picked.if_index, 22);
    assert_eq!(picked.mtu, Some(1500));
    assert_eq!(
        picked.source,
        Some(IpAddr::V4(Ipv4Addr::new(172, 25, 233, 207)))
    );

    let faster_eth = EgressCandidate {
        cost: 1,
        ..ethernet
    };
    let picked = select_best_egress(&[virtual_fast, faster_eth, wifi]).unwrap();
    assert_eq!(picked.if_index, 14);

    // A VPN's two `/1` halves win over a cheaper default route, as they do in
    // Windows itself; leaving by the card instead would go around the VPN.
    let split_vpn = EgressCandidate {
        prefix_len: 1,
        cost: 50,
        ..virtual_fast
    };
    let picked = select_best_egress(&[wifi, split_vpn, ethernet]).unwrap();
    assert_eq!(picked.if_index, 10);
}

#[test]
fn egress_identity_tracks_if_index_luid_source_and_next_hop() {
    let base = super::PhysicalEgress {
        if_index: 7,
        luid: 700,
        source: Some(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 2))),
        next_hop: Some(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1))),
        mtu: Some(1500),
    };
    let s0 = super::EgressSnapshot { v4: base, v6: None };
    let same_but_mtu = super::EgressSnapshot {
        v4: super::PhysicalEgress {
            mtu: Some(1492),
            ..base
        },
        v6: None,
    };
    assert_eq!(
        super::egress_identity(s0),
        super::egress_identity(same_but_mtu)
    );
    let new_gw = super::EgressSnapshot {
        v4: super::PhysicalEgress {
            next_hop: Some(IpAddr::V4(Ipv4Addr::new(192, 168, 2, 1))),
            ..base
        },
        v6: None,
    };
    assert_ne!(super::egress_identity(s0), super::egress_identity(new_gw));
    let new_src = super::EgressSnapshot {
        v4: super::PhysicalEgress {
            source: Some(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 9))),
            ..base
        },
        v6: None,
    };
    assert_ne!(super::egress_identity(s0), super::egress_identity(new_src));
}

#[test]
fn fallback_egress_keeps_previous_source_during_dhcp_gap() {
    let prev = super::PhysicalEgress {
        if_index: 14,
        luid: 140,
        source: Some(IpAddr::V4(Ipv4Addr::new(192, 168, 124, 3))),
        next_hop: Some(IpAddr::V4(Ipv4Addr::new(192, 168, 124, 1))),
        mtu: Some(1500),
    };
    assert_eq!(super::fallback_egress(prev, None), prev);
    let renewed = IpAddr::V4(Ipv4Addr::new(192, 168, 10, 11));
    assert_eq!(
        super::fallback_egress(prev, Some(renewed)).source,
        Some(renewed)
    );
}

#[test]
fn only_default_and_split_default_routes_that_hold_the_probe_count() {
    let probe = IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8));
    let low = IpAddr::V4(Ipv4Addr::UNSPECIFIED);
    let high = IpAddr::V4(Ipv4Addr::new(128, 0, 0, 0));
    assert!(covers_probe(low, 0, probe));
    assert!(covers_probe(low, 1, probe));
    assert!(!covers_probe(high, 1, probe));
    assert!(!covers_probe(
        IpAddr::V4(Ipv4Addr::new(8, 0, 0, 0)),
        8,
        probe
    ));

    let probe6 = IpAddr::V6(Ipv6Addr::new(0x2001, 0x4860, 0x4860, 0, 0, 0, 0, 0x8888));
    assert!(covers_probe(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 1, probe6));
    assert!(!covers_probe(
        IpAddr::V6(Ipv6Addr::new(0x8000, 0, 0, 0, 0, 0, 0, 0)),
        1,
        probe6
    ));
}

#[tokio::test]
async fn protect_binds_unbound_tcp_socket_and_allows_bound_udp_and_loopback() {
    let Some(live) = discover_live_default(AF_INET, 0, 0) else {
        return;
    };
    let expected_src = live
        .source
        .expect("live default egress must carry a source IP");
    assert!(!expected_src.is_unspecified());
    assert!(!expected_src.is_loopback());

    let guard = OutboundGuard::WindowsUnicastIf {
        v4: live.if_index,
        v6: None,
    };

    let tcp = tokio::net::TcpSocket::new_v4().unwrap();
    guard
        .protect(&tcp, SocketAddr::from(([1, 1, 1, 1], 443)))
        .expect("protect must pin and bind unbound TCP socket");
    let bound = tcp
        .local_addr()
        .expect("unbound TCP socket must be bound to physical source IP after protect");
    assert_eq!(bound.ip(), expected_src);

    let udp = tokio::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .await
        .unwrap();
    guard
        .protect(&udp, SocketAddr::from(([1, 1, 1, 1], 53)))
        .expect("already bound UDP socket must succeed without WSAEINVAL");

    let tcp_loopback = tokio::net::TcpSocket::new_v4().unwrap();
    guard
        .protect(
            &tcp_loopback,
            SocketAddr::from((Ipv4Addr::LOCALHOST, 10808)),
        )
        .expect("loopback target must skip interface pinning and binding");
    assert!(tcp_loopback.local_addr().is_err());

    let zero_v4 = OutboundGuard::WindowsUnicastIf { v4: 0, v6: None };
    assert_eq!(
        zero_v4
            .protect(&tcp_loopback, SocketAddr::from(([1, 1, 1, 1], 443)))
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::InvalidInput
    );
    let zero_v6 = OutboundGuard::WindowsUnicastIf {
        v4: live.if_index,
        v6: Some(0),
    };
    assert_eq!(
        zero_v6
            .protect(
                &udp,
                SocketAddr::from((
                    Ipv6Addr::new(0x2001, 0x4860, 0x4860, 0, 0, 0, 0, 0x8888),
                    53
                ))
            )
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::InvalidInput
    );
}
