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
    for i in 1..=16u8 {
        let dst = SocketAddr::from(([198, 51, 100, i], 443));
        let pkt = [&wire::header(dst), first.as_slice()].concat();
        udp.send(&pkt).await.unwrap();
    }
    // 16 half-open QUIC hellos already occupy MAX_FLOWS; a 17th destination must
    // be blocked by UdpLimit immediately rather than bypassing the cap.
    let overflow_dst = SocketAddr::from(([198, 51, 100, 99], 443));
    let overflow_pkt = [&wire::header(overflow_dst), first.as_slice()].concat();
    udp.send(&overflow_pkt).await.unwrap();

    let mut waited = 0;
    while ctx.telemetry.snapshot(4).blocked_connections == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
        waited += 1;
        assert!(
            waited < 15,
            "17th flow bypassed MAX_FLOWS instead of blocking immediately"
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
