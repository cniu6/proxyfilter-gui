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
        .decide(&ctx, &flow, TransportProtocol::Tcp)
        .is_none());
    assert_eq!(ctx.telemetry.snapshot(10).blocked_connections, 1);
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
