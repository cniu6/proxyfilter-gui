use super::bridge;
use super::wire::{self, Endpoint, Header, KIND_TCP, KIND_UDP, TOKEN_LEN};
use super::RELAY;
use crate::transparent::tests::{ctx, echo_server, echo_server_on};
use crate::EngineContext;
use arc_swap::ArcSwap;
use proxyfilter_core::RuleAction;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::watch;

const TOKEN: [u8; TOKEN_LEN] = [0x5a; TOKEN_LEN];

/// Start a bridge; returns its port and the shutdown sender.
async fn bridge_for(ctx: Arc<EngineContext>) -> (SocketAddr, watch::Sender<bool>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop_tx, stop_rx) = watch::channel(false);
    let ctx = Arc::new(ArcSwap::new(ctx));
    tokio::spawn(bridge::serve(listener, TOKEN, ctx, RELAY, stop_rx));
    (addr, stop_tx)
}

/// A real process that is not this one: the extension never hands over our
/// own flows, and the engines send those direct.
fn other_pid() -> u32 {
    std::os::unix::process::parent_id()
}

/// Pretend to be the extension handing over one flow of another process.
async fn open_flow(
    bridge: SocketAddr,
    token: [u8; TOKEN_LEN],
    kind: u8,
    dst: Endpoint,
) -> TcpStream {
    let mut sock = TcpStream::connect(bridge).await.unwrap();
    let header = Header {
        token,
        kind,
        pid: other_pid(),
        path: String::new(),
        src: Endpoint::Addr("192.0.2.7:50123".parse().unwrap()),
        dst,
    };
    sock.write_all(&header.encode().unwrap()).await.unwrap();
    sock
}

async fn closed_without_data(mut sock: TcpStream) -> bool {
    let mut buf = [0u8; 8];
    matches!(
        tokio::time::timeout(Duration::from_secs(5), sock.read(&mut buf)).await,
        Ok(Ok(0) | Err(_))
    )
}

#[tokio::test]
async fn tcp_flow_is_relayed_and_attributed_to_the_extension_pid() {
    let ctx = ctx(RuleAction::Direct);
    let (bridge, _stop) = bridge_for(ctx.clone()).await;
    let echo = echo_server().await;
    let mut flow = open_flow(bridge, TOKEN, KIND_TCP, Endpoint::Addr(echo)).await;
    flow.write_all(b"through the extension").await.unwrap();
    let mut buf = [0u8; 21];
    flow.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"through the extension");
    let snapshot = ctx.telemetry.snapshot(10);
    let row = snapshot.recent_connections.first().expect("flow recorded");
    assert_eq!(row.pid, other_pid());
    assert!(!row.process_name.is_empty() && row.process_name != "ne-client");
}

#[tokio::test]
async fn host_name_destinations_are_resolved() {
    let ctx = ctx(RuleAction::Direct);
    let (bridge, _stop) = bridge_for(ctx).await;
    // Listen where "localhost" resolves first here: ::1 on some hosts.
    let first = tokio::net::lookup_host(("localhost", 0))
        .await
        .unwrap()
        .next()
        .unwrap();
    let echo = echo_server_on(first).await;
    let mut flow = open_flow(
        bridge,
        TOKEN,
        KIND_TCP,
        Endpoint::Host("localhost".into(), echo.port()),
    )
    .await;
    flow.write_all(b"by name").await.unwrap();
    let mut buf = [0u8; 7];
    flow.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"by name");
}

#[tokio::test]
async fn wrong_token_and_blocked_flows_are_closed_without_dialing() {
    let echo = echo_server().await;
    let (bridge, _stop) = bridge_for(ctx(RuleAction::Direct)).await;
    let forged = open_flow(bridge, [1; TOKEN_LEN], KIND_TCP, Endpoint::Addr(echo)).await;
    assert!(closed_without_data(forged).await);

    let blocking = ctx(RuleAction::Block);
    let (bridge, _stop2) = bridge_for(blocking.clone()).await;
    let flow = open_flow(bridge, TOKEN, KIND_TCP, Endpoint::Addr(echo)).await;
    assert!(closed_without_data(flow).await);
    assert_eq!(blocking.telemetry.snapshot(10).blocked_connections, 1);
}

#[tokio::test]
async fn udp_datagrams_come_back_from_their_destination() {
    let echo = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let echo_addr = echo.local_addr().unwrap();
    tokio::spawn(async move {
        let mut buf = [0u8; 1500];
        while let Ok((n, from)) = echo.recv_from(&mut buf).await {
            let _ = echo.send_to(&buf[..n], from).await;
        }
    });
    let (bridge, _stop) = bridge_for(ctx(RuleAction::Direct)).await;
    let mut flow = open_flow(bridge, TOKEN, KIND_UDP, Endpoint::None).await;
    let dst = Endpoint::Addr(echo_addr);
    flow.write_all(&wire::frame(&dst, b"datagram one").unwrap())
        .await
        .unwrap();
    let (from, payload) = tokio::time::timeout(Duration::from_secs(5), wire::read_frame(&mut flow))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(from, dst);
    assert_eq!(payload, b"datagram one");
}

#[test]
fn tokens_are_random() {
    assert_ne!(super::new_token().unwrap(), super::new_token().unwrap());
}

#[tokio::test]
async fn udp_bridge_adopts_new_policy_for_an_existing_association() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let local = listener.local_addr().unwrap();
    let current = Arc::new(ArcSwap::from(ctx(RuleAction::Direct)));
    let (_stop, rx) = watch::channel(false);
    tokio::spawn(bridge::serve(listener, TOKEN, current.clone(), RELAY, rx));
    let sink = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let dst = Endpoint::Addr(sink.local_addr().unwrap());
    let mut stream = open_flow(local, TOKEN, KIND_UDP, Endpoint::None).await;
    let datagram = wire::frame(&dst, b"hello").unwrap();
    stream.write_all(&datagram).await.unwrap();
    let mut buf = [0; 16];
    let n = tokio::time::timeout(Duration::from_secs(3), sink.recv(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&buf[..n], b"hello");
    let blocked = ctx(RuleAction::Block);
    current.store(blocked.clone());
    stream.write_all(&datagram).await.unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while blocked.telemetry.snapshot(5).blocked_connections == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(matches!(sink.try_recv(&mut buf),Err(e) if e.kind()==std::io::ErrorKind::WouldBlock));
}

#[tokio::test]
async fn blocked_domain_matches_domain_rule_without_local_dns_lookup() {
    use proxyfilter_core::{
        AdvancedProtectionConfig, DnsAndLeakConfig, NicMissingPolicy, RoutingRule, RuleEngine,
        TelemetryStore, TransportProtocol,
    };
    let rule = RoutingRule {
        id: "block-dom".into(),
        name: "block secret domain".into(),
        enabled: true,
        priority: 1,
        processes: vec![],
        domains: vec!["*.blocked.invalid".into()],
        cidrs: vec![],
        ports: vec![],
        protocol: TransportProtocol::Any,
        action: RuleAction::Block,
        via_nic: None,
        nic_missing_policy: NicMissingPolicy::Block,
        udp_action: None,
        udp_egress: None,
        match_any_host: false,
        hit_count: 0,
        group: None,
        tags: vec![],
    };
    let engine_ctx = Arc::new(EngineContext {
        rules: Arc::new(RuleEngine::new(vec![rule], vec![], RuleAction::Direct)),
        telemetry: Arc::new(TelemetryStore::new()),
        loop_guard: Arc::new(crate::LoopGuard::new()),
        dns_cfg: Arc::new(ArcSwap::from_pointee(DnsAndLeakConfig::default())),
        protection: Arc::new(ArcSwap::from_pointee(AdvancedProtectionConfig::default())),
        mixed_listen_addr: "127.0.0.1:0".into(),
        tun_name: String::new(),
        tun_mtu: 1500,
        tun_ipv6: false,
        port: None,
        stack: Default::default(),
    });
    let (bridge, _stop) = bridge_for(engine_ctx.clone()).await;
    // `.invalid` is guaranteed NXDOMAIN (RFC 2606): resolving before `decide`
    // would drop the flow with 0 blocked_connections instead of matching `domains`.
    let flow = open_flow(
        bridge,
        TOKEN,
        KIND_TCP,
        Endpoint::Host("api.blocked.invalid".into(), 443),
    )
    .await;
    assert!(closed_without_data(flow).await);
    let snap = engine_ctx.telemetry.snapshot(10);
    assert_eq!(snap.blocked_connections, 1);
    assert_eq!(snap.recent_connections[0].dst_host, "api.blocked.invalid");
}

#[tokio::test]
async fn proxied_domain_forwards_unresolvable_hostname_to_socks5_upstream() {
    use proxyfilter_core::{
        AdvancedProtectionConfig, DnsAndLeakConfig, NicMissingPolicy, ProxyNode, ProxyProtocol,
        RoutingRule, RuleEngine, TelemetryStore, TransportProtocol,
    };
    let socks_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let socks_addr = socks_listener.local_addr().unwrap();
    let (seen_tx, seen_rx) = tokio::sync::oneshot::channel::<(String, u16)>();
    tokio::spawn(async move {
        let (mut s, _) = socks_listener.accept().await.unwrap();
        let mut greet = [0u8; 3];
        s.read_exact(&mut greet).await.unwrap();
        s.write_all(&[0x05, 0x00]).await.unwrap();
        let mut head = [0u8; 4];
        s.read_exact(&mut head).await.unwrap();
        assert_eq!(
            head,
            [0x05, 0x01, 0x00, 0x03],
            "expected SOCKS5 domain ATYP"
        );
        let len = s.read_u8().await.unwrap() as usize;
        let mut host = vec![0u8; len];
        s.read_exact(&mut host).await.unwrap();
        let port = s.read_u16().await.unwrap();
        let _ = seen_tx.send((String::from_utf8(host).unwrap(), port));
        s.write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 0])
            .await
            .unwrap();
        let mut payload = [0u8; 4];
        s.read_exact(&mut payload).await.unwrap();
        s.write_all(&payload).await.unwrap();
    });

    let node = ProxyNode {
        ipsec_psk: None,
        id: "s5".into(),
        name: "s5".into(),
        host: socks_addr.ip().to_string(),
        port: socks_addr.port(),
        protocol: ProxyProtocol::Socks5,
        supports_udp: false,
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        tls_fragment: false,
        bind_nic_id: None,
        dns: Vec::new(),
        tags: vec![],
        latency_ms: None,
        healthy: true,
    };
    let rule = RoutingRule {
        id: "proxy-dom".into(),
        name: "proxy remote domain".into(),
        enabled: true,
        priority: 1,
        processes: vec![],
        domains: vec!["remote-only.invalid".into()],
        cidrs: vec![],
        ports: vec![],
        protocol: TransportProtocol::Tcp,
        action: RuleAction::Proxy("s5".into()),
        via_nic: None,
        nic_missing_policy: NicMissingPolicy::Block,
        udp_action: None,
        udp_egress: None,
        match_any_host: false,
        hit_count: 0,
        group: None,
        tags: vec![],
    };
    let engine_ctx = Arc::new(EngineContext {
        rules: Arc::new(RuleEngine::new(vec![rule], vec![node], RuleAction::Block)),
        telemetry: Arc::new(TelemetryStore::new()),
        loop_guard: Arc::new(crate::LoopGuard::new()),
        dns_cfg: Arc::new(ArcSwap::from_pointee(DnsAndLeakConfig::default())),
        protection: Arc::new(ArcSwap::from_pointee(AdvancedProtectionConfig::default())),
        mixed_listen_addr: "127.0.0.1:0".into(),
        tun_name: String::new(),
        tun_mtu: 1500,
        tun_ipv6: false,
        port: None,
        stack: Default::default(),
    });
    let (bridge, _stop) = bridge_for(engine_ctx).await;
    let mut flow = open_flow(
        bridge,
        TOKEN,
        KIND_TCP,
        Endpoint::Host("remote-only.invalid".into(), 8443),
    )
    .await;
    flow.write_all(b"ping").await.unwrap();
    let mut reply = [0u8; 4];
    flow.read_exact(&mut reply).await.unwrap();
    assert_eq!(&reply, b"ping");
    let seen = seen_rx.await.unwrap();
    assert_eq!(seen, ("remote-only.invalid".to_owned(), 8443));
}

#[tokio::test]
async fn udp_proxied_domain_uses_socks5_atyp3_and_reply_round_trips() {
    use proxyfilter_core::{
        AdvancedProtectionConfig, DnsAndLeakConfig, NicMissingPolicy, ProxyNode, ProxyProtocol,
        RoutingRule, RuleEngine, TelemetryStore, TransportProtocol,
    };
    let ctl_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ctl_addr = ctl_listener.local_addr().unwrap();
    let relay_udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let relay_addr = relay_udp.local_addr().unwrap();
    let (seen_tx, seen_rx) = tokio::sync::oneshot::channel::<(u8, String, u16)>();
    tokio::spawn(async move {
        let (mut ctl, _) = ctl_listener.accept().await.unwrap();
        let mut greet = [0u8; 3];
        ctl.read_exact(&mut greet).await.unwrap();
        ctl.write_all(&[0x05, 0x00]).await.unwrap();
        let mut req = [0u8; 10];
        ctl.read_exact(&mut req).await.unwrap();
        assert_eq!(&req[..3], &[0x05, 0x03, 0x00]);
        let ip = match ctl_addr.ip() {
            std::net::IpAddr::V4(v4) => v4.octets(),
            _ => unreachable!(),
        };
        let port = relay_addr.port().to_be_bytes();
        ctl.write_all(&[
            0x05, 0x00, 0x00, 0x01, ip[0], ip[1], ip[2], ip[3], port[0], port[1],
        ])
        .await
        .unwrap();
        let mut buf = [0u8; 1500];
        let (n, from) = relay_udp.recv_from(&mut buf).await.unwrap();
        let parsed = crate::mixed::udp::wire::Datagram::parse(&buf[..n]).unwrap();
        let _ = seen_tx.send((buf[3], parsed.target.host.clone(), parsed.target.port));
        let mut reply = crate::mixed::udp::wire::target_header(&parsed.target).unwrap();
        reply.extend_from_slice(parsed.payload);
        relay_udp.send_to(&reply, from).await.unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
    });

    let node = ProxyNode {
        ipsec_psk: None,
        id: "s5u".into(),
        name: "s5u".into(),
        host: ctl_addr.ip().to_string(),
        port: ctl_addr.port(),
        protocol: ProxyProtocol::Socks5,
        supports_udp: true,
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        tls_fragment: false,
        bind_nic_id: None,
        dns: Vec::new(),
        tags: vec![],
        latency_ms: None,
        healthy: true,
    };
    let rule = RoutingRule {
        id: "proxy-udp-dom".into(),
        name: "proxy remote udp domain".into(),
        enabled: true,
        priority: 1,
        processes: vec![],
        domains: vec!["remote-udp.invalid".into()],
        cidrs: vec![],
        ports: vec![],
        protocol: TransportProtocol::Udp,
        action: RuleAction::Proxy("s5u".into()),
        via_nic: None,
        nic_missing_policy: NicMissingPolicy::Block,
        udp_action: None,
        udp_egress: None,
        match_any_host: false,
        hit_count: 0,
        group: None,
        tags: vec![],
    };
    let engine_ctx = Arc::new(EngineContext {
        rules: Arc::new(RuleEngine::new(vec![rule], vec![node], RuleAction::Block)),
        telemetry: Arc::new(TelemetryStore::new()),
        loop_guard: Arc::new(crate::LoopGuard::new()),
        dns_cfg: Arc::new(ArcSwap::from_pointee(DnsAndLeakConfig::default())),
        protection: Arc::new(ArcSwap::from_pointee(AdvancedProtectionConfig::default())),
        mixed_listen_addr: "127.0.0.1:0".into(),
        tun_name: String::new(),
        tun_mtu: 1500,
        tun_ipv6: false,
        port: None,
        stack: Default::default(),
    });
    let (bridge, _stop) = bridge_for(engine_ctx.clone()).await;
    let mut flow = open_flow(bridge, TOKEN, KIND_UDP, Endpoint::None).await;
    let target = Endpoint::Host("remote-udp.invalid".into(), 5353);
    flow.write_all(&wire::frame(&target, b"hello").unwrap())
        .await
        .unwrap();
    let (atyp, host, port) = tokio::time::timeout(Duration::from_secs(5), seen_rx)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((atyp, host.as_str(), port), (3, "remote-udp.invalid", 5353));
    let (reply_ep, payload) =
        tokio::time::timeout(Duration::from_secs(5), wire::read_frame(&mut flow))
            .await
            .unwrap()
            .unwrap();
    assert_eq!(reply_ep, target);
    assert_eq!(payload, b"hello");
    let snap = engine_ctx.telemetry.snapshot(10);
    assert_eq!(snap.recent_connections.len(), 1);
    assert_eq!(
        engine_ctx
            .rules
            .hit_snapshot()
            .get("proxy-udp-dom")
            .copied()
            .unwrap_or(0),
        1
    );
}

#[tokio::test]
async fn bracketed_invalid_ip_literals_are_rejected_and_resolved_domain_matches_cidr() {
    use proxyfilter_core::{
        DnsAndLeakConfig, NicMissingPolicy, RoutingRule, RuleEngine, TransportProtocol,
    };
    let (bridge, _stop) = bridge_for(ctx(RuleAction::Direct)).await;
    for bad in ["[0.0.0.0]", "[::]", "[224.0.0.1]", "[255.255.255.255]"] {
        let mut sock = TcpStream::connect(bridge).await.unwrap();
        let raw_header = {
            let mut buf = Vec::new();
            buf.extend_from_slice(&TOKEN);
            buf.push(KIND_TCP);
            buf.extend_from_slice(&std::process::id().to_be_bytes());
            buf.extend_from_slice(&0u16.to_be_bytes());
            buf.push(0); // src None
            buf.push(3); // dst Host
            buf.push(bad.len() as u8);
            buf.extend_from_slice(bad.as_bytes());
            buf.extend_from_slice(&443u16.to_be_bytes());
            buf
        };
        sock.write_all(&raw_header).await.unwrap();
        assert!(
            closed_without_data(sock).await,
            "bad literal {bad} must fail"
        );
    }

    let cidr_rule = RoutingRule {
        id: "block-lan".into(),
        name: "block lan".into(),
        enabled: true,
        priority: 1,
        processes: vec![],
        domains: vec![],
        cidrs: vec!["10.0.0.0/8".into()],
        ports: vec![],
        protocol: TransportProtocol::Udp,
        action: RuleAction::Block,
        via_nic: None,
        nic_missing_policy: NicMissingPolicy::Block,
        udp_action: None,
        udp_egress: None,
        match_any_host: false,
        hit_count: 0,
        group: None,
        tags: vec![],
    };
    let engine = RuleEngine::new(vec![cidr_rule], vec![], RuleAction::Direct);
    let snap = engine.snapshot();
    let dns = DnsAndLeakConfig::default();
    let guard = crate::LoopGuard::new();
    let preview = crate::tun::stack::preview_flow_target(
        &dns,
        &snap,
        &guard,
        (0, "", ""),
        Some("internal.example"),
        "10.0.0.5:5353".parse().unwrap(),
        TransportProtocol::Udp,
    );
    assert_eq!(preview.action, RuleAction::Block);
    assert_eq!(
        snap.hit_snapshot().get("block-lan").copied().unwrap_or(0),
        0
    );
}
