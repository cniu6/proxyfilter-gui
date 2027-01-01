use super::*;
use std::net::IpAddr;

fn query(id: u16, name: &[u8], qtype: u16) -> Vec<u8> {
    let mut packet = vec![0, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    packet[..2].copy_from_slice(&id.to_be_bytes());
    packet.extend_from_slice(name);
    packet.extend_from_slice(&qtype.to_be_bytes());
    packet.extend_from_slice(&1u16.to_be_bytes());
    packet
}

#[test]
fn same_question_ignores_id_case_route_and_edns_but_keeps_type_and_class() {
    let guard = LoopGuard::new();
    let mut cfg = AdvancedProtectionConfig::default();
    cfg.loop_detection.burst_max_conns_per_target = 2;
    cfg.loop_detection.infinite_connection_loop_detection = false;
    let name = b"\x03www\x07example\x03org\0";
    let uppercase = b"\x03WWW\x07eXample\x03ORG\0";
    let mut second = query(2, uppercase, 1);
    second[11] = 1;
    second.extend_from_slice(&[0, 0, 41, 4, 208, 0, 0, 0, 0, 0, 0]);
    assert_eq!(guard.check_dns_query(&query(1, name, 1), true, &cfg), None);
    assert_eq!(guard.check_dns_query(&second, false, &cfg), None);
    assert_eq!(
        guard.check_dns_query(&query(3, name, 1), true, &cfg),
        Some("dns-question-loop")
    );
    assert_eq!(guard.check_dns_query(&query(4, name, 28), true, &cfg), None);
    assert_eq!(
        guard.check_dns_query(&query(5, b"\x03www\x07example\x03net\0", 1), true, &cfg),
        None
    );
    let mut different_class = query(6, name, 1);
    *different_class.last_mut().unwrap() = 3;
    assert_eq!(guard.check_dns_query(&different_class, true, &cfg), None);
    assert_eq!(guard.diagnostics().dns_loops, 1);
    cfg.loop_detection.infinite_dns_loop_detection = false;
    assert_eq!(guard.check_dns_query(&query(7, name, 1), true, &cfg), None);
}

#[test]
fn type_filter_is_proxy_only_and_independent_of_recursion() {
    let guard = LoopGuard::new();
    let mut cfg = AdvancedProtectionConfig {
        block_non_a_aaaa_dns_over_proxy: true,
        ..Default::default()
    };
    cfg.loop_detection.infinite_dns_loop_detection = false;
    for qtype in [1, 28] {
        assert_eq!(
            guard.check_dns_query(&query(1, b"\0", qtype), true, &cfg),
            None
        );
    }
    for qtype in [16, 33, 64, 65, 255] {
        let packet = query(1, b"\0", qtype);
        assert_eq!(
            guard.check_dns_query(&packet, true, &cfg),
            Some("dns-type-blocked")
        );
        assert_eq!(guard.check_dns_query(&packet, false, &cfg), None);
    }
    cfg.block_non_a_aaaa_dns_over_proxy = false;
    assert_eq!(
        guard.check_dns_query(&query(1, b"\0", 65), true, &cfg),
        None
    );
    assert_eq!(guard.diagnostics().dns_type_blocks, 5);
    assert_eq!(guard.diagnostics().dns_loops, 0);
}

#[test]
fn reject_malformed_or_ambiguous_questions_before_forwarding() {
    let guard = LoopGuard::new();
    let cfg = AdvancedProtectionConfig::default();
    let reject = |packet: &[u8]| {
        assert_eq!(
            guard.check_dns_query(packet, true, &cfg),
            Some("invalid-dns-question")
        );
    };
    let packet = query(0, b"\x03abc\0", 1);
    for n in 0..packet.len() {
        reject(&packet[..n]);
    }
    for (idx, value) in [
        (2, 0x80),
        (2, 8),
        (5, 0),
        (5, 2),
        (12, 0x40),
        (12, 0xc0),
        (20, 0),
    ] {
        let mut invalid = packet.clone();
        invalid[idx] = value;
        reject(&invalid);
    }
    reject(&query(0, b"\xc0\x0c", 1));
    reject(&query(0, b"\0", 0));
    let mut name = vec![63u8; 256];
    name.push(0);
    reject(&query(0, &name, 1));
    name[192] = 61;
    name[254] = 0;
    assert_eq!(
        guard.check_dns_query(&query(1, &name[..255], 1), true, &cfg),
        None
    );
    assert_eq!(guard.diagnostics().malformed_dns, packet.len() as u64 + 10);
    assert_eq!(guard.diagnostics().dns_loops, 0);
}

#[test]
fn self_and_upstream_checks_survive_disabled_burst_detection() {
    let guard = LoopGuard::new();
    let cfg = LoopDetectionConfig {
        infinite_connection_loop_detection: false,
        ..Default::default()
    };
    for host in [
        "127.0.0.1",
        "127.0.0.2",
        "::1",
        "[::1]",
        "::ffff:127.0.0.1",
        "LOCALHOST.",
        "0.0.0.0",
        "::",
    ] {
        assert_eq!(
            guard.check_connection_loop(host, 7890, "localhost:7890", &cfg),
            Some("self-listen-port-loop")
        );
        assert_eq!(
            guard.check_listener_loop(host, 7890, "[::1]:7890".parse().unwrap()),
            Some("self-listen-port-loop")
        );
        assert_eq!(
            guard.check_upstream_loop(host, 7890, "[::ffff:7f00:1]", 7890),
            Some("upstream-socket-loop")
        );
        assert_eq!(guard.check_upstream_loop(host, 53, "127.0.0.1", 7890), None);
    }
    assert_eq!(
        guard.check_upstream_loop("node.example.", 80, "NODE.EXAMPLE", 80),
        Some("upstream-socket-loop")
    );
    assert_eq!(
        guard.check_upstream_loop("[::ffff:192.0.2.1]", 80, "192.0.2.1", 80),
        Some("upstream-socket-loop")
    );
    assert_eq!(
        guard.check_connection_loop("node.example", 7890, "127.0.0.1:7890", &cfg),
        None
    );
    assert_eq!(guard.diagnostics().self_loops, 26);
}

#[test]
fn connection_window_distinguishes_ports_and_is_independent_of_dns() {
    let guard = LoopGuard::new();
    let cfg = LoopDetectionConfig {
        infinite_dns_loop_detection: false,
        burst_max_conns_per_target: 2,
        ..Default::default()
    };
    let check = |host, port| guard.check_connection_loop(host, port, "127.0.0.1:7890", &cfg);
    assert_eq!(check("127.0.0.1", 80), None);
    assert_eq!(check("LOCALHOST.", 80), None);
    assert_eq!(check("[::1]", 80), Some("connection-burst-loop"));
    assert_eq!(check("127.0.0.1", 443), None);
    assert_eq!(check("127.0.0.2", 8080), None);
    assert_eq!(guard.diagnostics().connection_bursts, 1);
}

#[test]
fn connection_window_never_limits_remote_destinations() {
    let guard = LoopGuard::new();
    guard.set_this_host_for_test(&["192.0.2.7".parse().unwrap()]);
    let cfg = LoopDetectionConfig {
        burst_max_conns_per_target: 2,
        ..Default::default()
    };
    let check = |host, port| guard.check_connection_loop(host, port, "127.0.0.1:7890", &cfg);
    // Browsers and downloaders open many parallel connections to one site.
    for _ in 0..500 {
        assert_eq!(check("cdn.example.net", 443), None);
        assert_eq!(check("198.51.100.9", 443), None);
    }
    // An own interface address is this machine, so it can loop.
    assert_eq!(check("192.0.2.7", 9000), None);
    assert_eq!(check("192.0.2.7", 9000), None);
    assert_eq!(check("192.0.2.7", 9000), Some("connection-burst-loop"));
    // A name that resolves to this machine is counted per resolved address.
    let ip = "192.0.2.7".parse().unwrap();
    assert_eq!(guard.check_resolved_burst(ip, 9001, &cfg), None);
    assert_eq!(guard.check_resolved_burst(ip, 9001, &cfg), None);
    assert_eq!(
        guard.check_resolved_burst(ip, 9001, &cfg),
        Some("connection-burst-loop")
    );
    let remote = "198.51.100.9".parse().unwrap();
    for _ in 0..10 {
        assert_eq!(guard.check_resolved_burst(remote, 9001, &cfg), None);
    }
    assert_eq!(guard.diagnostics().connection_bursts, 2);
}

#[test]
fn outbound_observations_match_canonical_directional_tuples_only() {
    let guard = LoopGuard::new();
    let tuple = OutboundFiveTuple {
        proto: TransportProtocol::Tcp,
        local: "127.0.0.1:56789".parse().unwrap(),
        remote: "[::ffff:192.0.2.1]:7890".parse().unwrap(),
    };
    assert!(!guard.is_outbound_socket(tuple));
    guard.register_outbound_socket(tuple);
    assert!(guard.is_outbound_socket(OutboundFiveTuple {
        remote: "192.0.2.1:7890".parse().unwrap(),
        ..tuple
    }));
    assert!(!guard.is_outbound_socket(OutboundFiveTuple {
        proto: TransportProtocol::Udp,
        ..tuple
    }));
    assert!(!guard.is_outbound_socket(OutboundFiveTuple {
        local: tuple.remote,
        remote: tuple.local,
        ..tuple
    }));
}

#[test]
fn wildcard_listener_matches_this_hosts_lan_ip() {
    let guard = LoopGuard::new();
    let lan_ip: IpAddr = "192.168.1.50".parse().unwrap();
    guard.this_host.set_for_test(&[lan_ip]);
    guard.register_listener("0.0.0.0:17890".parse().unwrap());
    assert!(guard.targets_listener("192.168.1.50", 17890));
    assert!(guard.targets_listener("127.0.0.1", 17890));
    assert!(!guard.targets_listener("198.51.100.2", 17890));
    assert!(!guard.targets_listener("192.168.1.50", 17891));
}
