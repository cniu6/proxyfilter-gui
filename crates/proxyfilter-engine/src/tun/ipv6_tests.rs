//! Regression tests for opt-in IPv6 TUN data-plane behaviour.
//!
//! Every test uses `MockTunDevice`, a synthetic packet, or a loopback endpoint.
//! None touch host routes, firewall settings, or load drivers.

use super::device::{MockTunDevice, OutboundGuard, TunConfig};
use super::stack::{build_udp_packet, evaluate_flow, parse_ip_packet, TunStack};
use super::upstream;
#[cfg(windows)]
use super::windows_wintun;
use crate::tun::stack::tests_support::{build_ipv6_record, craft_ipv6_tcp_syn, make_test_context};
use proxyfilter_core::{DnsAndLeakConfig, RuleAction, TransportProtocol};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;
use tokio::net::UdpSocket;

#[test]
fn default_config_never_enables_ipv6_or_installs_v6_routes() {
    let cfg = TunConfig::default();
    assert!(!cfg.ipv6_enabled, "old configuration must stay IPv4-only");
    assert!(!super::ipv6_routes_requested(&cfg));
}

#[test]
fn explicit_flag_changes_only_the_ipv6_switch() {
    let cfg = TunConfig::from_engine_params("  mock-v6  ", 1500, vec![], false);
    assert_eq!(cfg.name, "mock-v6");
    assert_eq!(cfg.mtu, 1500);
    assert!(!cfg.ipv6_enabled);
    let cfg = TunConfig {
        ipv6_enabled: true,
        ..cfg
    };
    assert!(super::ipv6_routes_requested(&cfg));
}

#[test]
fn ipv6_opt_in_does_not_change_ipv4_bypass_collection() {
    // The flag only gates native v6 collection; v4 bypasses are collected as
    // before. This is a pure filter so no network or system state is involved.
    let candidates = vec![
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V4(Ipv4Addr::new(203, 0, 113, 9)),
        "2001:db8::1".parse::<IpAddr>().unwrap(),
    ];
    let v4: Vec<_> = candidates
        .iter()
        .copied()
        .filter(|ip| ip.is_ipv4())
        .collect();
    assert_eq!(v4.len(), 2);
    assert_eq!(
        super::filter_bypass_ips(candidates.iter().copied(), false),
        v4
    );
    assert_eq!(
        super::filter_bypass_ips(candidates.iter().copied(), true),
        candidates
    );
}

#[test]
fn parse_ipv6_packets_rejects_truncation_and_maps_endpoints() {
    let src: SocketAddr = "[2001:db8::2]:53000".parse().unwrap();
    let dst: SocketAddr = "[2001:db8::1]:443".parse().unwrap();
    let syn = super::stack::tests_support::build_ipv6_tcp_packet(src, dst, b"", 0x02);
    let parsed = parse_ip_packet(&syn).expect("valid IPv6 TCP SYN");
    assert_eq!(parsed.src, src);
    assert_eq!(parsed.dst, dst);
    assert_eq!(parsed.proto, 6);
    assert_eq!(parsed.tcp_flags & 0x02, 0x02);

    assert!(parse_ip_packet(&syn[..39]).is_none());
    let mut bad_len = syn.clone();
    bad_len[5] = 0xFF;
    assert!(parse_ip_packet(&bad_len).is_none());
}

#[test]
fn ipv6_udp_reply_packets_are_valid_and_families_never_mix() {
    let v6src: SocketAddr = "[2001:db8::2]:40000".parse().unwrap();
    let v6dst: SocketAddr = "[2001:db8::1]:53".parse().unwrap();
    let packet = build_udp_packet(v6src, v6dst, b"v6-payload").unwrap();
    assert_eq!(packet[0] >> 4, 6);
    let parsed = parse_ip_packet(&packet).unwrap();
    assert_eq!(parsed.src, v6src);
    assert_eq!(parsed.dst, v6dst);
    assert_eq!(parsed.payload, b"v6-payload");

    let v4src: SocketAddr = "198.18.0.2:40000".parse().unwrap();
    assert!(build_udp_packet(v6src, v4src, b"mismatch").is_none());
    assert!(build_udp_packet(v4src, v6dst, b"mismatch").is_none());
}

#[tokio::test]
async fn ipv6_syn_is_answered_only_when_the_stack_is_configured_for_ipv6() {
    let ctx_off = make_test_context(RuleAction::Direct, DnsAndLeakConfig::default(), false);
    let mut stack = TunStack::new(&TunConfig::default());
    let mock = MockTunDevice::new(1500);
    let syn = craft_ipv6_tcp_syn(
        "2001:db8::2".parse().unwrap(),
        51_000,
        "2001:db8::1".parse().unwrap(),
        443,
    );
    mock.inject_from_host(syn.clone());
    stack.step(&mock, &ctx_off, &tokio::runtime::Handle::current());
    assert!(
        mock.take_to_host().is_none(),
        "IPv4-only config must not answer an IPv6 SYN"
    );

    let cfg = TunConfig {
        ipv6_enabled: true,
        ..TunConfig::default()
    };
    let ctx_on = make_test_context(RuleAction::Direct, DnsAndLeakConfig::default(), true);
    let mut stack = TunStack::new(&cfg);
    mock.inject_from_host(syn);
    stack.step(&mock, &ctx_on, &tokio::runtime::Handle::current());
    let reply = mock
        .take_to_host()
        .expect("explicit IPv6 opt-in must answer an allowed SYN");
    let parsed = parse_ip_packet(&reply).unwrap();
    assert_eq!(parsed.proto, 6);
    assert_eq!(parsed.dst.ip(), "2001:db8::2".parse::<IpAddr>().unwrap());
    assert_eq!(parsed.tcp_flags & 0x12, 0x12);
    let rec = &ctx_on.telemetry.snapshot(5).recent_connections[0];
    assert!(rec.is_ipv6, "IPv6 flow must be recorded as IPv6");
    assert_eq!(rec.engine_used, crate::EngineMode::Tun);
}

#[tokio::test]
async fn ipv6_udp_flow_relays_to_loopback_v6_echo_server() {
    let Ok(echo) = UdpSocket::bind("[::1]:0").await else {
        return; // IPv6 loopback unavailable; no host changes made.
    };
    let echo_addr = echo.local_addr().unwrap();
    let echo_task = tokio::spawn(async move {
        let mut buf = [0u8; 64];
        let (n, peer) = echo.recv_from(&mut buf).await.unwrap();
        echo.send_to(&buf[..n], peer).await.unwrap();
    });

    let cfg = TunConfig {
        ipv6_enabled: true,
        ..TunConfig::default()
    };
    let mock = MockTunDevice::new(1500);
    let ctx = make_test_context(RuleAction::Direct, DnsAndLeakConfig::default(), true);
    let mut stack = TunStack::new(&cfg);

    let src: SocketAddr = "[2001:db8::2]:41000".parse().unwrap();
    mock.inject_from_host(build_udp_packet(src, echo_addr, b"v6-udp-echo").unwrap());

    let handle = tokio::runtime::Handle::current();
    let mut reply = None;
    for _ in 0..60 {
        stack.step(&mock, &ctx, &handle);
        if let Some(pkt) = mock.take_to_host() {
            reply = Some(pkt);
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    echo_task.await.unwrap();
    let reply = reply.expect("IPv6 UDP reply must be delivered back into the TUN device");
    let parsed = parse_ip_packet(&reply).unwrap();
    assert_eq!(parsed.proto, 17);
    assert_eq!(parsed.src, echo_addr);
    assert_eq!(parsed.dst, src);
    assert_eq!(parsed.payload, b"v6-udp-echo");
}

#[test]
fn ipv6_proxy_target_is_preserved_in_records_and_socks5_udp_header() {
    let target: SocketAddr = "[2001:db8::99]:8443".parse().unwrap();
    let ctx = make_test_context(RuleAction::Direct, DnsAndLeakConfig::default(), true);
    let snapshot = ctx.rules.snapshot();
    let outcome = evaluate_flow(
        &ctx.dns_cfg.load_full(),
        &snapshot,
        &ctx.loop_guard,
        (0, "", ""),
        target,
        TransportProtocol::Tcp,
    );
    assert_eq!(outcome.action, RuleAction::Direct);
    let record = build_ipv6_record(target, &outcome);
    assert!(record.is_ipv6);
    assert_eq!(record.dst_ip, Some(target.ip()));
    assert_eq!(record.dst_port, target.port());

    // SOCKS5 UDP framing already carries ATYP=4 for v6; verify the header
    // emits the real v6 address, never a mapped-v4 placeholder.
    let frame = crate::mixed::udp::wire::header(target);
    let parsed = crate::mixed::udp::wire::Datagram::parse(&frame).unwrap();
    assert_eq!(parsed.target.ip(), Some(target.ip()));
    assert_eq!(parsed.target.port, target.port());
}

#[test]
fn outbound_guard_pins_ipv6_upstreams_without_breaking_ipv4_only_hosts() {
    let guard = OutboundGuard::WindowsUnicastIf { v4: 5, v6: Some(7) };
    assert!(upstream::should_apply_guard(guard, false));
    let v4only = OutboundGuard::WindowsUnicastIf { v4: 5, v6: None };
    assert!(upstream::should_apply_guard(v4only, false));
    // Explicit NIC binding is never overwritten by interface pinning, while
    // Linux fwmark remains orthogonal to SO_BINDTODEVICE.
    assert!(!upstream::should_apply_guard(guard, true));
    assert!(upstream::should_apply_guard(
        OutboundGuard::FwMark(0x1898),
        true
    ));
}

#[test]
fn context_flag_is_part_of_the_engine_snapshot() {
    let ctx = make_test_context(RuleAction::Direct, DnsAndLeakConfig::default(), true);
    assert!(ctx.tun_ipv6);
    let off = make_test_context(RuleAction::Direct, DnsAndLeakConfig::default(), false);
    assert!(!off.tun_ipv6);
}

#[cfg(target_os = "macos")]
#[test]
fn macos_v6_route_plan_uses_explicit_family_and_revocable_commands() {
    use super::device::TunConfig;
    let cfg = TunConfig {
        ipv6_enabled: true,
        ..TunConfig::default()
    };
    let plan = super::unix_tun::macos_ipv6_route_plan("utun4", &cfg);
    assert_eq!(
        plan[0].join(" "),
        "ifconfig utun4 inet6 fd00:198:18::1 prefixlen 64 up"
    );
    assert_eq!(
        plan[1].join(" "),
        "route -n add -inet6 -net ::/1 -interface utun4"
    );
    assert_eq!(
        plan[2].join(" "),
        "route -n add -inet6 -net 8000::/1 -interface utun4"
    );
    let installed = vec!["0.0.0.0/1".to_owned(), "::/1".to_owned()];
    let rollback = super::unix_tun::macos_installed_route_rollback(&installed, "utun4");
    assert_eq!(
        rollback[1].join(" "),
        "route -n delete -inet -net 0.0.0.0/1 -interface utun4"
    );
    assert_eq!(
        rollback[0].join(" "),
        "route -n delete -inet6 -net ::/1 -interface utun4"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn macos_v6_route_parser_rejects_our_own_utun_and_keeps_v4_separate() {
    assert_eq!(
        super::unix_tun::macos_default_v6_interface_from("interface: en0\n"),
        Some("en0".to_owned()),
        "a real physical v6 default route is required"
    );
    assert_eq!(
        super::unix_tun::macos_default_v6_interface_from("interface: utun4\n"),
        None
    );
    assert_eq!(super::unix_tun::macos_default_v6_interface_from(""), None);
}

#[cfg(windows)]
#[test]
fn windows_v6_bypass_route_failures_are_not_ignored() {
    assert!(windows_wintun::windows_route_failure_is_fatal(5));
    assert!(!windows_wintun::windows_route_failure_is_fatal(0)); // ERROR_SUCCESS
    assert!(!windows_wintun::windows_route_failure_is_fatal(5010)); // ERROR_OBJECT_ALREADY_EXISTS
}

#[cfg(windows)]
#[test]
fn windows_v6_address_is_only_removed_when_we_added_it() {
    assert!(!windows_wintun::windows_should_remove_v6_address(false));
    assert!(windows_wintun::windows_should_remove_v6_address(true));
}

#[cfg(target_os = "linux")]
#[test]
fn native_ipv6_udp_owner_resolves_from_synthetic_procfs() {
    use std::os::unix::fs::symlink;

    struct TempDir(std::path::PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let dir =
        TempDir(std::env::temp_dir().join(format!("proxyfilter-udp-v6-{}", std::process::id())));
    let root = &dir.0;
    let _ = std::fs::remove_dir_all(root);
    std::fs::create_dir_all(root.join("net")).unwrap();
    let uid = unsafe { libc::geteuid() };
    // 2001:db8::2 / ::1 in /proc's native-endian 32-bit words.
    let local_words = "b80d0120000000000000000002000000:9C40";
    let remote_words = "00000000000000000000000001000000:0035";
    let table = format!(
        "  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
         0: {local_words} {remote_words} 07 00000000:00000000 00:00000000 00000000 {uid} 0 71001 2 0000000000000000 0\n"
    );
    std::fs::write(root.join("net/udp6"), table).unwrap();
    let pdir = root.join("43");
    std::fs::create_dir_all(pdir.join("fd")).unwrap();
    std::fs::write(pdir.join("comm"), "v6-udp-app\n").unwrap();
    symlink("/usr/bin/v6-udp-app", pdir.join("exe")).unwrap();
    symlink("socket:[71001]", pdir.join("fd/3")).unwrap();

    let owner = crate::process::linux_procfs::udp_owner(
        std::path::Path::new(root),
        "[2001:db8::2]:40000".parse().unwrap(),
        "[::1]:53".parse().unwrap(),
    )
    .unwrap();
    assert_eq!(owner.pid, 43);
    assert_eq!(owner.name, "v6-udp-app");
}

#[test]
fn route_installation_is_always_tied_to_explicit_opt_in() {
    let cfg_off = TunConfig::default();
    assert!(!super::ipv6_routes_requested(&cfg_off));
    let cfg_on = TunConfig {
        ipv6_enabled: true,
        ..TunConfig::default()
    };
    assert!(super::ipv6_routes_requested(&cfg_on));
}

#[test]
fn captured_own_traffic_goes_direct_whatever_the_rules_say() {
    let ctx = make_test_context(RuleAction::Block, DnsAndLeakConfig::default(), false);
    let snapshot = ctx.rules.snapshot();
    let dst: SocketAddr = "198.51.100.1:443".parse().unwrap();
    let me = std::process::id();
    let own = evaluate_flow(
        &ctx.dns_cfg.load_full(),
        &snapshot,
        &ctx.loop_guard,
        (me, "proxyfilter", ""),
        dst,
        TransportProtocol::Tcp,
    );
    assert_eq!(own.action, RuleAction::Direct);
    assert_eq!(own.rule_source, proxyfilter_core::RuleSource::LoopGuard);
    let other = evaluate_flow(
        &ctx.dns_cfg.load_full(),
        &snapshot,
        &ctx.loop_guard,
        (me + 1, "curl", ""),
        dst,
        TransportProtocol::Tcp,
    );
    assert_eq!(other.action, RuleAction::Block);
}

#[test]
fn ipv4_mapped_ipv6_bypass_ips_canonicalize_to_ipv4_routes() {
    let mapped: IpAddr = "::ffff:203.0.113.9".parse().unwrap();
    assert_eq!(
        super::filter_bypass_ips(vec![mapped], false),
        vec![IpAddr::V4(Ipv4Addr::new(203, 0, 113, 9))]
    );
}

#[tokio::test]
async fn tun_udp_policy_invalidation_detects_in_place_protection_updates() {
    let echo = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let echo_addr = echo.local_addr().unwrap();
    let mock = MockTunDevice::new(1500);
    let ctx = make_test_context(RuleAction::Direct, DnsAndLeakConfig::default(), false);
    let mut stack = TunStack::new(&TunConfig::default());
    let handle = tokio::runtime::Handle::current();

    let src: SocketAddr = "198.18.0.2:41001".parse().unwrap();
    mock.inject_from_host(build_udp_packet(src, echo_addr, b"first").unwrap());
    stack.step(&mock, &ctx, &handle);

    let mut buf = [0u8; 32];
    let (n, _) = tokio::time::timeout(Duration::from_secs(2), echo.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&buf[..n], b"first");

    // Mutate protection.udp_policy in place on the same EngineContext without touching rules.
    let mut prot = (**ctx.protection.load()).clone();
    prot.udp_policy = proxyfilter_core::UdpPolicy::BlockAllUdpOnRuleMatch;
    ctx.protection.store(std::sync::Arc::new(prot));

    mock.inject_from_host(build_udp_packet(src, echo_addr, b"second-must-block").unwrap());
    stack.step(&mock, &ctx, &handle);

    assert!(
        tokio::time::timeout(Duration::from_millis(120), echo.recv_from(&mut buf))
            .await
            .is_err(),
        "cached TUN UDP session must be invalidated when protection.udp_policy changes"
    );
    assert_eq!(ctx.telemetry.snapshot(4).blocked_connections, 1);
}

#[tokio::test]
async fn pmtud_ipv6_udp_probe_emits_icmpv6_packet_too_big() {
    let socks_tcp = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let socks_addr = socks_tcp.local_addr().unwrap();
    let node = proxyfilter_core::ProxyNode {
        ipsec_psk: None,
        id: "socks-v6-pmtud".into(),
        name: "socks-v6-pmtud".into(),
        protocol: proxyfilter_core::ProxyProtocol::Socks5,
        host: socks_addr.ip().to_string(),
        port: socks_addr.port(),
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        supports_udp: true,
        bind_nic_id: None,
        dns: Vec::new(),
        tags: Vec::new(),
        latency_ms: None,
        healthy: true,
    };
    let ctx = make_test_context(
        RuleAction::Proxy("socks-v6-pmtud".into()),
        DnsAndLeakConfig::default(),
        true,
    );
    ctx.rules.hot_reload(
        vec![],
        vec![node],
        RuleAction::Proxy("socks-v6-pmtud".into()),
    );
    let cfg = TunConfig {
        ipv6_enabled: true,
        mtu: 1500,
        ..TunConfig::default()
    };
    let mock = MockTunDevice::new(1500);
    let mut stack = TunStack::new(&cfg);
    let handle = tokio::runtime::Handle::current();

    // 40B IPv6 + 8B UDP + 1432B payload = 1480B > SOCKS5 IPv6 effective MTU (1440B).
    let src: SocketAddr = "[fd00:198:18::2]:41555".parse().unwrap();
    let dst: SocketAddr = "[2001:db8::99]:19132".parse().unwrap();
    let probe = build_udp_packet(src, dst, &[0xAB; 1432]).unwrap();
    assert_eq!(probe.len(), 1480);

    mock.inject_from_host(probe);
    stack.step(&mock, &ctx, &handle);

    let icmp = mock
        .take_to_host()
        .expect("oversized IPv6 UDP probe must trigger ICMPv6 Packet Too Big");
    assert_eq!(icmp[0] >> 4, 6);
    assert_eq!(icmp[6], 58, "Next Header must be ICMPv6");
    assert_eq!(icmp[40], 2, "ICMPv6 Type must be Packet Too Big (2)");
    assert_eq!(icmp[41], 0, "ICMPv6 Code must be 0");
    assert_eq!(
        u32::from_be_bytes([icmp[44], icmp[45], icmp[46], icmp[47]]),
        1440,
        "ICMPv6 MTU must advertise SOCKS5 IPv6 effective MTU (1440)"
    );
    assert!(icmp.len() <= 1280);
    let pseudo: u32 = icmp[8..40]
        .chunks(2)
        .map(|c| u32::from(u16::from_be_bytes([c[0], c[1]])))
        .sum::<u32>()
        + 58
        + (icmp.len() - 40) as u32;
    assert_eq!(super::stack::internet_checksum(pseudo, &icmp[40..]), 0);
}

#[test]
fn ipv6_fragments_are_recognized_and_reassembled() {
    let src: SocketAddr = "[2001:db8::2]:42000".parse().unwrap();
    let dst: SocketAddr = "[2001:db8::1]:19132".parse().unwrap();
    let payload: Vec<u8> = (0..2600).map(|i| (i % 251) as u8).collect();
    let whole = build_udp_packet(src, dst, &payload).unwrap();
    let parts = super::fragments::split(whole, 1400, 0xCAFE_BABE);
    assert!(parts.len() >= 2);

    #[cfg(windows)]
    for part in &parts {
        assert!(
            super::system_stack::is_ip_fragment(part),
            "system_stack must recognize IPv6 fragments (Next Header 44)"
        );
    }

    let mut reassembler = super::fragments::Reassembler::default();
    let mut done = None;
    for part in parts {
        done = reassembler.accept(part);
    }
    let reassembled = done.expect("all IPv6 fragments must reassemble");
    let parsed = parse_ip_packet(&reassembled).unwrap();
    assert_eq!(parsed.src, src);
    assert_eq!(parsed.dst, dst);
    assert_eq!(parsed.payload, payload.as_slice());
}
