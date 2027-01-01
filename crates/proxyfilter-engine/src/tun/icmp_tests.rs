use super::*;
use crate::LoopGuard;
use arc_swap::ArcSwap;
use proxyfilter_core::{RuleEngine, TelemetryStore};

fn request_v4(src: Ipv4Addr, dst: Ipv4Addr, data: &[u8]) -> Vec<u8> {
    let reply = echo_reply(&Echo {
        src: dst.into(),
        dst: src.into(),
        id: 7,
        seq: 3,
        data: data.to_vec(),
    })
    .unwrap();
    // A reply built the other way round, retyped as the request.
    let mut pkt = reply;
    pkt[20] = 8;
    pkt[22..24].fill(0);
    let sum = internet_checksum(0, &pkt[20..]);
    pkt[22..24].copy_from_slice(&sum.to_be_bytes());
    pkt
}

fn ctx(default_action: RuleAction) -> Arc<EngineContext> {
    Arc::new(EngineContext {
        rules: Arc::new(RuleEngine::new(vec![], vec![], default_action)),
        telemetry: Arc::new(TelemetryStore::new()),
        loop_guard: Arc::new(LoopGuard::new()),
        dns_cfg: Arc::new(ArcSwap::from_pointee(Default::default())),
        protection: Arc::new(ArcSwap::from_pointee(Default::default())),
        mixed_listen_addr: "127.0.0.1:0".into(),
        tun_name: "mock-tun0".into(),
        tun_mtu: 1500,
        tun_ipv6: false,
        port: None,
        stack: Default::default(),
    })
}

#[test]
fn an_echo_request_is_read_and_answered_from_the_address_it_was_sent_to() {
    let app = Ipv4Addr::new(172, 31, 255, 253);
    let site = Ipv4Addr::new(203, 0, 113, 9);
    let echo = parse_echo_request(&request_v4(app, site, b"hello")).unwrap();
    assert_eq!((echo.src, echo.dst), (app.into(), site.into()));
    assert_eq!(
        (echo.id, echo.seq, echo.data.as_slice()),
        (7, 3, &b"hello"[..])
    );
    let reply = echo_reply(&echo).unwrap();
    assert_eq!(&reply[12..16], &site.octets());
    assert_eq!(&reply[16..20], &app.octets());
    assert_eq!(reply[20], 0, "echo reply");
    assert_eq!(internet_checksum(0, &reply[..20]), 0);
    assert_eq!(internet_checksum(0, &reply[20..]), 0);
    // A reply is not a request.
    assert_eq!(parse_echo_request(&reply), None);
}

#[test]
fn icmpv6_requests_are_read_and_answered_too() {
    let app: Ipv6Addr = "fd00:198:18::1".parse().unwrap();
    let site: Ipv6Addr = "2001:db8::9".parse().unwrap();
    let mut pkt = echo_reply(&Echo {
        src: site.into(),
        dst: app.into(),
        id: 1,
        seq: 2,
        data: b"six".to_vec(),
    })
    .unwrap();
    assert_eq!(pkt[40], 129);
    pkt[40] = 128;
    let echo = parse_echo_request(&pkt).unwrap();
    assert_eq!((echo.src, echo.dst), (app.into(), site.into()));
    assert_eq!(echo.data, b"six");
}

#[test]
fn only_destinations_the_rules_send_direct_are_pinged() {
    let site: IpAddr = "203.0.113.9".parse().unwrap();
    assert_eq!(
        target(&ctx(RuleAction::Direct), site),
        Target::Address(site)
    );
    assert_eq!(target(&ctx(RuleAction::Block), site), Target::Silent);
    assert_eq!(
        target(&ctx(RuleAction::Proxy("node".into())), site),
        Target::Silent
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_ping_of_the_loopback_address_is_answered_where_raw_sockets_are_allowed() {
    let to = IpAddr::V4(Ipv4Addr::LOCALHOST);
    match send::try_ping(to, b"x", OutboundGuard::None, Duration::from_secs(2)) {
        Ok(answered) => assert!(answered),
        Err(err) => assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied, "{err}"),
    }
}
