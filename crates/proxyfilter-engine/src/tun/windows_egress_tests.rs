use super::{discover_live_default, select_best_egress, EgressCandidate};
use crate::tun::device::OutboundGuard;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use windows::Win32::Networking::WinSock::AF_INET;

#[test]
fn select_best_egress_prefers_hardware_nic_over_virtual_then_lowest_cost() {
    assert_eq!(select_best_egress(&[]), None);
    let virtual_fast = EgressCandidate {
        if_index: 10,
        luid: 100,
        cost: 1,
        is_hardware: false,
        source: IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2)),
        next_hop: Some(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1))),
        mtu: Some(1400),
    };
    let virtual_slow = EgressCandidate {
        if_index: 11,
        luid: 110,
        cost: 5,
        is_hardware: false,
        source: IpAddr::V4(Ipv4Addr::new(10, 1, 0, 2)),
        next_hop: Some(IpAddr::V4(Ipv4Addr::new(10, 1, 0, 1))),
        mtu: Some(1500),
    };
    let wifi = EgressCandidate {
        if_index: 22,
        luid: 220,
        cost: 25,
        is_hardware: true,
        source: IpAddr::V4(Ipv4Addr::new(172, 25, 233, 207)),
        next_hop: Some(IpAddr::V4(Ipv4Addr::new(172, 25, 233, 65))),
        mtu: Some(1492),
    };
    let ethernet = EgressCandidate {
        if_index: 14,
        luid: 140,
        cost: 10,
        is_hardware: true,
        source: IpAddr::V4(Ipv4Addr::new(192, 168, 124, 3)),
        next_hop: Some(IpAddr::V4(Ipv4Addr::new(192, 168, 124, 1))),
        mtu: Some(1500),
    };
    // Hardware NIC always beats a lower-metric Hyper-V/WSL/Docker/VPN virtual NIC.
    let picked = select_best_egress(&[virtual_fast, ethernet, wifi]).unwrap();
    assert_eq!(picked.if_index, 14);
    assert_eq!(
        picked.source,
        Some(IpAddr::V4(Ipv4Addr::new(192, 168, 124, 3)))
    );
    assert_eq!(picked.mtu, Some(1500));

    // Among hardware NICs, lowest cost wins.
    let faster_wifi = EgressCandidate { cost: 2, ..wifi };
    let picked = select_best_egress(&[virtual_fast, ethernet, faster_wifi]).unwrap();
    assert_eq!(picked.if_index, 22);
    assert_eq!(picked.mtu, Some(1492));

    // Virtual default routes are used only when no hardware default route exists.
    let picked = select_best_egress(&[virtual_slow, virtual_fast]).unwrap();
    assert_eq!(picked.if_index, 10);
    assert_eq!(picked.mtu, Some(1400));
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
