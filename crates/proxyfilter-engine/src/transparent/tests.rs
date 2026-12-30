use super::*;
use crate::LoopGuard;
use arc_swap::ArcSwap;
use proxyfilter_core::{AdvancedProtectionConfig, DnsAndLeakConfig, RuleEngine, TelemetryStore};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// A context whose every flow gets `action`; shared by the redirect engines' tests.
pub(crate) fn ctx(action: RuleAction) -> Arc<EngineContext> {
    Arc::new(EngineContext {
        rules: Arc::new(RuleEngine::new(Vec::new(), Vec::new(), action)),
        telemetry: Arc::new(TelemetryStore::new()),
        loop_guard: Arc::new(LoopGuard::new()),
        dns_cfg: Arc::new(ArcSwap::from_pointee(DnsAndLeakConfig::default())),
        protection: Arc::new(ArcSwap::from_pointee(AdvancedProtectionConfig::default())),
        mixed_listen_addr: "127.0.0.1:0".to_owned(),
        tun_name: String::new(),
        tun_mtu: 1500,
        tun_ipv6: false,
        port: None,
        stack: Default::default(),
    })
}

/// A loopback echo server; returns its address.
pub(crate) async fn echo_server() -> SocketAddr {
    echo_server_on(SocketAddr::from(([127, 0, 0, 1], 0))).await
}

/// An echo server on `bind`, for tests that need a particular address.
pub(crate) async fn echo_server_on(bind: SocketAddr) -> SocketAddr {
    let listener = TcpListener::bind(bind).await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                while let Ok(n) = sock.read(&mut buf).await {
                    if n == 0 || sock.write_all(&buf[..n]).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    addr
}

fn relay() -> Relay {
    Relay {
        mode: EngineMode::NftRedirect,
        unknown_name: "test",
        guard: OutboundGuard::None,
    }
}

/// Accept one loopback connection and hand it to the relay as if it were redirected to `dst`.
async fn redirected_pair(ctx: Arc<EngineContext>, dst: SocketAddr) -> TcpStream {
    let front = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let front_addr = front.local_addr().unwrap();
    tokio::spawn(async move {
        let (sock, src) = front.accept().await.unwrap();
        let owner = Some(RunningProcessInfo {
            pid: 42,
            name: "app".into(),
            path: "/usr/bin/app".into(),
            is_proxy_core: false,
        });
        relay()
            .tcp(
                ctx,
                sock,
                Intercepted {
                    src,
                    dst,
                    domain: None,
                    owner,
                    local: None,
                },
            )
            .await;
    });
    TcpStream::connect(front_addr).await.unwrap()
}

#[tokio::test]
async fn direct_tcp_relays_both_ways_and_accounts_bytes() {
    let ctx = ctx(RuleAction::Direct);
    let echo = echo_server().await;
    let mut client = redirected_pair(ctx.clone(), echo).await;
    client.write_all(b"hello redirect").await.unwrap();
    let mut buf = [0u8; 14];
    client.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"hello redirect");
    drop(client);
    for _ in 0..50 {
        if ctx.telemetry.snapshot(10).closed_connections == 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let snap = ctx.telemetry.snapshot(10);
    assert_eq!(snap.closed_connections, 1);
    assert!(snap.direct_up_bytes >= 14 && snap.direct_down_bytes >= 14);
}

#[tokio::test]
async fn disconnecting_a_live_flow_cuts_the_relay() {
    let ctx = ctx(RuleAction::Direct);
    ctx.protection.store(Arc::new(AdvancedProtectionConfig {
        handle_direct_connections: true,
        ..Default::default()
    }));
    let echo = echo_server().await;
    let mut client = redirected_pair(ctx.clone(), echo).await;
    client.write_all(b"ping").await.unwrap();
    let mut reply = [0u8; 4];
    client.read_exact(&mut reply).await.unwrap();

    assert_eq!(ctx.telemetry.close_process_connections(42), 1);
    let ended = tokio::time::timeout(std::time::Duration::from_secs(5), client.read(&mut reply))
        .await
        .expect("the relay must end once disconnected");
    assert!(matches!(ended, Ok(0) | Err(_)));
}

#[tokio::test]
async fn blocked_tcp_is_reset_and_never_dials() {
    let ctx = ctx(RuleAction::Block);
    let echo = echo_server().await;
    let mut client = redirected_pair(ctx.clone(), echo).await;
    let mut buf = [0u8; 4];
    let read = client.read(&mut buf).await;
    assert!(matches!(read, Ok(0) | Err(_)));
    assert_eq!(ctx.telemetry.snapshot(10).blocked_connections, 1);
}

#[tokio::test]
async fn missing_proxy_node_blocks_instead_of_going_direct() {
    let ctx = ctx(RuleAction::Proxy("gone".into()));
    let flow = Intercepted {
        src: "127.0.0.1:5000".parse().unwrap(),
        dst: "127.0.0.1:9".parse().unwrap(),
        domain: None,
        owner: None,
        local: None,
    };
    assert!(relay()
        .decide(&ctx, &flow, None, TransportProtocol::Tcp)
        .is_none());
    assert_eq!(ctx.telemetry.snapshot(10).blocked_connections, 1);
}

/// Everything goes direct except what `rule` names.
fn ctx_with(rule: proxyfilter_core::RoutingRule) -> Arc<EngineContext> {
    let ctx = ctx(RuleAction::Direct);
    ctx.rules
        .hot_reload(vec![rule], Vec::new(), RuleAction::Direct);
    ctx
}

fn block_domain(pattern: &str) -> proxyfilter_core::RoutingRule {
    proxyfilter_core::RoutingRule {
        id: "d".into(),
        name: "d".into(),
        enabled: true,
        domains: vec![pattern.into()],
        action: RuleAction::Block,
        ..Default::default()
    }
}

#[tokio::test]
async fn a_domain_rule_decides_by_the_name_in_the_first_bytes() {
    let ctx = ctx_with(block_domain("*.blocked.test"));
    let echo = echo_server().await;
    let ask = |host: &str| format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n");

    let mut client = redirected_pair(ctx.clone(), echo).await;
    let hello = ask("www.blocked.test");
    client.write_all(hello.as_bytes()).await.unwrap();
    let mut buf = [0u8; 256];
    assert!(matches!(client.read(&mut buf).await, Ok(0) | Err(_)));
    let snap = ctx.telemetry.snapshot(10);
    assert_eq!(snap.blocked_connections, 1);
    assert_eq!(snap.recent_connections[0].dst_host, "www.blocked.test");

    // Another name goes through, with the bytes that were looked at.
    let mut client = redirected_pair(ctx.clone(), echo).await;
    let hello = ask("www.fine.test");
    client.write_all(hello.as_bytes()).await.unwrap();
    let mut got = vec![0u8; hello.len()];
    client.read_exact(&mut got).await.unwrap();
    assert_eq!(got, hello.as_bytes());
    assert_eq!(ctx.telemetry.snapshot(10).blocked_connections, 1);
}

#[tokio::test]
async fn an_app_that_waits_for_the_server_is_not_held_up() {
    let ctx = ctx_with(block_domain("*.blocked.test"));
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut client = redirected_pair(ctx, server.local_addr().unwrap()).await;
    let greet = async {
        let (mut sock, _) = server.accept().await.unwrap();
        sock.write_all(b"220 hi").await.unwrap();
        sock
    };
    let mut buf = [0u8; 6];
    let both = async { tokio::join!(greet, client.read_exact(&mut buf)).1.unwrap() };
    let wait = std::time::Duration::from_secs(5);
    tokio::time::timeout(wait, both).await.unwrap();
    assert_eq!(&buf, b"220 hi");
}

#[tokio::test]
async fn a_broken_upstream_reaches_the_app_as_a_reset() {
    let ctx = ctx(RuleAction::Direct);
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut client = redirected_pair(ctx, server.local_addr().unwrap()).await;
    let (mut sock, _) = server.accept().await.unwrap();
    sock.write_all(b"part").await.unwrap();
    let mut buf = [0u8; 4];
    client.read_exact(&mut buf).await.unwrap();
    reset(&sock);
    drop(sock);
    let err = client.read(&mut buf).await.unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::ConnectionReset);
}

#[test]
fn slots_respect_the_limit_and_free_on_drop() {
    let slots = Slots::new();
    let a = slots.try_take(2).unwrap();
    let _b = slots.try_take(2).unwrap();
    assert!(slots.try_take(2).is_none());
    drop(a);
    assert!(slots.try_take(2).is_some());
}

#[tokio::test]
async fn a_udp_rule_reload_cannot_reuse_the_old_direct_session() {
    use super::udp::{ReturnPath, ReturnSink, UdpHub};
    struct Discard;
    impl ReturnSink for Discard {
        fn send(&mut self, _: &[u8]) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl ReturnPath for Discard {
        fn open(&self, _: &Intercepted) -> std::io::Result<Box<dyn ReturnSink>> {
            Ok(Box::new(Discard))
        }
    }
    let app = ctx(RuleAction::Direct);
    let mut hub = UdpHub::new(relay(), Arc::new(Discard));
    let listener = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let rt = tokio::runtime::Handle::current();
    let flow = Intercepted {
        src: "127.0.0.1:59101".parse().unwrap(),
        dst: listener.local_addr().unwrap(),
        domain: None,
        owner: Some(RunningProcessInfo {
            pid: 42,
            name: "fixture".into(),
            path: String::new(),
            is_proxy_core: false,
        }),
        local: None,
    };
    hub.dispatch(&app, flow.clone(), vec![42], &rt);
    let mut bytes = [0; 8];
    let n = tokio::time::timeout(std::time::Duration::from_secs(2), listener.recv(&mut bytes))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&bytes[..n], &[42]);
    app.rules
        .hot_reload(Vec::new(), Vec::new(), RuleAction::Block);
    hub.dispatch(&app, flow.clone(), vec![52], &rt);
    assert_eq!(app.telemetry.snapshot(10).blocked_connections, 1);
    // The refusal is remembered briefly, so a blocked stream is not decided
    // (and its app not looked up) again for every datagram.
    assert_eq!(hub.len(), 1);
    hub.dispatch(&app, flow, vec![62], &rt);
    assert_eq!(app.telemetry.snapshot(10).blocked_connections, 1);
    assert!(tokio::time::timeout(
        std::time::Duration::from_millis(200),
        listener.recv(&mut bytes)
    )
    .await
    .is_err());
}

#[tokio::test]
async fn an_unknown_udp_sender_is_identified_off_the_receive_loop() {
    use super::udp::{ReturnPath, ReturnSink, UdpHub};
    struct Discard;
    impl ReturnSink for Discard {
        fn send(&mut self, _: &[u8]) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl ReturnPath for Discard {
        fn open(&self, _: &Intercepted) -> std::io::Result<Box<dyn ReturnSink>> {
            Ok(Box::new(Discard))
        }
    }
    let app = ctx(RuleAction::Direct);
    let mut hub = UdpHub::new(relay(), Arc::new(Discard));
    let listener = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let rt = tokio::runtime::Handle::current();
    let flow = Intercepted {
        src: "127.0.0.1:59102".parse().unwrap(),
        dst: listener.local_addr().unwrap(),
        domain: None,
        owner: None,
        local: None,
    };
    // Datagrams sent before the lookup finishes are kept and delivered in order.
    for b in [1u8, 2, 3] {
        hub.dispatch(&app, flow.clone(), vec![b], &rt);
    }
    let mut bytes = [0; 8];
    for b in [1u8, 2, 3] {
        let n = tokio::time::timeout(std::time::Duration::from_secs(5), listener.recv(&mut bytes))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&bytes[..n], &[b]);
    }
    hub.dispatch(&app, flow, vec![4], &rt);
    let n = tokio::time::timeout(std::time::Duration::from_secs(2), listener.recv(&mut bytes))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&bytes[..n], &[4]);
    assert_eq!(app.telemetry.snapshot(10).total_connections, 1);
}
