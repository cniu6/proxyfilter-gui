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

#[tokio::test]
async fn unrelated_udp_rule_reload_preserves_existing_session() {
    use super::udp::{ReturnPath, ReturnSink, UdpHub};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CountingPath(Arc<AtomicUsize>);
    struct Discard;
    impl ReturnSink for Discard {
        fn send(&mut self, _: &[u8]) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl ReturnPath for CountingPath {
        fn open(&self, _: &Intercepted) -> std::io::Result<Box<dyn ReturnSink>> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(Box::new(Discard))
        }
    }

    let opens = Arc::new(AtomicUsize::new(0));
    let app = ctx(RuleAction::Direct);
    let mut hub = UdpHub::new(relay(), Arc::new(CountingPath(Arc::clone(&opens))));
    let listener = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let rt = tokio::runtime::Handle::current();
    let flow = Intercepted {
        src: "127.0.0.1:59111".parse().unwrap(),
        dst: listener.local_addr().unwrap(),
        domain: None,
        owner: Some(RunningProcessInfo {
            pid: 42,
            name: "game".into(),
            path: String::new(),
            is_proxy_core: false,
        }),
        local: None,
    };

    hub.dispatch(&app, flow.clone(), b"ping-1".to_vec(), &rt);
    let mut buf = [0u8; 32];
    let (n, first_peer) = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        listener.recv_from(&mut buf),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(&buf[..n], b"ping-1");
    assert_eq!(opens.load(Ordering::Relaxed), 1);

    // Hot-reload an unrelated blocking rule; the existing session must stay intact.
    let unrelated = proxyfilter_core::RoutingRule {
        id: "unrelated".into(),
        name: "unrelated".into(),
        enabled: true,
        cidrs: vec!["198.51.100.0/24".into()],
        action: RuleAction::Block,
        ..Default::default()
    };
    app.rules
        .hot_reload(vec![unrelated], Vec::new(), RuleAction::Direct);

    hub.dispatch(&app, flow, b"ping-2".to_vec(), &rt);
    let (n, second_peer) = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        listener.recv_from(&mut buf),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(&buf[..n], b"ping-2");
    assert_eq!(
        second_peer, first_peer,
        "upstream UDP socket must not be rebuilt on unrelated reload"
    );
    assert_eq!(opens.load(Ordering::Relaxed), 1);
    assert_eq!(app.telemetry.snapshot(10).total_connections, 1);
}

#[tokio::test]
async fn selective_rule_block_and_inplace_protection_evict_only_affected_udp_sessions() {
    use super::udp::{ReturnPath, ReturnSink, UdpHub};
    use proxyfilter_core::{RuleSource, UdpPolicy};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CountingPath(Arc<AtomicUsize>);
    struct Discard;
    impl ReturnSink for Discard {
        fn send(&mut self, _: &[u8]) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl ReturnPath for CountingPath {
        fn open(&self, _: &Intercepted) -> std::io::Result<Box<dyn ReturnSink>> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(Box::new(Discard))
        }
    }

    let opens = Arc::new(AtomicUsize::new(0));
    let app = ctx(RuleAction::Direct);
    app.protection.store(Arc::new(AdvancedProtectionConfig {
        handle_direct_connections: true,
        ..Default::default()
    }));
    let mut hub = UdpHub::new(relay(), Arc::new(CountingPath(Arc::clone(&opens))));
    let listener_a = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let listener_b = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let rt = tokio::runtime::Handle::current();
    let owner = Some(RunningProcessInfo {
        pid: 77,
        name: "client".into(),
        path: String::new(),
        is_proxy_core: false,
    });
    let flow_a = Intercepted {
        src: "127.0.0.1:59121".parse().unwrap(),
        dst: listener_a.local_addr().unwrap(),
        domain: None,
        owner: owner.clone(),
        local: None,
    };
    let flow_b = Intercepted {
        src: "127.0.0.1:59122".parse().unwrap(),
        dst: listener_b.local_addr().unwrap(),
        domain: None,
        owner,
        local: None,
    };

    hub.dispatch(&app, flow_a.clone(), b"a1".to_vec(), &rt);
    hub.dispatch(&app, flow_b.clone(), b"b1".to_vec(), &rt);
    let mut buf = [0u8; 32];
    let (na, _) = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        listener_a.recv_from(&mut buf),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(&buf[..na], b"a1");
    let (nb, peer_b_before) = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        listener_b.recv_from(&mut buf),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(&buf[..nb], b"b1");
    assert_eq!(opens.load(Ordering::Relaxed), 2);

    // Block only listener_a's port: flow_a must be evicted while flow_b stays alive.
    let block_a = proxyfilter_core::RoutingRule {
        id: "block-a".into(),
        name: "block-a".into(),
        enabled: true,
        ports: vec![listener_a.local_addr().unwrap().port().to_string()],
        action: RuleAction::Block,
        ..Default::default()
    };
    app.rules
        .hot_reload(vec![block_a], Vec::new(), RuleAction::Direct);

    hub.dispatch(&app, flow_a, b"a2".to_vec(), &rt);
    hub.dispatch(&app, flow_b.clone(), b"b2".to_vec(), &rt);
    let (nb, peer_b_after) = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        listener_b.recv_from(&mut buf),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(&buf[..nb], b"b2");
    assert_eq!(
        peer_b_after, peer_b_before,
        "unaffected direct UDP session must survive single-rule block reload"
    );
    assert_eq!(opens.load(Ordering::Relaxed), 2);
    assert!(tokio::time::timeout(
        std::time::Duration::from_millis(200),
        listener_a.recv_from(&mut buf)
    )
    .await
    .is_err());
    assert_eq!(app.telemetry.snapshot(10).blocked_connections, 1);

    // Now store BlockAllUdpOnRuleMatch in place (without touching rules.version):
    // flow_b must be evicted immediately and recorded under RuleSource::UdpPolicy.
    app.protection.store(Arc::new(AdvancedProtectionConfig {
        handle_direct_connections: true,
        udp_policy: UdpPolicy::BlockAllUdpOnRuleMatch,
        ..Default::default()
    }));
    hub.dispatch(&app, flow_b, b"b3".to_vec(), &rt);
    assert!(tokio::time::timeout(
        std::time::Duration::from_millis(200),
        listener_b.recv_from(&mut buf)
    )
    .await
    .is_err());
    let snap = app.telemetry.snapshot(10);
    assert_eq!(snap.blocked_connections, 2);
    let policy_record = snap
        .recent_connections
        .iter()
        .find(|rec| rec.rule_source == RuleSource::UdpPolicy)
        .expect("UDP policy rejection must be attributed to RuleSource::UdpPolicy");
    assert!(
        policy_record.rule_name.contains("BlockAllUdpOnRuleMatch"),
        "unexpected rule_name: {}",
        policy_record.rule_name
    );
}

#[tokio::test]
async fn udp_443_policy_rejection_notes_non_quic_payload_and_attributes_udp_policy() {
    use super::udp::{ReturnPath, ReturnSink, UdpHub};
    use proxyfilter_core::{QuicFallbackPolicy, RuleSource};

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
    app.protection.store(Arc::new(AdvancedProtectionConfig {
        handle_direct_connections: true,
        ..Default::default()
    }));
    app.dns_cfg.store(Arc::new(DnsAndLeakConfig {
        quic_policy: QuicFallbackPolicy::DropUdp443ToForceTcp,
        ..Default::default()
    }));
    let mut hub = UdpHub::new(relay(), Arc::new(Discard));
    let rt = tokio::runtime::Handle::current();
    let owner = Some(RunningProcessInfo {
        pid: 88,
        name: "mcbe".into(),
        path: String::new(),
        is_proxy_core: false,
    });

    // STUN Binding Request and DTLS ClientHello on UDP:443 must pass through.
    let stun_flow = Intercepted {
        src: "127.0.0.1:59131".parse().unwrap(),
        dst: "127.0.0.1:443".parse().unwrap(),
        domain: None,
        owner: owner.clone(),
        local: None,
    };
    hub.dispatch(&app, stun_flow, vec![0x00, 0x01, 0x00, 0x00, 0x21], &rt);

    let dtls_flow = Intercepted {
        src: "127.0.0.1:59133".parse().unwrap(),
        dst: "127.0.0.1:443".parse().unwrap(),
        domain: None,
        owner: owner.clone(),
        local: None,
    };
    hub.dispatch(&app, dtls_flow, vec![0x16, 0xfe, 0xfd, 0x00, 0x00], &rt);

    // QUIC Long Header on UDP:443 must be blocked with RuleSource::UdpPolicy.
    let quic_flow = Intercepted {
        src: "127.0.0.1:59132".parse().unwrap(),
        dst: "127.0.0.1:443".parse().unwrap(),
        domain: None,
        owner,
        local: None,
    };
    hub.dispatch(&app, quic_flow, vec![0xc0, 0x00, 0x00, 0x00, 0x01], &rt);

    let snap = app.telemetry.snapshot(10);
    assert_eq!(snap.blocked_connections, 1);
    assert_eq!(
        snap.recent_connections
            .iter()
            .filter(|rec| rec.rule_source == RuleSource::UdpPolicy)
            .count(),
        1
    );
    let logs = app.telemetry.mem_logs().snapshot("", None, 10);
    let policy_logs: Vec<&str> = logs
        .entries
        .iter()
        .map(|entry| entry.message.as_str())
        .filter(|msg| msg.contains("DropUdp443ToForceTcp"))
        .collect();
    assert_eq!(policy_logs.len(), 1);
}

#[tokio::test]
async fn dead_udp_sessions_are_swept_automatically_after_idle_timeout() {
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
    app.dns_cfg.store(Arc::new(DnsAndLeakConfig {
        udp_session_timeout_secs: 1,
        ..Default::default()
    }));
    let mut hub = UdpHub::new(relay(), Arc::new(Discard));
    hub.set_sweep_interval(std::time::Duration::from_millis(50));
    let listener_1 = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let listener_2 = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let rt = tokio::runtime::Handle::current();
    let owner = Some(RunningProcessInfo {
        pid: 99,
        name: "idle".into(),
        path: String::new(),
        is_proxy_core: false,
    });
    let flow_1 = Intercepted {
        src: "127.0.0.1:59141".parse().unwrap(),
        dst: listener_1.local_addr().unwrap(),
        domain: None,
        owner: owner.clone(),
        local: None,
    };
    hub.dispatch(&app, flow_1, b"hello".to_vec(), &rt);
    let mut buf = [0u8; 16];
    let n = tokio::time::timeout(std::time::Duration::from_secs(2), listener_1.recv(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&buf[..n], b"hello");
    assert_eq!(hub.len(), 1);

    // Wait for flow_1's upstream UDP relay to exit on its 1-second idle timeout.
    for _ in 0..80 {
        if app.telemetry.snapshot(10).closed_connections >= 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(app.telemetry.snapshot(10).closed_connections, 1);

    // After the sweep interval, dispatching an unrelated flow sweeps the dead slot
    // without waiting for MAX_UDP_SESSIONS.
    tokio::time::sleep(std::time::Duration::from_millis(60)).await;
    let flow_2 = Intercepted {
        src: "127.0.0.1:59142".parse().unwrap(),
        dst: listener_2.local_addr().unwrap(),
        domain: None,
        owner,
        local: None,
    };
    hub.dispatch(&app, flow_2, b"fresh".to_vec(), &rt);
    let n = tokio::time::timeout(std::time::Duration::from_secs(2), listener_2.recv(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&buf[..n], b"fresh");
    assert_eq!(
        hub.len(),
        1,
        "expired dead session should have been swept on dispatch"
    );
}

#[tokio::test]
async fn udp_return_sink_tolerates_transient_errors_and_logs_fatal_exit() {
    use super::udp::{ReturnPath, ReturnSink, UdpHub};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FlakySink {
        calls: Arc<AtomicUsize>,
        delivered: tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    }
    impl ReturnSink for FlakySink {
        fn send(&mut self, payload: &[u8]) -> std::io::Result<()> {
            match self.calls.fetch_add(1, Ordering::Relaxed) {
                0 => Err(std::io::Error::from(std::io::ErrorKind::ConnectionReset)),
                1 => {
                    let _ = self.delivered.send(payload.to_vec());
                    Ok(())
                }
                _ => Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe)),
            }
        }
    }
    struct FlakyPath {
        calls: Arc<AtomicUsize>,
        delivered: tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    }
    impl ReturnPath for FlakyPath {
        fn open(&self, _: &Intercepted) -> std::io::Result<Box<dyn ReturnSink>> {
            Ok(Box::new(FlakySink {
                calls: Arc::clone(&self.calls),
                delivered: self.delivered.clone(),
            }))
        }
    }

    let app = ctx(RuleAction::Direct);
    let calls = Arc::new(AtomicUsize::new(0));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut hub = UdpHub::new(
        relay(),
        Arc::new(FlakyPath {
            calls: Arc::clone(&calls),
            delivered: tx,
        }),
    );

    let echo = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let echo_addr = echo.local_addr().unwrap();
    tokio::spawn(async move {
        let mut buf = [0u8; 64];
        while let Ok((n, peer)) = echo.recv_from(&mut buf).await {
            let _ = echo.send_to(&buf[..n], peer).await;
        }
    });

    let rt = tokio::runtime::Handle::current();
    let flow = Intercepted {
        src: "127.0.0.1:59151".parse().unwrap(),
        dst: echo_addr,
        domain: None,
        owner: Some(RunningProcessInfo {
            pid: 55,
            name: "echo".into(),
            path: String::new(),
            is_proxy_core: false,
        }),
        local: None,
    };

    hub.dispatch(&app, flow.clone(), b"first".to_vec(), &rt);
    hub.dispatch(&app, flow.clone(), b"second".to_vec(), &rt);
    let got = tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .expect("second reply must still be delivered after transient error");
    assert_eq!(got, b"second");

    // Third reply hits fatal BrokenPipe and logs before exiting the reply loop.
    hub.dispatch(&app, flow, b"third".to_vec(), &rt);
    for _ in 0..40 {
        let logs = app.telemetry.mem_logs().snapshot("", None, 10);
        if logs
            .entries
            .iter()
            .any(|e| e.message.contains("return path closed"))
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    let logs = app.telemetry.mem_logs().snapshot("", None, 10);
    assert!(
        logs.entries
            .iter()
            .any(|e| e.message.contains("return path transient error")),
        "expected transient return-path diagnostic log: {:?}",
        logs.entries
    );
    assert!(
        logs.entries
            .iter()
            .any(|e| e.message.contains("return path closed")),
        "expected fatal return-path diagnostic log: {:?}",
        logs.entries
    );
}

#[tokio::test]
async fn load_balance_udp_session_survives_unrelated_reload_and_evicts_when_unhealthy() {
    use super::udp::{ReturnPath, ReturnSink, UdpHub};
    use proxyfilter_core::{ProxyGroup, ProxyGroupStrategy, ProxyNode, ProxyProtocol};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::UdpSocket;

    struct CountingPath(Arc<AtomicUsize>);
    struct Discard;
    impl ReturnSink for Discard {
        fn send(&mut self, _: &[u8]) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl ReturnPath for CountingPath {
        fn open(&self, _: &Intercepted) -> std::io::Result<Box<dyn ReturnSink>> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(Box::new(Discard))
        }
    }

    async fn mock_socks5_udp() -> (
        SocketAddr,
        Arc<AtomicUsize>,
        tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>,
    ) {
        let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let tcp_addr = tcp.local_addr().unwrap();
        let udp = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let udp_port = udp.local_addr().unwrap().port();
        let accepts = Arc::new(AtomicUsize::new(0));
        let accepts_bg = Arc::clone(&accepts);
        let (pkt_tx, pkt_rx) = tokio::sync::mpsc::unbounded_channel();

        let udp_bg = Arc::clone(&udp);
        tokio::spawn(async move {
            let mut buf = [0u8; 2048];
            while let Ok((n, _peer)) = udp_bg.recv_from(&mut buf).await {
                // Standard IPv4 SOCKS5 UDP header is 10 bytes: RSV(2)+FRAG(1)+ATYP(1)+IP(4)+PORT(2).
                if n >= 10 && buf[3] == 0x01 {
                    let _ = pkt_tx.send(buf[10..n].to_vec());
                }
            }
        });
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = tcp.accept().await {
                accepts_bg.fetch_add(1, Ordering::Relaxed);
                tokio::spawn(async move {
                    let mut hdr = [0u8; 3];
                    if sock.read_exact(&mut hdr).await.is_err() {
                        return;
                    }
                    if sock.write_all(&[0x05, 0x00]).await.is_err() {
                        return;
                    }
                    let mut req = [0u8; 10];
                    if sock.read_exact(&mut req).await.is_err() {
                        return;
                    }
                    let [hi, lo] = udp_port.to_be_bytes();
                    let reply = [0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, hi, lo];
                    if sock.write_all(&reply).await.is_err() {
                        return;
                    }
                    let mut drain = [0u8; 16];
                    let _ = sock.read(&mut drain).await;
                });
            }
        });
        (tcp_addr, accepts, pkt_rx)
    }

    fn socks_node(id: &str, addr: SocketAddr, healthy: bool) -> ProxyNode {
        ProxyNode {
            ipsec_psk: None,
            id: id.into(),
            name: id.into(),
            protocol: ProxyProtocol::Socks5,
            host: addr.ip().to_string(),
            port: addr.port(),
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            tls_fragment: false,
            supports_udp: true,
            bind_nic_id: None,
            dns: Vec::new(),
            tags: Vec::new(),
            latency_ms: Some(15),
            healthy,
        }
    }

    let (addr1, accepts1, mut rx1) = mock_socks5_udp().await;
    let (addr2, accepts2, mut rx2) = mock_socks5_udp().await;
    let group = ProxyGroup {
        id: "lb".into(),
        name: "lb".into(),
        strategy: ProxyGroupStrategy::LoadBalance,
        members: vec!["n1".into(), "n2".into()],
        ..Default::default()
    };

    let app = ctx(RuleAction::Direct);
    app.rules.hot_reload_with_policy(
        Vec::new(),
        vec![socks_node("n1", addr1, true), socks_node("n2", addr2, true)],
        vec![group.clone()],
        RuleAction::Proxy("lb".into()),
        Default::default(),
    );

    let opens = Arc::new(AtomicUsize::new(0));
    let mut hub = UdpHub::new(relay(), Arc::new(CountingPath(Arc::clone(&opens))));
    let rt = tokio::runtime::Handle::current();
    let owner = Some(RunningProcessInfo {
        pid: 66,
        name: "lb-app".into(),
        path: String::new(),
        is_proxy_core: false,
    });
    let flow_1 = Intercepted {
        src: "127.0.0.1:59161".parse().unwrap(),
        dst: "203.0.113.10:19132".parse().unwrap(),
        domain: None,
        owner: owner.clone(),
        local: None,
    };
    let flow_2 = Intercepted {
        src: "127.0.0.1:59162".parse().unwrap(),
        dst: "203.0.113.11:19132".parse().unwrap(),
        domain: None,
        owner,
        local: None,
    };

    // Round-robin assigns flow_1 -> n1 and flow_2 -> n2.
    hub.dispatch(&app, flow_1, b"f1-a".to_vec(), &rt);
    assert_eq!(
        tokio::time::timeout(std::time::Duration::from_secs(2), rx1.recv())
            .await
            .unwrap()
            .unwrap(),
        b"f1-a"
    );
    hub.dispatch(&app, flow_2.clone(), b"f2-a".to_vec(), &rt);
    assert_eq!(
        tokio::time::timeout(std::time::Duration::from_secs(2), rx2.recv())
            .await
            .unwrap()
            .unwrap(),
        b"f2-a"
    );
    assert_eq!(accepts1.load(Ordering::Relaxed), 1);
    assert_eq!(accepts2.load(Ordering::Relaxed), 1);
    assert_eq!(opens.load(Ordering::Relaxed), 2);

    // Reload an unrelated rule: preview returns member 0 (n1), yet flow_2 bound
    // to healthy member n2 must remain alive on n2 without rebuilding.
    let unrelated = proxyfilter_core::RoutingRule {
        id: "unrelated-lb".into(),
        name: "unrelated-lb".into(),
        enabled: true,
        cidrs: vec!["198.51.100.0/24".into()],
        action: RuleAction::Block,
        ..Default::default()
    };
    app.rules.hot_reload_with_policy(
        vec![unrelated.clone()],
        vec![socks_node("n1", addr1, true), socks_node("n2", addr2, true)],
        vec![group.clone()],
        RuleAction::Proxy("lb".into()),
        Default::default(),
    );
    hub.dispatch(&app, flow_2.clone(), b"f2-b".to_vec(), &rt);
    assert_eq!(
        tokio::time::timeout(std::time::Duration::from_secs(2), rx2.recv())
            .await
            .unwrap()
            .unwrap(),
        b"f2-b"
    );
    assert_eq!(accepts2.load(Ordering::Relaxed), 1);
    assert_eq!(opens.load(Ordering::Relaxed), 2);

    // Mark n2 unhealthy while n1 stays healthy: flow_2 must be evicted and
    // re-opened onto healthy member n1.
    app.rules.hot_reload_with_policy(
        vec![unrelated],
        vec![
            socks_node("n1", addr1, true),
            socks_node("n2", addr2, false),
        ],
        vec![group],
        RuleAction::Proxy("lb".into()),
        Default::default(),
    );
    hub.dispatch(&app, flow_2, b"f2-c".to_vec(), &rt);
    assert_eq!(
        tokio::time::timeout(std::time::Duration::from_secs(2), rx1.recv())
            .await
            .unwrap()
            .unwrap(),
        b"f2-c"
    );
    assert_eq!(accepts1.load(Ordering::Relaxed), 2);
    assert_eq!(opens.load(Ordering::Relaxed), 3);
}
