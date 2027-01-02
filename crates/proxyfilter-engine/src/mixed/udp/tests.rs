//! Domain rules for SOCKS5 UDP clients that hand over an address.

use super::*;
use crate::mixed::serve_listener;
use crate::sniff::tests::{client_hello, initial};
use proxyfilter_core::{ProxyNode, ProxyProtocol, RoutingRule, RuleAction};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;
use tokio::sync::watch;

const DST: &str = "198.51.100.7:443";

fn proxy_node(port: u16) -> ProxyNode {
    ProxyNode {
        ipsec_psk: None,
        id: "n".into(),
        name: "n".into(),
        host: "127.0.0.1".into(),
        port,
        protocol: ProxyProtocol::Socks5,
        supports_udp: true,
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        tls_fragment: false,
        bind_nic_id: None,
        dns: Vec::new(),
        latency_ms: None,
        healthy: true,
        tags: vec![],
    }
}

fn site(action: RuleAction) -> RoutingRule {
    RoutingRule {
        id: "site".into(),
        name: "site".into(),
        enabled: true,
        domains: vec!["*.site.test".into()],
        action,
        ..Default::default()
    }
}

/// A Mixed listener with one rule, and a client association on it.
async fn client(
    rule: RoutingRule,
    proxy: u16,
) -> (
    Arc<crate::EngineContext>,
    TcpStream,
    UdpSocket,
    watch::Sender<bool>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let ctx = crate::transparent::tests::ctx(RuleAction::Block);
    ctx.rules
        .hot_reload(vec![rule], vec![proxy_node(proxy)], RuleAction::Block);
    let (tx, rx) = watch::channel(false);
    tokio::spawn(serve_listener(listener, Arc::clone(&ctx), rx));
    let mut control = TcpStream::connect(addr).await.unwrap();
    control.write_all(&[5, 1, 0]).await.unwrap();
    control
        .write_all(&[5, 3, 0, 1, 0, 0, 0, 0, 0, 0])
        .await
        .unwrap();
    let mut reply = [0u8; 12];
    control.read_exact(&mut reply).await.unwrap();
    let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let relay = u16::from_be_bytes([reply[10], reply[11]]);
    udp.connect(("127.0.0.1", relay)).await.unwrap();
    (ctx, control, udp, tx)
}

async fn receive(socket: &UdpSocket) -> (Vec<u8>, SocketAddr) {
    let mut buf = vec![0u8; 4096];
    let (n, from) = timeout(Duration::from_secs(5), socket.recv_from(&mut buf))
        .await
        .expect("a datagram")
        .unwrap();
    buf.truncate(n);
    (buf, from)
}

/// The two datagrams of a ClientHello too big for one.
fn split_hello(host: &str) -> [Vec<u8>; 2] {
    let hello = client_hello(Some(host), 1500);
    let (a, b) = hello.split_at(900);
    let dcid = [7u8; 8];
    [initial(&dcid, 0, &[(900, b)]), initial(&dcid, 1, &[(0, a)])]
}

fn framed(payload: &[u8]) -> Vec<u8> {
    [&wire::header(DST.parse().unwrap()), payload].concat()
}

#[tokio::test]
async fn a_quic_site_goes_to_the_proxy_by_name_and_answers_from_the_address() {
    let proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = proxy.local_addr().unwrap().port();
    let (_ctx, _control, udp, _stop) = client(site(RuleAction::Proxy("n".into())), port).await;
    let datagrams = split_hello("www.site.test");
    for datagram in &datagrams {
        udp.send(&framed(datagram)).await.unwrap();
    }

    let (mut ctl, _) = proxy.accept().await.unwrap();
    let mut greeting = [0u8; 3];
    ctl.read_exact(&mut greeting).await.unwrap();
    ctl.write_all(&[5, 0]).await.unwrap();
    let mut request = [0u8; 10];
    ctl.read_exact(&mut request).await.unwrap();
    assert_eq!(request, [5, 3, 0, 1, 0, 0, 0, 0, 0, 0]);
    let relay = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let [hi, lo] = relay.local_addr().unwrap().port().to_be_bytes();
    ctl.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, hi, lo])
        .await
        .unwrap();

    let by_name = [&[0, 0, 0, 3, 13][..], b"www.site.test", &[1, 187]].concat();
    let mut from = None;
    for datagram in &datagrams {
        let (got, peer) = receive(&relay).await;
        assert_eq!(got, [&by_name, &datagram[..]].concat());
        from = Some(peer);
    }
    // The proxy reports the address it found, which the client never asked for.
    let answer = [&[0, 0, 0, 1, 203, 0, 113, 9, 1, 187][..], b"answer"].concat();
    relay.send_to(&answer, from.unwrap()).await.unwrap();
    assert_eq!(receive(&udp).await.0, framed(b"answer"));
}

#[tokio::test]
async fn a_blocked_quic_site_is_recorded_once_under_its_name() {
    let mut rule = site(RuleAction::Block);
    rule.name = "no-site".into();
    let (ctx, _control, udp, _stop) = client(rule, 9).await;
    for datagram in split_hello("www.site.test") {
        udp.send(&framed(&datagram)).await.unwrap();
    }
    let mut waited = 0;
    while ctx.telemetry.snapshot(4).blocked_connections == 0 {
        tokio::time::sleep(Duration::from_millis(10)).await;
        waited += 1;
        assert!(waited < 300, "never decided");
    }
    let seen = ctx.telemetry.snapshot(4);
    assert_eq!(seen.recent_connections[0].dst_host, "www.site.test");
    assert_eq!(seen.recent_connections[0].rule_name, "no-site");
}

#[tokio::test]
async fn an_unfinished_hello_is_decided_by_address_after_a_moment() {
    let (ctx, _control, udp, _stop) = client(site(RuleAction::Direct), 9).await;
    let [first, _] = split_hello("www.site.test");
    udp.send(&framed(&first)).await.unwrap();
    tokio::time::sleep(sniff::QUIC_WAIT / 3).await;
    assert_eq!(ctx.telemetry.snapshot(4).blocked_connections, 0);
    tokio::time::sleep(sniff::QUIC_WAIT * 2).await;
    let seen = ctx.telemetry.snapshot(4);
    assert_eq!(seen.blocked_connections, 1, "the blocking default action");
    assert_eq!(seen.recent_connections[0].dst_host, "198.51.100.7");
}

#[tokio::test]
async fn half_quic_hellos_count_toward_max_flows_budget() {
    let (ctx, _control, udp, _stop) = client(site(RuleAction::Direct), 9).await;
    let [first, _] = split_hello("www.site.test");
    for i in 1..=(MAX_FLOWS as u8) {
        let dst = SocketAddr::from(([198, 51, 100, i], 443));
        let pkt = [&wire::header(dst), first.as_slice()].concat();
        udp.send(&pkt).await.unwrap();
    }
    // `MAX_FLOWS` half-open QUIC hellos already occupy the cap; the next
    // destination must be blocked by UdpLimit immediately rather than bypassing it.
    let overflow_dst = SocketAddr::from(([198, 51, 100, 200], 443));
    let overflow_pkt = [&wire::header(overflow_dst), first.as_slice()].concat();
    udp.send(&overflow_pkt).await.unwrap();

    let mut waited = 0;
    while ctx.telemetry.snapshot(4).blocked_connections == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
        waited += 1;
        assert!(
            waited < 40,
            "flow {} bypassed MAX_FLOWS ({MAX_FLOWS}) instead of blocking immediately",
            MAX_FLOWS + 1
        );
    }
    let snap = ctx.telemetry.snapshot(4);
    assert_eq!(snap.blocked_connections, 1);
    assert_eq!(
        snap.recent_connections[0].rule_source,
        proxyfilter_core::RuleSource::UdpLimit
    );
}

#[tokio::test]
async fn pending_quic_hello_reloads_policy_before_expiring_to_address_route() {
    let echo = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let echo_addr = echo.local_addr().unwrap();
    // Start with default Direct + a domain rule so 127.0.0.1:<echo> waits in `hellos` for QUIC_WAIT.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let ctx = crate::transparent::tests::ctx(RuleAction::Direct);
    ctx.rules
        .hot_reload(vec![site(RuleAction::Block)], vec![], RuleAction::Direct);
    let (_tx, rx) = watch::channel(false);
    tokio::spawn(serve_listener(listener, Arc::clone(&ctx), rx));

    let mut control = TcpStream::connect(addr).await.unwrap();
    control.write_all(&[5, 1, 0]).await.unwrap();
    control
        .write_all(&[5, 3, 0, 1, 0, 0, 0, 0, 0, 0])
        .await
        .unwrap();
    let mut reply = [0u8; 12];
    control.read_exact(&mut reply).await.unwrap();
    let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let relay = u16::from_be_bytes([reply[10], reply[11]]);
    udp.connect(("127.0.0.1", relay)).await.unwrap();

    let [first, _] = split_hello("www.other.test");
    let pkt = [&wire::header(echo_addr), first.as_slice()].concat();
    udp.send(&pkt).await.unwrap();
    tokio::time::sleep(Duration::from_millis(25)).await;

    // Hot-reload default action to Block while the incomplete QUIC hello is still waiting,
    // without sending any new client packet. When QUIC_WAIT expires, it must NOT dial `echo`
    // under the stale pre-reload Direct policy!
    ctx.rules
        .hot_reload(vec![site(RuleAction::Block)], vec![], RuleAction::Block);

    assert!(
        timeout(sniff::QUIC_WAIT * 2, echo.recv_from(&mut [0u8; 64]))
            .await
            .is_err(),
        "expired QUIC hello dialed upstream using stale pre-reload policy"
    );
    let snap = ctx.telemetry.snapshot(4);
    assert_eq!(snap.blocked_connections, 1);
    assert_eq!(snap.error_connections, 0);
}

#[tokio::test]
async fn a_socks5_client_reaches_its_destination_through_a_chain() {
    let (ctx, counts) = crate::udp_chain::tests::chain_ctx().await;
    let echo = crate::udp_chain::tests::echo().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (_stop, rx) = watch::channel(false);
    tokio::spawn(serve_listener(listener, ctx, rx));
    let mut control = TcpStream::connect(addr).await.unwrap();
    control.write_all(&[5, 1, 0]).await.unwrap();
    control
        .write_all(&[5, 3, 0, 1, 0, 0, 0, 0, 0, 0])
        .await
        .unwrap();
    let mut reply = [0u8; 12];
    control.read_exact(&mut reply).await.unwrap();
    let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let relay = u16::from_be_bytes([reply[10], reply[11]]);
    udp.connect(("127.0.0.1", relay)).await.unwrap();

    let framed = [&wire::header(echo), &b"ping"[..]].concat();
    udp.send(&framed).await.unwrap();
    assert_eq!(receive(&udp).await.0, framed);
    for count in counts {
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn quic_443_policy_blocks_quic_and_allows_non_quic_payloads() {
    let (ctx, _control, udp, _stop) = client(
        RoutingRule {
            id: "allow".into(),
            name: "allow".into(),
            enabled: true,
            action: RuleAction::Direct,
            ..Default::default()
        },
        9,
    )
    .await;
    ctx.dns_cfg
        .store(Arc::new(proxyfilter_core::DnsAndLeakConfig {
            quic_policy: proxyfilter_core::QuicFallbackPolicy::DropUdp443ToForceTcp,
            ..Default::default()
        }));
    // STUN Binding Request and DTLS ClientHello on distinct UDP:443 targets must not be blocked.
    let stun_like = b"\x00\x01\x00\x00\x21\x12\xa4\x42abcdefghijkl";
    let dtls_like = b"\x16\xfe\xfd\x00\x00\x00\x00\x00";
    let dtls_frame = [
        &wire::header("198.51.100.8:443".parse().unwrap()),
        &dtls_like[..],
    ]
    .concat();
    udp.send(&framed(stun_like)).await.unwrap();
    udp.send(&dtls_frame).await.unwrap();
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert_eq!(
        ctx.telemetry.snapshot(4).blocked_connections,
        0,
        "non-QUIC STUN/DTLS on UDP:443 must pass through DropUdp443ToForceTcp"
    );

    // IETF QUIC Long Header on a fresh UDP:443 flow must be blocked with RuleSource::UdpPolicy.
    let quic_like = b"\xc0\x00\x00\x00\x01\x08abcdefgh";
    let quic_frame = [
        &wire::header("198.51.100.9:443".parse().unwrap()),
        &quic_like[..],
    ]
    .concat();
    udp.send(&quic_frame).await.unwrap();

    let mut waited = 0;
    while ctx.telemetry.snapshot(4).blocked_connections == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
        waited += 1;
        assert!(waited < 100, "QUIC UDP:443 policy block never recorded");
    }
    let snap = ctx.telemetry.snapshot(4);
    assert_eq!(snap.blocked_connections, 1);
    assert!(
        snap.recent_connections.iter().any(|c| {
            c.dst_host == "198.51.100.9" && c.rule_source == proxyfilter_core::RuleSource::UdpPolicy
        }),
        "expected blocked QUIC UDP:443 flow attributed to RuleSource::UdpPolicy"
    );
    let logs = ctx.telemetry.mem_logs().snapshot("", None, 32).entries;
    assert!(
        logs.iter()
            .any(|entry| entry.message.contains("DropUdp443ToForceTcp")),
        "expected DropUdp443ToForceTcp in mem_logs, got: {:?}",
        logs.iter().map(|e| &e.message).collect::<Vec<_>>()
    );
}

#[test]
fn cloud_nat_private_bnd_addr_falls_back_to_public_hop_and_blocks_cross_public() {
    let public_hop: IpAddr = "8.138.85.130".parse().unwrap();
    assert_eq!(
        crate::udp_socket::resolve_socks5_relay_host("172.18.0.5", "node.example", public_hop)
            .unwrap(),
        public_hop
    );
    assert!(
        crate::udp_socket::resolve_socks5_relay_host("1.2.3.4", "node.example", public_hop)
            .is_err()
    );
}

#[tokio::test]
async fn socks5_upstream_normalizes_ipv4_mapped_v6_frame_to_atyp_v4() {
    let proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = proxy.local_addr().unwrap().port();
    let rule = RoutingRule {
        id: "all".into(),
        name: "all".into(),
        enabled: true,
        action: RuleAction::Proxy("n".into()),
        ..Default::default()
    };
    let (_ctx, _control, udp, _stop) = client(rule, port).await;

    // Client sends ATYP=4 carrying ::ffff:198.51.100.7:19132.
    let mapped = std::net::Ipv4Addr::new(198, 51, 100, 7).to_ipv6_mapped();
    let mut mapped_frame = vec![0, 0, 0, 4];
    mapped_frame.extend_from_slice(&mapped.octets());
    mapped_frame.extend_from_slice(&19132u16.to_be_bytes());
    mapped_frame.extend_from_slice(b"raknet-ping");
    udp.send(&mapped_frame).await.unwrap();

    let (mut ctl, _) = proxy.accept().await.unwrap();
    let mut greeting = [0u8; 3];
    ctl.read_exact(&mut greeting).await.unwrap();
    ctl.write_all(&[5, 0]).await.unwrap();
    let mut request = [0u8; 10];
    ctl.read_exact(&mut request).await.unwrap();
    assert_eq!(request, [5, 3, 0, 1, 0, 0, 0, 0, 0, 0]);
    let relay = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let [hi, lo] = relay.local_addr().unwrap().port().to_be_bytes();
    ctl.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, hi, lo])
        .await
        .unwrap();

    let (got, peer) = receive(&relay).await;
    let expected = [
        &wire::header("198.51.100.7:19132".parse().unwrap())[..],
        b"raknet-ping",
    ]
    .concat();
    assert_eq!(
        got, expected,
        "upstream must receive canonical ATYP=1 instead of ATYP=4 ::ffff:x.x.x.x"
    );

    // Reply carrying ATYP=4 ::ffff:198.51.100.7:19132 is also canonicalized back to ATYP=1.
    let mut mapped_reply = vec![0, 0, 0, 4];
    mapped_reply.extend_from_slice(&mapped.octets());
    mapped_reply.extend_from_slice(&19132u16.to_be_bytes());
    mapped_reply.extend_from_slice(b"raknet-pong");
    relay.send_to(&mapped_reply, peer).await.unwrap();

    let expected_reply = [
        &wire::header("198.51.100.7:19132".parse().unwrap())[..],
        b"raknet-pong",
    ]
    .concat();
    assert_eq!(receive(&udp).await.0, expected_reply);
}

#[tokio::test]
async fn load_balance_group_flow_survives_unrelated_reload_and_evicts_when_unhealthy() {
    use proxyfilter_core::{DefaultRulePolicy, ProxyGroup, ProxyGroupStrategy};

    let proxy1 = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy2 = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut n1 = proxy_node(proxy1.local_addr().unwrap().port());
    n1.id = "n1".into();
    n1.name = "n1".into();
    let mut n2 = proxy_node(proxy2.local_addr().unwrap().port());
    n2.id = "n2".into();
    n2.name = "n2".into();
    let group = ProxyGroup {
        id: "lb".into(),
        name: "lb".into(),
        strategy: ProxyGroupStrategy::LoadBalance,
        members: vec!["n1".into(), "n2".into()],
        selected_member: None,
        fallback_direct: false,
        max_latency_ms: 2500,
        tolerance_ms: 30,
        bind_nic_id: None,
        notes: String::new(),
    };

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let ctx = crate::transparent::tests::ctx(RuleAction::Proxy("lb".into()));
    ctx.rules.hot_reload_with_policy(
        vec![],
        vec![n1.clone(), n2.clone()],
        vec![group.clone()],
        RuleAction::Proxy("lb".into()),
        DefaultRulePolicy::default(),
    );
    let (_tx, rx) = watch::channel(false);
    tokio::spawn(serve_listener(listener, Arc::clone(&ctx), rx));

    let mut control = TcpStream::connect(addr).await.unwrap();
    control.write_all(&[5, 1, 0]).await.unwrap();
    control
        .write_all(&[5, 3, 0, 1, 0, 0, 0, 0, 0, 0])
        .await
        .unwrap();
    let mut reply = [0u8; 12];
    control.read_exact(&mut reply).await.unwrap();
    let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let relay_port = u16::from_be_bytes([reply[10], reply[11]]);
    udp.connect(("127.0.0.1", relay_port)).await.unwrap();

    async fn accept_socks_udp(listener: &TcpListener) -> (TcpStream, UdpSocket) {
        let (mut ctl, _) = listener.accept().await.unwrap();
        let mut greeting = [0u8; 3];
        ctl.read_exact(&mut greeting).await.unwrap();
        ctl.write_all(&[5, 0]).await.unwrap();
        let mut request = [0u8; 10];
        ctl.read_exact(&mut request).await.unwrap();
        assert_eq!(request, [5, 3, 0, 1, 0, 0, 0, 0, 0, 0]);
        let relay = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let [hi, lo] = relay.local_addr().unwrap().port().to_be_bytes();
        ctl.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, hi, lo])
            .await
            .unwrap();
        (ctl, relay)
    }

    let dst1: SocketAddr = "198.51.100.11:19132".parse().unwrap();
    let dst2: SocketAddr = "198.51.100.12:19132".parse().unwrap();
    let pkt1 = [&wire::header(dst1)[..], b"one"].concat();
    let pkt2 = [&wire::header(dst2)[..], b"two"].concat();

    // First destination picks n1; second destination rotates to n2.
    udp.send(&pkt1).await.unwrap();
    let (_ctl1, relay1) = accept_socks_udp(&proxy1).await;
    let (got1, _peer1) = receive(&relay1).await;
    assert_eq!(got1, pkt1);

    udp.send(&pkt2).await.unwrap();
    let (_ctl2, relay2) = accept_socks_udp(&proxy2).await;
    let (got2, peer2) = receive(&relay2).await;
    assert_eq!(got2, pkt2);

    // Hot-reload an unrelated rule: preview picks n1, yet dst2's sticky flow on n2
    // MUST remain alive because n2 is still healthy in the same LoadBalance group.
    let mut unrelated = site(RuleAction::Block);
    unrelated.domains = vec!["*.unrelated.test".into()];
    ctx.rules.hot_reload_with_policy(
        vec![unrelated.clone()],
        vec![n1.clone(), n2.clone()],
        vec![group.clone()],
        RuleAction::Proxy("lb".into()),
        DefaultRulePolicy::default(),
    );
    let pkt2_again = [&wire::header(dst2)[..], b"still-n2"].concat();
    udp.send(&pkt2_again).await.unwrap();
    let (got2_again, peer2_again) = receive(&relay2).await;
    assert_eq!(got2_again, pkt2_again);
    assert_eq!(peer2_again, peer2);
    assert!(
        timeout(Duration::from_millis(120), proxy2.accept())
            .await
            .is_err(),
        "sticky LoadBalance member must not reopen UDP ASSOCIATE on unrelated reload"
    );

    // Now mark n2 unhealthy while n1 stays healthy: dst2 MUST be evicted from n2
    // and fail over onto n1's existing EIM transport!
    n2.healthy = false;
    ctx.rules.hot_reload_with_policy(
        vec![unrelated],
        vec![n1, n2],
        vec![group],
        RuleAction::Proxy("lb".into()),
        DefaultRulePolicy::default(),
    );
    let pkt2_failover = [&wire::header(dst2)[..], b"failover-n1"].concat();
    udp.send(&pkt2_failover).await.unwrap();
    let (got_failover, _) = receive(&relay1).await;
    assert_eq!(got_failover, pkt2_failover);
}
