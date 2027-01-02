//! Local fixtures only. Bound the entire test as well as each negative assertion.
use arc_swap::ArcSwap;
use proxyfilter_core::{
    AdvancedProtectionConfig, DnsAndLeakConfig, ProxyNode, ProxyProtocol, RoutingRule, RuleAction,
    RuleEngine, TelemetryStore, TransportProtocol, UdpPolicy,
};
use proxyfilter_engine::{mixed::serve_listener, EngineContext, LoopGuard};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::timeout;

const LOCAL: (Ipv4Addr, u16) = (Ipv4Addr::LOCALHOST, 0);
const DEADLINE: Duration = Duration::from_secs(10);
const SILENCE: Duration = Duration::from_millis(120);

struct Mixed {
    addr: SocketAddr,
    ctx: Arc<EngineContext>,
    tx: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl Mixed {
    async fn start(idle: u64) -> Self {
        let listener = TcpListener::bind(LOCAL).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let ctx = Arc::new(EngineContext {
            rules: Arc::new(RuleEngine::new(vec![], vec![], RuleAction::Direct)),
            telemetry: Arc::new(TelemetryStore::new()),
            loop_guard: Arc::new(LoopGuard::new()),
            dns_cfg: Arc::new(ArcSwap::from_pointee(DnsAndLeakConfig {
                udp_session_timeout_secs: idle,
                ..Default::default()
            })),
            protection: Arc::new(ArcSwap::from_pointee(AdvancedProtectionConfig::default())),
            mixed_listen_addr: addr.to_string(),
            tun_name: String::new(),
            tun_mtu: 1500,
            tun_ipv6: false,
            port: None,
            stack: Default::default(),
        });
        let (tx, rx) = watch::channel(false);
        let task = tokio::spawn(serve_listener(listener, ctx.clone(), rx));
        Self {
            addr,
            ctx,
            tx,
            task,
        }
    }

    async fn target(&self) -> UdpSocket {
        let first = UdpSocket::bind(LOCAL).await.unwrap();
        // Distinct protocols can be assigned the same local port. Avoid
        // unintentionally exercising the listener-loop check in echo tests.
        if first.local_addr().unwrap().port() == self.addr.port() {
            UdpSocket::bind(LOCAL).await.unwrap()
        } else {
            first
        }
    }

    async fn request(&self, addr: SocketAddr) -> (TcpStream, [u8; 10]) {
        let mut tcp = TcpStream::connect(self.addr).await.unwrap();
        let mut request = vec![5, 1, 0];
        let mut cmd = frame(addr, b"");
        cmd[..3].copy_from_slice(&[5, 3, 0]);
        request.extend_from_slice(&cmd);
        tcp.write_all(&request).await.unwrap();
        let mut method = [0; 2];
        tcp.read_exact(&mut method).await.unwrap();
        assert_eq!(method, [5, 0]);
        let mut reply = [0; 10];
        tcp.read_exact(&mut reply).await.unwrap();
        (tcp, reply)
    }

    async fn associate(&self, client: Option<&UdpSocket>) -> (TcpStream, SocketAddr) {
        let source = client
            .map(|s| s.local_addr().unwrap())
            .unwrap_or(([0; 4], 0).into());
        let (tcp, reply) = self.request(source).await;
        assert_eq!(&reply[..8], &[5, 0, 0, 1, 127, 0, 0, 1]);
        let port = u16::from_be_bytes([reply[8], reply[9]]);
        assert_ne!(port, 0);
        (tcp, (Ipv4Addr::LOCALHOST, port).into())
    }

    fn protect(&self, udp_policy: UdpPolicy) {
        self.ctx
            .protection
            .store(Arc::new(AdvancedProtectionConfig {
                udp_policy,
                ..Default::default()
            }));
    }

    async fn stop(self) {
        self.tx.send(true).unwrap();
        self.task.await.unwrap();
        assert_eq!(self.ctx.telemetry.snapshot(16).active_connections, 0);
    }
}

fn frame(addr: SocketAddr, data: &[u8]) -> Vec<u8> {
    let SocketAddr::V4(v4) = addr else {
        panic!("expected IPv4 fixture")
    };
    let mut raw = vec![0, 0, 0, 1];
    raw.extend_from_slice(&v4.ip().octets());
    raw.extend_from_slice(&v4.port().to_be_bytes());
    raw.extend_from_slice(data);
    raw
}

async fn recv(socket: &UdpSocket, expected: &[u8]) -> SocketAddr {
    let mut buf = [0; 2048];
    let (n, peer) = socket.recv_from(&mut buf).await.unwrap();
    assert_eq!(&buf[..n], expected);
    peer
}

async fn no_datagram(socket: &UdpSocket) {
    assert!(timeout(SILENCE, socket.recv_from(&mut [0; 256]))
        .await
        .is_err());
}

#[tokio::test]
async fn udp_direct_echo_pins_first_valid_source_and_counts_only_payloads() {
    timeout(DEADLINE, async {
        let server = Mixed::start(30).await;
        let client = UdpSocket::bind(LOCAL).await.unwrap();
        let other = UdpSocket::bind(LOCAL).await.unwrap();
        let echo = server.target().await;
        let addr = echo.local_addr().unwrap();
        let (mut control, relay) = server.associate(None).await;
        let mut invalid = frame(addr, b"no");
        invalid[2] = 1;
        other.send_to(&invalid, relay).await.unwrap();
        other.send_to(&invalid[..5], relay).await.unwrap();
        client.send_to(&frame(addr, b"ping"), relay).await.unwrap();
        let peer = recv(&echo, b"ping").await;
        assert_ne!(peer, relay);
        other.send_to(&frame(addr, b"rogue"), relay).await.unwrap();
        client.send_to(&invalid, relay).await.unwrap();
        client.send_to(&frame(addr, b"again"), relay).await.unwrap();
        assert_eq!(recv(&echo, b"again").await, peer);
        // A connected outbound socket rejects replies from an unrelated sender.
        other.send_to(b"rogue", peer).await.unwrap();
        for bytes in [b"pong".as_slice(), b"two"] {
            echo.send_to(bytes, peer).await.unwrap();
            assert_eq!(recv(&client, &frame(addr, bytes)).await, relay);
        }
        no_datagram(&echo).await;
        let snapshot = server.ctx.telemetry.snapshot(8);
        assert_eq!(
            (snapshot.direct_up_bytes, snapshot.direct_down_bytes),
            (9, 7)
        );
        assert_eq!(snapshot.active_connections, 1);
        assert_eq!(snapshot.total_connections, 1);
        control.shutdown().await.unwrap();
        assert_eq!(control.read(&mut [0]).await.unwrap(), 0);
        assert_eq!(server.ctx.telemetry.snapshot(8).active_connections, 0);
        UdpSocket::bind(relay).await.unwrap();
        server.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn udp_validates_request_and_expires_idle_relays() {
    timeout(DEADLINE, async {
        let server = Mixed::start(1).await;
        let (_, rejected) = server.request(([127, 0, 0, 2], 0).into()).await;
        assert_eq!(&rejected[..3], &[5, 2, 0]);
        let client = UdpSocket::bind(LOCAL).await.unwrap();
        let other = UdpSocket::bind(LOCAL).await.unwrap();
        let echo = server.target().await;
        let addr = echo.local_addr().unwrap();
        let (mut control, relay) = server.associate(Some(&client)).await;
        other.send_to(&frame(addr, b"first"), relay).await.unwrap();
        client.send_to(&frame(addr, b"ok"), relay).await.unwrap();
        recv(&echo, b"ok").await;
        assert_eq!(control.read(&mut [0]).await.unwrap(), 0);
        UdpSocket::bind(relay).await.unwrap();
        assert_eq!(server.ctx.telemetry.snapshot(1).closed_connections, 1);
        server.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn udp_rule_reload_and_self_loops_cannot_reuse_an_open_route() {
    timeout(DEADLINE, async {
        let server = Mixed::start(30).await;
        let client = UdpSocket::bind(LOCAL).await.unwrap();
        let echo = server.target().await;
        let addr = echo.local_addr().unwrap();
        let (mut control, relay) = server.associate(Some(&client)).await;
        client.send_to(&frame(addr, b"ok"), relay).await.unwrap();
        recv(&echo, b"ok").await;
        server.ctx.rules.hot_reload(
            vec![RoutingRule {
                id: "blocked".into(),
                name: "No UDP".into(),
                enabled: true,
                priority: 10,
                processes: vec![],
                domains: vec![],
                cidrs: vec![],
                ports: vec![addr.port().to_string()],
                protocol: TransportProtocol::Udp,
                action: RuleAction::Block,
                via_nic: None,
                nic_missing_policy: Default::default(),
                udp_action: None,
                udp_egress: None,
                match_any_host: false,
                group: None,
                tags: vec![],
                hit_count: 0,
            }],
            vec![],
            RuleAction::Direct,
        );
        for target in [addr, relay, server.addr] {
            client
                .send_to(&frame(target, b"blocked"), relay)
                .await
                .unwrap();
        }
        no_datagram(&echo).await;
        assert_eq!(server.ctx.telemetry.snapshot(10).blocked_connections, 3);
        assert_eq!(server.ctx.loop_guard.diagnostics().self_loops, 2);
        server
            .ctx
            .rules
            .hot_reload(vec![], vec![], RuleAction::Direct);
        server.protect(UdpPolicy::BlockAllUdpOnRuleMatch);
        client
            .send_to(&frame(addr, b"blocked"), relay)
            .await
            .unwrap();
        no_datagram(&echo).await;
        assert_eq!(server.ctx.telemetry.snapshot(10).blocked_connections, 4);
        server.protect(UdpPolicy::BypassUdp);
        client.send_to(&frame(addr, b"ok"), relay).await.unwrap();
        recv(&echo, b"ok").await;
        server.stop().await;
        assert_eq!(control.read(&mut [0]).await.unwrap(), 0);
        UdpSocket::bind(relay).await.unwrap();
    })
    .await
    .unwrap();
}

fn node(upstream: &TcpListener) -> ProxyNode {
    let addr = upstream.local_addr().unwrap();
    ProxyNode {
        ipsec_psk: None,
        id: "up".into(),
        name: "local fixture".into(),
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
        tags: vec![],
        latency_ms: None,
        healthy: false,
    }
}

fn route_proxy(server: &Mixed, proxy: ProxyNode) {
    server
        .ctx
        .rules
        .hot_reload(vec![], vec![proxy], RuleAction::Proxy("up".into()));
    server.protect(UdpPolicy::ProxyUdpViaSocks5);
}

async fn upstream_association(upstream: &TcpListener, udp: &UdpSocket, extra: &[u8]) -> TcpStream {
    let (mut tcp, _) = upstream.accept().await.unwrap();
    let mut hello = [0; 3];
    tcp.read_exact(&mut hello).await.unwrap();
    assert_eq!(hello, [5, 1, 0]);
    tcp.write_all(&[5, 0]).await.unwrap();
    let mut cmd = [0; 10];
    tcp.read_exact(&mut cmd).await.unwrap();
    assert_eq!(cmd, [5, 3, 0, 1, 0, 0, 0, 0, 0, 0]);
    let port = udp.local_addr().unwrap().port();
    let mut reply = vec![5, 0, 0, 1, 0, 0, 0, 0];
    reply.extend_from_slice(&port.to_be_bytes());
    reply.extend_from_slice(extra);
    tcp.write_all(&reply).await.unwrap();
    tcp
}

#[tokio::test]
async fn udp_proxy_preserves_domain_and_revalidates_dns_each_time() {
    timeout(DEADLINE, async {
        let server = Mixed::start(30).await;
        let upstream = TcpListener::bind(LOCAL).await.unwrap();
        let data = server.target().await;
        let client = UdpSocket::bind(LOCAL).await.unwrap();
        route_proxy(&server, node(&upstream));
        let mut protection = server.ctx.protection.load_full().as_ref().clone();
        protection.block_non_a_aaaa_dns_over_proxy = true;
        protection.loop_detection.burst_max_conns_per_target = 1;
        server.ctx.protection.store(Arc::new(protection));
        let (mut control, relay) = server.associate(None).await;
        // The upstream fixture is the only recipient; it never resolves or
        // forwards the inner domain or its question to a DNS service.
        let mut request = b"\0\0\0\x03\x09localhost\0\x35".to_vec();
        let len = request.len();
        request.extend_from_slice(b"\x12\x34\x01\0\0\x01\0\0\0\0\0\0\x07example\0\0\x01\0\x01");
        client.send_to(&request, relay).await.unwrap();
        let mut upstream_control = upstream_association(&upstream, &data, &[]).await;
        let peer = recv(&data, &request).await;
        assert_eq!(peer.ip(), Ipv4Addr::LOCALHOST);
        assert_ne!(peer.port(), 0);
        let mut bad = request.clone();
        bad[2] = 1;
        data.send_to(&bad, peer).await.unwrap();
        bad[2] = 0;
        bad[len - 1] = 54;
        data.send_to(&bad, peer).await.unwrap();
        data.send_to(&request, peer).await.unwrap();
        assert_eq!(recv(&client, &request).await, relay);
        let payload_len = (request.len() - len) as u64;
        request[len] ^= 1;
        client.send_to(&request, relay).await.unwrap();
        let qtype = request.len() - 3;
        request[qtype] = 16;
        client.send_to(&request, relay).await.unwrap();
        no_datagram(&data).await;
        let diag = server.ctx.loop_guard.diagnostics();
        assert_eq!((diag.dns_loops, diag.dns_type_blocks), (1, 1));
        let snapshot = server.ctx.telemetry.snapshot(8);
        assert_eq!(
            (snapshot.proxy_up_bytes, snapshot.proxy_down_bytes),
            (payload_len, payload_len)
        );
        assert_eq!(snapshot.per_proxy_bytes["up"], payload_len * 2);
        assert_eq!(snapshot.direct_up_bytes, 0);
        control.shutdown().await.unwrap();
        assert_eq!(upstream_control.read(&mut [0]).await.unwrap(), 0);
        server.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn udp_unsupported_or_failed_proxy_never_sends_direct() {
    timeout(DEADLINE, async {
        let server = Mixed::start(30).await;
        let upstream = TcpListener::bind(LOCAL).await.unwrap();
        let echo = server.target().await;
        let client = UdpSocket::bind(LOCAL).await.unwrap();
        let request = frame(echo.local_addr().unwrap(), b"must not be direct");
        let (_control, relay) = server.associate(None).await;
        let mut unsupported = node(&upstream);
        unsupported.protocol = ProxyProtocol::Http;
        let mut disabled = node(&upstream);
        disabled.supports_udp = false;
        let mut invalid_auth = node(&upstream);
        invalid_auth.password = Some("orphan-secret".into());
        for proxy in [unsupported, disabled, invalid_auth] {
            route_proxy(&server, proxy);
            client.send_to(&request, relay).await.unwrap();
            assert!(timeout(SILENCE, upstream.accept()).await.is_err());
        }
        assert_eq!(server.ctx.telemetry.snapshot(8).blocked_connections, 3);
        route_proxy(&server, node(&upstream));
        client.send_to(&request, relay).await.unwrap();
        let (mut tcp, _) = upstream.accept().await.unwrap();
        tcp.read_exact(&mut [0; 3]).await.unwrap();
        tcp.write_all(&[5, 0xff]).await.unwrap();
        assert_eq!(tcp.read(&mut [0]).await.unwrap(), 0);
        no_datagram(&echo).await;
        let snapshot = server.ctx.telemetry.snapshot(8);
        assert_eq!(
            (snapshot.error_connections, snapshot.total_up_bytes),
            (1, 0)
        );
        // A stalled second handshake cannot postpone control EOF or shutdown.
        client.send_to(&request, relay).await.unwrap();
        let (mut stalled, _) = upstream.accept().await.unwrap();
        stalled.read_exact(&mut [0; 3]).await.unwrap();
        server.stop().await;
        assert_eq!(stalled.read(&mut [0]).await.unwrap(), 0);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn udp_rejects_control_bytes_coalesced_with_success_before_first_send() {
    timeout(DEADLINE, async {
        let server = Mixed::start(30).await;
        let upstream = TcpListener::bind(LOCAL).await.unwrap();
        let data = server.target().await;
        let echo = server.target().await;
        let client = UdpSocket::bind(LOCAL).await.unwrap();
        route_proxy(&server, node(&upstream));
        let (_control, relay) = server.associate(None).await;
        let request = frame(echo.local_addr().unwrap(), b"hello");
        client.send_to(&request, relay).await.unwrap();
        let mut tcp = upstream_association(&upstream, &data, b"#").await;
        assert_eq!(tcp.read(&mut [0]).await.unwrap(), 0);
        no_datagram(&data).await;
        let stats = server.ctx.telemetry.snapshot(2);
        assert_eq!((stats.total_up_bytes, stats.error_connections), (0, 1));
        // A fresh request creates a fresh control. Closing the upstream must
        // also release cached state while the client control is still open.
        client.send_to(&request, relay).await.unwrap();
        let mut tcp = upstream_association(&upstream, &data, &[]).await;
        let peer = recv(&data, &request).await;
        assert_ne!(peer.port(), 0);
        tcp.shutdown().await.unwrap();
        assert_eq!(tcp.read(&mut [0]).await.unwrap(), 0);
        assert_eq!(server.ctx.telemetry.snapshot(2).active_connections, 0);
        server.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn udp_preview_rejects_resolved_cidrs_without_counting_extra_hits() {
    timeout(DEADLINE, async {
        let server = Mixed::start(30).await;
        let client = UdpSocket::bind(LOCAL).await.unwrap();
        let echo = server.target().await;
        let port = echo.local_addr().unwrap().port();
        let (_control, relay) = server.associate(Some(&client)).await;
        let denied = RoutingRule {
            id: "cidr".into(),
            name: "blocked subnet".into(),
            enabled: true,
            priority: 20,
            processes: vec![],
            domains: vec![],
            cidrs: vec!["127.0.0.0/8".into(), "::1/128".into()],
            ports: vec![port.to_string()],
            protocol: TransportProtocol::Udp,
            action: RuleAction::Block,
            via_nic: None,
            nic_missing_policy: Default::default(),
            udp_action: None,
            udp_egress: None,
            match_any_host: false,
            group: None,
            tags: vec![],
            hit_count: 0,
        };
        let by_name = RoutingRule {
            id: "name".into(),
            name: "named destination".into(),
            priority: 10,
            domains: vec!["localhost".into()],
            cidrs: vec![],
            action: RuleAction::Direct,
            ..denied.clone()
        };
        server
            .ctx
            .rules
            .hot_reload(vec![by_name, denied], vec![], RuleAction::Direct);
        let mut name = b"\0\0\0\x03\x09localhost".to_vec();
        name.extend_from_slice(&port.to_be_bytes());
        name.extend_from_slice(b"by name");
        let mut mapped = vec![0, 0, 0, 4];
        mapped.extend_from_slice(&Ipv4Addr::LOCALHOST.to_ipv6_mapped().octets());
        mapped.extend_from_slice(&port.to_be_bytes());
        mapped.extend_from_slice(b"mapped");
        client.send_to(&name, relay).await.unwrap();
        client.send_to(&mapped, relay).await.unwrap();
        // Wait for both the synchronous CIDR block and the asynchronous localhost lookup block.
        let marker = server.target().await;
        client
            .send_to(&frame(marker.local_addr().unwrap(), b"marker"), relay)
            .await
            .unwrap();
        recv(&marker, b"marker").await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while server.ctx.telemetry.snapshot(8).blocked_connections < 2
            && tokio::time::Instant::now() < deadline
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        no_datagram(&echo).await;
        let stats = server.ctx.telemetry.snapshot(8);
        assert_eq!((stats.blocked_connections, stats.total_up_bytes), (2, 6));
        let hits = server.ctx.rules.hit_snapshot();
        assert_eq!((hits["name"], hits["cidr"]), (1, 1));
        server.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn udp_verified_downstream_replies_refresh_idle_deadline() {
    timeout(DEADLINE, async {
        let server = Mixed::start(1).await;
        let client = UdpSocket::bind(LOCAL).await.unwrap();
        let echo = server.target().await;
        let addr = echo.local_addr().unwrap();
        let (_control, relay) = server.associate(Some(&client)).await;

        client.send_to(&frame(addr, b"sub"), relay).await.unwrap();
        let peer = recv(&echo, b"sub").await;

        // Stream replies every 350 ms for 1.4 s (> 1 s idle timeout) without new client uplinks.
        for seq in 0..4u8 {
            tokio::time::sleep(Duration::from_millis(350)).await;
            let msg = [b'r', b'0' + seq];
            echo.send_to(&msg, peer).await.unwrap();
            let got = timeout(
                Duration::from_millis(500),
                recv(&client, &frame(addr, &msg)),
            )
            .await
            .expect("active downstream UDP stream must not expire mid-stream");
            assert_eq!(got, relay);
        }
        server.stop().await;
    })
    .await
    .unwrap();
}

/// Complete one no-auth SOCKS5 CONNECT handshake against the fixture upstream.
async fn socks5_connect(tcp: &mut TcpStream) -> (String, u16) {
    let mut hello = [0; 3];
    tcp.read_exact(&mut hello).await.unwrap();
    assert_eq!(hello, [5, 1, 0]);
    tcp.write_all(&[5, 0]).await.unwrap();
    let mut head = [0; 4];
    tcp.read_exact(&mut head).await.unwrap();
    assert_eq!(&head[..3], &[5, 1, 0]);
    let host = match head[3] {
        1 => {
            let mut ip = [0; 4];
            tcp.read_exact(&mut ip).await.unwrap();
            Ipv4Addr::from(ip).to_string()
        }
        3 => {
            let len = tcp.read_u8().await.unwrap() as usize;
            let mut domain = vec![0; len];
            tcp.read_exact(&mut domain).await.unwrap();
            String::from_utf8(domain).unwrap()
        }
        atyp => panic!("unexpected SOCKS5 address type {atyp}"),
    };
    let port = tcp.read_u16().await.unwrap();
    tcp.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])
        .await
        .unwrap();
    (host, port)
}

fn extended_rule(id: &str, action: RuleAction, udp_action: Option<RuleAction>) -> RoutingRule {
    RoutingRule {
        id: id.into(),
        name: id.into(),
        enabled: true,
        priority: 10,
        processes: vec![],
        domains: vec![],
        cidrs: vec![],
        ports: vec![],
        protocol: TransportProtocol::Any,
        action,
        via_nic: None,
        nic_missing_policy: Default::default(),
        udp_action,
        udp_egress: None,
        match_any_host: false,
        group: None,
        tags: vec![],
        hit_count: 0,
    }
}

#[tokio::test]
async fn udp_rule_level_via_nic_failure_never_reaches_the_upstream() {
    timeout(DEADLINE, async {
        let server = Mixed::start(30).await;
        let upstream = TcpListener::bind(LOCAL).await.unwrap();
        let echo = server.target().await;
        let client = UdpSocket::bind(LOCAL).await.unwrap();
        let mut rule = extended_rule("egress", RuleAction::Proxy("up".into()), None);
        rule.via_nic = Some("missing-nic".into());
        server
            .ctx
            .rules
            .hot_reload(vec![rule], vec![node(&upstream)], RuleAction::Direct);
        server.protect(UdpPolicy::ProxyUdpViaSocks5);
        let (_control, relay) = server.associate(None).await;
        client
            .send_to(&frame(echo.local_addr().unwrap(), b"no"), relay)
            .await
            .unwrap();
        // Interface binding fails before the SOCKS5 control connection is dialed.
        assert!(timeout(SILENCE, upstream.accept()).await.is_err());
        no_datagram(&echo).await;
        server.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn udp_action_splits_tcp_proxy_from_blocked_udp() {
    timeout(DEADLINE, async {
        let server = Mixed::start(30).await;
        let upstream = TcpListener::bind(LOCAL).await.unwrap();
        let echo = server.target().await;
        let client = UdpSocket::bind(LOCAL).await.unwrap();
        let rule = extended_rule(
            "split",
            RuleAction::Proxy("up".into()),
            Some(RuleAction::Block),
        );
        server
            .ctx
            .rules
            .hot_reload(vec![rule], vec![node(&upstream)], RuleAction::Direct);
        server.protect(UdpPolicy::ProxyUdpViaSocks5);
        let (_control, relay) = server.associate(None).await;
        // The UDP half of the same rule blocks before any upstream contact.
        client
            .send_to(&frame(echo.local_addr().unwrap(), b"no"), relay)
            .await
            .unwrap();
        no_datagram(&echo).await;
        assert!(timeout(SILENCE, upstream.accept()).await.is_err());
        // The TCP half still proxies: SOCKS5 CONNECT end to end. The engine
        // completes the upstream handshake before answering the client.
        let mut tcp = TcpStream::connect(server.addr).await.unwrap();
        tcp.write_all(&[5, 1, 0]).await.unwrap();
        let mut method = [0; 2];
        tcp.read_exact(&mut method).await.unwrap();
        assert_eq!(method, [5, 0]);
        let mut request = vec![5, 1, 0, 3, 12];
        request.extend_from_slice(b"example.test");
        request.extend_from_slice(&443u16.to_be_bytes());
        tcp.write_all(&request).await.unwrap();
        let (mut tunnel, _) = upstream.accept().await.unwrap();
        let (host, port) = socks5_connect(&mut tunnel).await;
        assert_eq!((host.as_str(), port), ("example.test", 443));
        let mut reply = [0; 4];
        tcp.read_exact(&mut reply).await.unwrap();
        assert_eq!(&reply[..3], &[5, 0, 0]);
        // Consume the bound address so only tunnel payload remains.
        match reply[3] {
            1 => {
                let mut rest = [0; 6];
                tcp.read_exact(&mut rest).await.unwrap();
            }
            3 => {
                let len = tcp.read_u8().await.unwrap() as usize;
                let mut rest = vec![0; len + 2];
                tcp.read_exact(&mut rest).await.unwrap();
            }
            atyp => panic!("unexpected SOCKS5 reply address type {atyp}"),
        }
        tcp.write_all(b"ping").await.unwrap();
        let mut got = [0; 4];
        tunnel.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"ping");
        tunnel.write_all(b"pong").await.unwrap();
        tcp.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"pong");
        let stats = server.ctx.telemetry.snapshot(10);
        assert_eq!(stats.blocked_connections, 1);
        assert_eq!(stats.proxy_up_bytes, 4);
        server.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn udp_datagrams_sent_while_the_upstream_opens_are_delivered_in_order() {
    timeout(DEADLINE, async {
        let server = Mixed::start(30).await;
        let upstream = TcpListener::bind(LOCAL).await.unwrap();
        let data = server.target().await;
        let client = UdpSocket::bind(LOCAL).await.unwrap();
        route_proxy(&server, node(&upstream));
        let (mut control, relay) = server.associate(None).await;
        let packet = |body: &[u8]| {
            let mut raw = b"\0\0\0\x03\x09localhost\x1f\x90".to_vec();
            raw.extend_from_slice(body);
            raw
        };
        let (first, second, third) = (packet(b"first"), packet(b"second"), packet(b"third"));
        // All three arrive before the upstream has answered its handshake.
        for packet in [&first, &second, &third] {
            client.send_to(packet, relay).await.unwrap();
        }
        tokio::time::sleep(SILENCE).await;
        let mut upstream_control = upstream_association(&upstream, &data, &[]).await;
        recv(&data, &first).await;
        recv(&data, &second).await;
        recv(&data, &third).await;
        control.shutdown().await.unwrap();
        assert_eq!(upstream_control.read(&mut [0]).await.unwrap(), 0);
        server.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn udp_unrelated_rule_hot_reload_preserves_open_proxy_association_and_inflight_reply() {
    timeout(DEADLINE, async {
        let server = Mixed::start(30).await;
        let upstream = TcpListener::bind(LOCAL).await.unwrap();
        let data = server.target().await;
        let client = UdpSocket::bind(LOCAL).await.unwrap();
        let proxy = node(&upstream);
        route_proxy(&server, proxy.clone());
        let (mut control, relay) = server.associate(Some(&client)).await;

        let target: SocketAddr = "198.51.100.10:19132".parse().unwrap();
        let first = frame(target, b"ping-1");
        client.send_to(&first, relay).await.unwrap();
        let mut upstream_control = upstream_association(&upstream, &data, &[]).await;
        let peer = recv(&data, &first).await;
        let pong1 = frame(target, b"pong-1");
        data.send_to(&pong1, peer).await.unwrap();
        assert_eq!(recv(&client, &pong1).await, relay);

        // Hot-reload an unrelated blocking rule AND change volatile latency/health
        // on the same proxy node (simulating 30s health probe / unrelated rule edit).
        let mut refreshed_proxy = proxy.clone();
        refreshed_proxy.healthy = true;
        refreshed_proxy.latency_ms = Some(42);
        let mut unrelated = extended_rule("other", RuleAction::Block, None);
        unrelated.domains = vec!["*.unrelated.example".into()];
        unrelated.ports = vec!["9999".into()];
        server.ctx.rules.hot_reload(
            vec![unrelated],
            vec![refreshed_proxy],
            RuleAction::Proxy("up".into()),
        );

        // An in-flight reply arriving right after the unrelated reload MUST be
        // delivered instead of dropped, and must not tear down the association.
        let pong2 = frame(target, b"pong-2");
        data.send_to(&pong2, peer).await.unwrap();
        assert_eq!(recv(&client, &pong2).await, relay);

        // Subsequent uplink reuses the exact same upstream UDP ASSOCIATE and port.
        let second = frame(target, b"ping-2");
        client.send_to(&second, relay).await.unwrap();
        assert_eq!(recv(&data, &second).await, peer);
        assert!(
            timeout(SILENCE, upstream.accept()).await.is_err(),
            "unrelated rule reload must not open a second upstream UDP ASSOCIATE"
        );
        assert_eq!(server.ctx.telemetry.snapshot(8).active_connections, 1);

        control.shutdown().await.unwrap();
        assert_eq!(upstream_control.read(&mut [0]).await.unwrap(), 0);
        server.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn udp_socks5_rejects_cross_host_bnd_addr_and_accepts_loopback_container_fallback() {
    timeout(DEADLINE, async {
        let server = Mixed::start(30).await;
        let upstream = TcpListener::bind(LOCAL).await.unwrap();
        let data = server.target().await;
        let client = UdpSocket::bind(LOCAL).await.unwrap();
        route_proxy(&server, node(&upstream));
        let (mut control, relay) = server.associate(Some(&client)).await;

        let target: SocketAddr = "198.51.100.33:19132".parse().unwrap();
        let req = frame(target, b"cross-host");
        client.send_to(&req, relay).await.unwrap();

        // Upstream attempts cross-host redirect to 198.51.100.9 -> MUST fail closed!
        let (mut bad_ctl, _) = upstream.accept().await.unwrap();
        bad_ctl.read_exact(&mut [0; 3]).await.unwrap();
        bad_ctl.write_all(&[5, 0]).await.unwrap();
        let mut cmd = [0; 10];
        bad_ctl.read_exact(&mut cmd).await.unwrap();
        assert_eq!(cmd, [5, 3, 0, 1, 0, 0, 0, 0, 0, 0]);
        let port = data.local_addr().unwrap().port();
        let mut bad_reply = vec![5, 0, 0, 1, 198, 51, 100, 9];
        bad_reply.extend_from_slice(&port.to_be_bytes());
        bad_ctl.write_all(&bad_reply).await.unwrap();
        assert_eq!(bad_ctl.read(&mut [0]).await.unwrap(), 0);
        no_datagram(&data).await;
        assert_eq!(server.ctx.telemetry.snapshot(4).error_connections, 1);

        // Next request with 127.0.0.1 BND.ADDR (or 0.0.0.0) succeeds cleanly.
        let ok_req = frame(target, b"local-ok");
        client.send_to(&ok_req, relay).await.unwrap();
        let (mut ok_ctl, _) = upstream.accept().await.unwrap();
        ok_ctl.read_exact(&mut [0; 3]).await.unwrap();
        ok_ctl.write_all(&[5, 0]).await.unwrap();
        ok_ctl.read_exact(&mut cmd).await.unwrap();
        let mut ok_reply = vec![5, 0, 0, 1, 127, 0, 0, 1];
        ok_reply.extend_from_slice(&port.to_be_bytes());
        ok_ctl.write_all(&ok_reply).await.unwrap();
        let peer = recv(&data, &ok_req).await;
        let ok_pong = frame(target, b"pong-ok");
        data.send_to(&ok_pong, peer).await.unwrap();
        assert_eq!(recv(&client, &ok_pong).await, relay);

        control.shutdown().await.unwrap();
        assert_eq!(ok_ctl.read(&mut [0]).await.unwrap(), 0);
        server.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn udp_proxied_full_cone_eim_reuses_single_associate_and_delivers_eif_third_peer() {
    timeout(DEADLINE, async {
        let server = Mixed::start(30).await;
        let upstream = TcpListener::bind(LOCAL).await.unwrap();
        let data = server.target().await;
        let client = UdpSocket::bind(LOCAL).await.unwrap();

        let blocked_peer: SocketAddr = "203.0.113.99:7777".parse().unwrap();
        let mut block_rule = extended_rule("block-peer", RuleAction::Block, None);
        block_rule.cidrs = vec!["203.0.113.99/32".into()];
        server.ctx.rules.hot_reload(
            vec![block_rule],
            vec![node(&upstream)],
            RuleAction::Proxy("up".into()),
        );
        server.protect(UdpPolicy::ProxyUdpViaSocks5);
        let (mut control, relay) = server.associate(Some(&client)).await;

        let target_a: SocketAddr = "198.51.100.10:19132".parse().unwrap();
        let target_b: SocketAddr = "198.51.100.20:3478".parse().unwrap();
        let third_peer: SocketAddr = "203.0.113.55:4444".parse().unwrap();

        let pkt_a = frame(target_a, b"mcbe-a");
        let pkt_b = frame(target_b, b"stun-b");
        client.send_to(&pkt_a, relay).await.unwrap();
        let mut upstream_control = upstream_association(&upstream, &data, &[]).await;
        let peer_a = recv(&data, &pkt_a).await;

        // Second destination hitting the same proxy node must reuse the SAME
        // upstream UDP ASSOCIATE and emit from the exact same source port (EIM).
        client.send_to(&pkt_b, relay).await.unwrap();
        let peer_b = recv(&data, &pkt_b).await;
        assert_eq!(
            peer_b, peer_a,
            "EIM must reuse the same upstream UDP socket"
        );
        assert!(
            timeout(SILENCE, upstream.accept()).await.is_err(),
            "second target on the same proxy node must not open a second UDP ASSOCIATE"
        );

        // An unsolicited reply from a blocked peer MUST be filtered out.
        let blocked_reply = frame(blocked_peer, b"blocked-eif");
        data.send_to(&blocked_reply, peer_a).await.unwrap();

        // An unsolicited reply from an allowed third external peer MUST be
        // delivered to the client with its true remote header (EIF).
        let eif_reply = frame(third_peer, b"eif-hello");
        data.send_to(&eif_reply, peer_a).await.unwrap();
        assert_eq!(recv(&client, &eif_reply).await, relay);

        // Direct replies to target B also continue working on the same transport.
        let reply_b = frame(target_b, b"stun-ok");
        data.send_to(&reply_b, peer_a).await.unwrap();
        assert_eq!(recv(&client, &reply_b).await, relay);

        let stats = server.ctx.telemetry.snapshot(8);
        assert_eq!(stats.active_connections, 2);
        assert_eq!(
            stats.proxy_up_bytes,
            (b"mcbe-a".len() + b"stun-b".len()) as u64
        );
        assert_eq!(
            stats.proxy_down_bytes,
            (b"eif-hello".len() + b"stun-ok".len()) as u64
        );

        control.shutdown().await.unwrap();
        assert_eq!(upstream_control.read(&mut [0]).await.unwrap(), 0);
        assert_eq!(server.ctx.telemetry.snapshot(8).active_connections, 0);
        server.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn udp_ipv6_upstream_associate_sends_unspecified_zero_address() {
    let Ok(upstream) = TcpListener::bind((std::net::Ipv6Addr::LOCALHOST, 0)).await else {
        return;
    };
    let Ok(data) = UdpSocket::bind((std::net::Ipv6Addr::LOCALHOST, 0)).await else {
        return;
    };
    timeout(DEADLINE, async {
        let server = Mixed::start(30).await;
        let client = UdpSocket::bind(LOCAL).await.unwrap();
        route_proxy(&server, node(&upstream));
        let (mut control, relay) = server.associate(Some(&client)).await;

        let target: SocketAddr = "198.51.100.44:19132".parse().unwrap();
        let req = frame(target, b"v6-up");
        client.send_to(&req, relay).await.unwrap();

        let (mut tcp, _) = upstream.accept().await.unwrap();
        let mut hello = [0; 3];
        tcp.read_exact(&mut hello).await.unwrap();
        assert_eq!(hello, [5, 1, 0]);
        tcp.write_all(&[5, 0]).await.unwrap();
        // IPv6 UDP ASSOCIATE request: VER=5 CMD=3 RSV=0 ATYP=4 [::] (16 zero bytes) PORT=0.
        let mut cmd = [0u8; 22];
        tcp.read_exact(&mut cmd).await.unwrap();
        let mut expected_cmd = [0u8; 22];
        expected_cmd[..4].copy_from_slice(&[5, 3, 0, 4]);
        assert_eq!(cmd, expected_cmd);

        let port = data.local_addr().unwrap().port();
        let mut reply = vec![5, 0, 0, 4];
        reply.extend_from_slice(&[0u8; 16]);
        reply.extend_from_slice(&port.to_be_bytes());
        tcp.write_all(&reply).await.unwrap();

        let peer = recv(&data, &req).await;
        let pong = frame(target, b"v6-ok");
        data.send_to(&pong, peer).await.unwrap();
        assert_eq!(recv(&client, &pong).await, relay);

        control.shutdown().await.unwrap();
        assert_eq!(tcp.read(&mut [0]).await.unwrap(), 0);
        server.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn named_flow_fallback_still_enforces_eif_block_policy() {
    let upstream = TcpListener::bind(LOCAL).await.unwrap();
    let data = UdpSocket::bind(LOCAL).await.unwrap();
    timeout(DEADLINE, async {
        let server = Mixed::start(31).await;
        let client = UdpSocket::bind(LOCAL).await.unwrap();
        let blocked_peer: SocketAddr = "203.0.113.99:443".parse().unwrap();
        let mut block_rule = extended_rule("block-peer-443", RuleAction::Block, None);
        block_rule.cidrs = vec!["203.0.113.99/32".into()];
        server.ctx.rules.hot_reload(
            vec![block_rule],
            vec![node(&upstream)],
            RuleAction::Proxy("up".into()),
        );
        server.protect(UdpPolicy::ProxyUdpViaSocks5);
        let (mut control, relay) = server.associate(Some(&client)).await;

        let mut domain_pkt = vec![0, 0, 0, 3, b"allowed.example".len() as u8];
        domain_pkt.extend_from_slice(b"allowed.example");
        domain_pkt.extend_from_slice(&443u16.to_be_bytes());
        domain_pkt.extend_from_slice(b"hello");
        client.send_to(&domain_pkt, relay).await.unwrap();
        let mut upstream_control = upstream_association(&upstream, &data, &[]).await;
        let peer = recv(&data, &domain_pkt).await;

        // A blocked IP replying on the same port 443 must NOT slip through the
        // named-flow fallback and spoof `allowed.example:443`.
        let blocked_reply = frame(blocked_peer, b"spoofed");
        data.send_to(&blocked_reply, peer).await.unwrap();
        assert!(
            timeout(SILENCE, async {
                let mut buf = [0u8; 256];
                client.recv_from(&mut buf).await
            })
            .await
            .is_err(),
            "blocked IP on same port must not bypass permits_eif_reply via named fallback"
        );

        // An allowed IP reply on port 443 still reaches the client.
        let allowed_reply = frame("198.51.100.44:443".parse().unwrap(), b"legit");
        data.send_to(&allowed_reply, peer).await.unwrap();
        let mut buf = [0u8; 256];
        let (n, from) = client.recv_from(&mut buf).await.unwrap();
        assert_eq!(from, relay);
        assert!(buf[..n].ends_with(b"legit"));

        control.shutdown().await.unwrap();
        assert_eq!(upstream_control.read(&mut [0]).await.unwrap(), 0);
        server.stop().await;
    })
    .await
    .unwrap();
}
