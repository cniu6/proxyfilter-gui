//! Built-in DNS / FakeIP over real loopback sockets. The only "upstream
//! resolver" is an in-process mock on 127.0.0.1:0; nothing touches host DNS.

use arc_swap::ArcSwap;
use proxyfilter_core::{
    AdvancedProtectionConfig, DnsAndLeakConfig, DnsServerConfig, DnsServerMode, RoutingRule,
    RuleAction, RuleEngine, TelemetryStore, TransportProtocol,
};
use proxyfilter_engine::dns::{wire, DnsRuntime, FakeLookup};
use proxyfilter_engine::mixed::serve_listener;
use proxyfilter_engine::tun::device::OutboundGuard;
use proxyfilter_engine::{EngineContext, LoopGuard};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::watch;
use tokio::time::timeout;

const LIMIT: Duration = Duration::from_secs(15);

/// Answers every A query with `answer`, everything else with NODATA.
struct MockResolver {
    addr: SocketAddr,
    seen: Arc<AtomicUsize>,
}

async fn mock_resolver(answer: Ipv4Addr) -> MockResolver {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let addr = socket.local_addr().unwrap();
    let seen = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&seen);
    tokio::spawn(async move {
        let mut buf = vec![0u8; 2048];
        loop {
            let Ok((n, peer)) = socket.recv_from(&mut buf).await else {
                continue;
            };
            let Ok(query) = wire::parse_query(&buf[..n]) else {
                continue;
            };
            counter.fetch_add(1, Ordering::SeqCst);
            let ips: Vec<IpAddr> = if query.qtype == wire::TYPE_A {
                vec![answer.into()]
            } else {
                vec![]
            };
            let reply = wire::build_response(&query, wire::RCODE_OK, &ips, 60);
            let _ = socket.send_to(&reply, peer).await;
        }
    });
    MockResolver { addr, seen }
}

fn config(mode: DnsServerMode, upstream: SocketAddr) -> DnsServerConfig {
    DnsServerConfig {
        enabled: true,
        mode,
        upstreams: vec![upstream.to_string()],
        ..DnsServerConfig::default()
    }
}

fn runtime(mode: DnsServerMode, upstream: SocketAddr, publish: bool) -> DnsRuntime {
    let cfg = config(mode, upstream);
    let listen = Some("127.0.0.1:0".parse().unwrap());
    if publish {
        DnsRuntime::start(&cfg, false, OutboundGuard::None, listen).unwrap()
    } else {
        DnsRuntime::start_unpublished(
            &cfg,
            false,
            OutboundGuard::None,
            listen,
            Duration::from_millis(400),
        )
        .unwrap()
    }
}

async fn udp_ask(server: SocketAddr, name: &str, qtype: u16) -> Vec<u8> {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    socket
        .send_to(&wire::build_query(0x4242, name, qtype).unwrap(), server)
        .await
        .unwrap();
    let mut buf = vec![0u8; 2048];
    let (n, _) = socket.recv_from(&mut buf).await.unwrap();
    buf.truncate(n);
    buf
}

async fn tcp_ask(server: SocketAddr, name: &str, qtype: u16) -> Vec<u8> {
    let mut stream = TcpStream::connect(server).await.unwrap();
    let query = wire::build_query(0x4343, name, qtype).unwrap();
    let mut framed = (query.len() as u16).to_be_bytes().to_vec();
    framed.extend_from_slice(&query);
    // Two pipelined queries in one write, answered in order.
    framed.extend_from_slice(&framed.clone());
    stream.write_all(&framed).await.unwrap();
    let mut last = Vec::new();
    for _ in 0..2 {
        let mut len = [0u8; 2];
        stream.read_exact(&mut len).await.unwrap();
        last = vec![0u8; usize::from(u16::from_be_bytes(len))];
        stream.read_exact(&mut last).await.unwrap();
    }
    last
}

#[tokio::test]
async fn fake_ip_listener_answers_udp_and_tcp_with_a_stable_mapping() {
    timeout(LIMIT, async {
        let mock = mock_resolver(Ipv4Addr::new(93, 184, 216, 34)).await;
        let dns = runtime(DnsServerMode::FakeIp, mock.addr, false);
        let server = dns.listen_addr().unwrap();
        assert!(server.ip().is_loopback());

        let udp = wire::parse_response_addrs(&udp_ask(server, "Example.org", wire::TYPE_A).await)
            .unwrap();
        let fake = udp.addrs[0];
        let tcp = wire::parse_response_addrs(&tcp_ask(server, "example.org", wire::TYPE_A).await)
            .unwrap();
        assert_eq!(tcp.addrs, vec![fake], "same domain keeps its fake address");
        assert_eq!(
            dns.service().classify(fake),
            FakeLookup::Domain("example.org".into())
        );
        // FakeIP answers never consult the upstream.
        assert_eq!(mock.seen.load(Ordering::SeqCst), 0);

        // HTTPS/SVCB: NODATA. AAAA with no v6 pool: NODATA.
        for ty in [wire::TYPE_HTTPS, wire::TYPE_AAAA] {
            let answer =
                wire::parse_response_addrs(&udp_ask(server, "example.org", ty).await).unwrap();
            assert!(answer.addrs.is_empty() && answer.rcode == wire::RCODE_OK);
        }
        // A garbage datagram does not break the listener.
        let junk = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        junk.send_to(&[1, 2, 3], server).await.unwrap();
        let again = wire::parse_response_addrs(&udp_ask(server, "example.org", wire::TYPE_A).await)
            .unwrap();
        assert_eq!(again.addrs, vec![fake]);

        // Direct flows resolve through the configured upstream, not the pool.
        let real = dns.service().resolve_real("example.org").await.unwrap();
        assert_eq!(real, vec![IpAddr::from(Ipv4Addr::new(93, 184, 216, 34))]);
        assert!(mock.seen.load(Ordering::SeqCst) >= 1);
        // `serve_udp` handles each datagram in its own task, so wait briefly for
        // the malformed-datagram counter to observe the junk packet.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
        let stats = loop {
            let s = dns.service().stats();
            if (s.fake_answers >= 3 && s.malformed == 1) || tokio::time::Instant::now() >= deadline
            {
                break s;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        };
        assert!(
            stats.fake_answers >= 3 && stats.malformed == 1,
            "unexpected dns stats: fake_answers={} malformed={}",
            stats.fake_answers,
            stats.malformed
        );
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn normal_mode_forwards_to_the_upstream_and_fails_soft_when_it_is_gone() {
    timeout(LIMIT, async {
        let mock = mock_resolver(Ipv4Addr::new(10, 1, 2, 3)).await;
        let dns = runtime(DnsServerMode::Normal, mock.addr, false);
        let server = dns.listen_addr().unwrap();
        let answer =
            wire::parse_response_addrs(&udp_ask(server, "forward.example", wire::TYPE_A).await)
                .unwrap();
        assert_eq!(answer.addrs, vec![IpAddr::from(Ipv4Addr::new(10, 1, 2, 3))]);
        assert_eq!(mock.seen.load(Ordering::SeqCst), 1);
        let over_tcp =
            wire::parse_response_addrs(&tcp_ask(server, "forward.example", wire::TYPE_A).await)
                .unwrap();
        assert_eq!(over_tcp.addrs, answer.addrs);
        assert_eq!(
            dns.service().classify("198.18.0.9".parse().unwrap()),
            FakeLookup::NotFake
        );

        // Point a second service at an upstream that never answers. The port stays
        // held: once released, a resolver of a test running in parallel can take it.
        let dead = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let dead_addr = dead.local_addr().unwrap();
        let broken = runtime(DnsServerMode::Normal, dead_addr, false);
        let reply = wire::parse_response_addrs(
            &udp_ask(broken.listen_addr().unwrap(), "x.example", wire::TYPE_A).await,
        )
        .unwrap();
        assert_eq!(reply.rcode, wire::RCODE_SERVFAIL);
        drop(dead);
    })
    .await
    .unwrap();
}

#[test]
fn listener_refuses_non_loopback_addresses() {
    let cfg = config(DnsServerMode::FakeIp, "127.0.0.1:9".parse().unwrap());
    let err = DnsRuntime::start_unpublished(
        &cfg,
        false,
        OutboundGuard::None,
        Some("0.0.0.0:0".parse().unwrap()),
        Duration::from_secs(1),
    );
    assert!(err.is_err());
}

async fn bind_udp_tcp_pair() -> (UdpSocket, TcpListener, SocketAddr) {
    let mut held = Vec::new();
    for _ in 0..128 {
        let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = tcp.local_addr().unwrap();
        match UdpSocket::bind(addr).await {
            Ok(udp) => return (udp, tcp, addr),
            Err(_) => held.push(tcp),
        }
    }
    panic!("could not bind matching loopback TCP/UDP pair");
}

#[tokio::test]
async fn truncated_udp_upstream_retries_over_tcp() {
    timeout(LIMIT, async {
        let (udp, tcp, addr) = bind_udp_tcp_pair().await;
        let answer = Ipv4Addr::new(192, 0, 2, 42);
        let udp_hits = Arc::new(AtomicUsize::new(0));
        let tcp_hits = Arc::new(AtomicUsize::new(0));
        let u_counter = Arc::clone(&udp_hits);
        tokio::spawn(async move {
            let mut buf = vec![0u8; 2048];
            if let Ok((n, peer)) = udp.recv_from(&mut buf).await {
                if let Ok(query) = wire::parse_query(&buf[..n]) {
                    u_counter.fetch_add(1, Ordering::SeqCst);
                    let mut reply = wire::build_response(&query, wire::RCODE_OK, &[], 60);
                    // Set TC (truncation) bit to force TCP retry.
                    reply[2] |= 0x02;
                    let _ = udp.send_to(&reply, peer).await;
                }
            }
        });
        let t_counter = Arc::clone(&tcp_hits);
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = tcp.accept().await {
                let mut len = [0u8; 2];
                if stream.read_exact(&mut len).await.is_ok() {
                    let mut msg = vec![0u8; usize::from(u16::from_be_bytes(len))];
                    if stream.read_exact(&mut msg).await.is_ok() {
                        if let Ok(query) = wire::parse_query(&msg) {
                            t_counter.fetch_add(1, Ordering::SeqCst);
                            let reply =
                                wire::build_response(&query, wire::RCODE_OK, &[answer.into()], 60);
                            let mut framed = (reply.len() as u16).to_be_bytes().to_vec();
                            framed.extend_from_slice(&reply);
                            let _ = stream.write_all(&framed).await;
                        }
                    }
                }
            }
        });
        let dns = runtime(DnsServerMode::Normal, addr, false);
        let resp = wire::parse_response_addrs(
            &udp_ask(dns.listen_addr().unwrap(), "tc.example", wire::TYPE_A).await,
        )
        .unwrap();
        assert_eq!(resp.addrs, vec![IpAddr::from(answer)]);
        assert_eq!(udp_hits.load(Ordering::SeqCst), 1);
        assert_eq!(tcp_hits.load(Ordering::SeqCst), 1);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn ipv6_ula_pool_allocates_aaaa_and_exposes_reserved_gateways() {
    timeout(LIMIT, async {
        let cfg = config(DnsServerMode::FakeIp, "127.0.0.1:9".parse().unwrap());
        let dns = DnsRuntime::start_unpublished(
            &cfg,
            true,
            OutboundGuard::None,
            Some("127.0.0.1:0".parse().unwrap()),
            Duration::from_millis(200),
        )
        .unwrap();
        let svc = dns.service();
        assert!(svc.is_gateway("198.18.0.1".parse().unwrap()));
        assert!(svc.is_gateway("fdfe:dcba:9876::1".parse().unwrap()));
        let server = dns.listen_addr().unwrap();
        let ans =
            wire::parse_response_addrs(&udp_ask(server, "v6only.example", wire::TYPE_AAAA).await)
                .unwrap();
        assert_eq!(ans.addrs.len(), 1);
        let fake6 = ans.addrs[0];
        assert!(fake6.is_ipv6());
        assert!(!svc.is_gateway(fake6));
        assert_eq!(
            svc.classify(fake6),
            FakeLookup::Domain("v6only.example".into())
        );
    })
    .await
    .unwrap();
}

fn context(addr: SocketAddr, rules: Vec<RoutingRule>) -> Arc<EngineContext> {
    Arc::new(EngineContext {
        rules: Arc::new(RuleEngine::new(rules, Vec::new(), RuleAction::Direct)),
        telemetry: Arc::new(TelemetryStore::new()),
        loop_guard: Arc::new(LoopGuard::new()),
        dns_cfg: Arc::new(ArcSwap::from_pointee(DnsAndLeakConfig::default())),
        protection: Arc::new(ArcSwap::from_pointee(AdvancedProtectionConfig::default())),
        mixed_listen_addr: addr.to_string(),
        tun_name: String::new(),
        tun_mtu: 1500,
        tun_ipv6: false,
        port: None,
        stack: Default::default(),
    })
}

fn block_rule(domain: &str) -> RoutingRule {
    RoutingRule {
        id: "block-domain".into(),
        name: "block-domain".into(),
        enabled: true,
        priority: 50,
        processes: vec![],
        domains: vec![domain.into()],
        cidrs: vec![],
        ports: vec![],
        protocol: TransportProtocol::Tcp,
        action: RuleAction::Block,
        via_nic: None,
        nic_missing_policy: Default::default(),
        udp_action: None,
        udp_egress: None,
        match_any_host: false,
        group: None,
        tags: vec![],
        hit_count: 0,
    }
}

async fn connect_via(proxy: SocketAddr, target: &str) -> TcpStream {
    let mut client = TcpStream::connect(proxy).await.unwrap();
    let request = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n");
    client.write_all(request.as_bytes()).await.unwrap();
    client
}

/// Publishing a resolver forgets the looked-up addresses, so the two tests that
/// use them take turns.
static LOOKUPS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A subscribed list of addresses, standing in for a `geoip:` file. The rule
/// data is process-wide, so every test installs the same one.
fn listed_rule(port: &str) -> RoutingRule {
    use proxyfilter_core::rulesets::{install, RuleDataFiles};
    static LIST: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    let path = LIST.get_or_init(|| {
        let path = std::env::temp_dir().join(format!("pf-listed-{}.txt", std::process::id()));
        std::fs::write(&path, "203.0.113.0/24\n127.0.0.0/8\n").unwrap();
        path
    });
    let mut files = RuleDataFiles::default();
    files.lists = vec![("listed".into(), path.clone())];
    install(files);
    RoutingRule {
        id: "listed".into(),
        name: "listed".into(),
        ports: vec![port.into()],
        ..block_rule("list:listed")
    }
}

#[tokio::test]
async fn fake_ip_looks_a_name_up_only_while_a_rule_asks_for_addresses() {
    use proxyfilter_core::rulesets::resolved;
    use proxyfilter_core::FlowQuery;
    let _turn = LOOKUPS.lock().await;
    timeout(LIMIT, async {
        let mock = mock_resolver(Ipv4Addr::new(203, 0, 113, 9)).await;
        let dns = runtime(DnsServerMode::FakeIp, mock.addr, false);
        let server = dns.listen_addr().unwrap();
        let rules = Arc::new(RuleEngine::new(
            vec![block_rule("other.example")],
            Vec::new(),
            RuleAction::Direct,
        ));
        dns.service().follow_rules(Arc::clone(&rules));

        udp_ask(server, "plain.example.com", wire::TYPE_A).await;
        assert_eq!(mock.seen.load(Ordering::SeqCst), 0);

        rules.hot_reload(vec![listed_rule("443")], Vec::new(), RuleAction::Direct);
        let fake = wire::parse_response_addrs(
            &udp_ask(server, "by-address.example.com", wire::TYPE_A).await,
        )
        .unwrap()
        .addrs[0];
        assert!(matches!(
            dns.service().classify(fake),
            FakeLookup::Domain(_)
        ));
        assert_eq!(
            resolved::address("by-address.example.com"),
            Some(Ipv4Addr::new(203, 0, 113, 9).into())
        );
        let seen = mock.seen.load(Ordering::SeqCst);
        assert!(seen > 0);
        // Asked again, the kept address answers.
        udp_ask(server, "by-address.example.com", wire::TYPE_A).await;
        assert_eq!(mock.seen.load(Ordering::SeqCst), seen);
        // The connection only carries the name, and the address rule decides it.
        let outcome = rules.preview(&FlowQuery {
            process_name: "curl",
            process_path: "",
            dst_domain: Some("by-address.example.com"),
            dst_ip: None,
            dst_port: 443,
            protocol: TransportProtocol::Tcp,
        });
        assert_eq!(outcome.rule_id, "listed");
    })
    .await
    .unwrap();
}

/// Only this test publishes the process-wide resolver.
#[tokio::test]
async fn mixed_restores_domain_for_rules_resolves_directly_and_fails_closed() {
    let _turn = LOOKUPS.lock().await;
    timeout(LIMIT, async {
        // The "real" site: the mock resolver answers every name with loopback.
        let site = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let site_port = site.local_addr().unwrap().port();
        let mock = mock_resolver(Ipv4Addr::LOCALHOST).await;
        let dns = runtime(DnsServerMode::FakeIp, mock.addr, true);
        let svc = dns.service();

        let ask = |name: &'static str| {
            let svc = Arc::clone(svc);
            async move {
                let q = wire::build_query(1, name, wire::TYPE_A).unwrap();
                let reply = svc.handle(&q).await.unwrap();
                wire::parse_response_addrs(&reply).unwrap().addrs[0]
            }
        };
        let allowed = ask("allowed.example").await;
        let blocked = ask("blocked.example").await;
        assert_ne!(allowed, blocked);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy = listener.local_addr().unwrap();
        let ctx = context(proxy, vec![block_rule("blocked.example"), listed_rule("9")]);
        let (stop, rx) = watch::channel(false);
        let serving = tokio::spawn(serve_listener(listener, Arc::clone(&ctx), rx));

        // Allowed domain behind a fake IP: Direct, resolved by the mock upstream.
        let mut client = connect_via(proxy, &format!("{allowed}:{site_port}")).await;
        let (mut upstream, _) = site.accept().await.unwrap();
        let mut ok = vec![0u8; 39];
        client.read_exact(&mut ok).await.unwrap();
        assert!(ok.starts_with(b"HTTP/1.1 200"));
        client.write_all(b"ping").await.unwrap();
        let mut got = [0u8; 4];
        upstream.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"ping");
        drop((client, upstream));

        // The domain rule matches even though the app only knew the fake IP.
        let mut denied = connect_via(proxy, &format!("{blocked}:{site_port}")).await;
        let mut head = [0u8; 12];
        denied.read_exact(&mut head).await.unwrap();
        assert_eq!(&head, b"HTTP/1.1 403");
        assert!(timeout(Duration::from_millis(300), site.accept())
            .await
            .is_err());

        // A name the client hands over is looked up for the address rule.
        let mut listed = connect_via(proxy, "listed.example.com:9").await;
        let mut head = [0u8; 12];
        listed.read_exact(&mut head).await.unwrap();
        assert_eq!(&head, b"HTTP/1.1 403");
        // Decided by the rule up front, not refused later while dialing.
        assert_eq!(ctx.rules.hit_snapshot()["listed"], 1);

        // A pool address nobody was ever given is refused and counted.
        let stray = "198.18.250.250";
        let mut refused = connect_via(proxy, &format!("{stray}:{site_port}")).await;
        let mut sink = Vec::new();
        let _ = timeout(Duration::from_secs(3), refused.read_to_end(&mut sink)).await;
        assert!(!sink.starts_with(b"HTTP/1.1 200"));
        assert!(timeout(Duration::from_millis(300), site.accept())
            .await
            .is_err());
        assert_eq!(svc.stats().fail_closed, 1);

        stop.send(true).unwrap();
        serving.await.unwrap();
        drop(dns);
        assert!(proxyfilter_engine::dns::current().is_none());
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn fake_ip_bypasses_stun_turn_ntp_and_captive_domains() {
    timeout(LIMIT, async {
        let real = Ipv4Addr::new(203, 0, 113, 77);
        let mock = mock_resolver(real).await;
        let dns = runtime(DnsServerMode::FakeIp, mock.addr, false);
        let server = dns.listen_addr().unwrap();

        let fake_resp =
            wire::parse_response_addrs(&udp_ask(server, "regular.example", wire::TYPE_A).await)
                .unwrap();
        assert!(dns.service().owns(fake_resp.addrs[0]));
        assert_eq!(mock.seen.load(Ordering::SeqCst), 0);

        for name in [
            "stun.l.google.com",
            "TURN.example.org.",
            "global.stun.twilio.com",
            "time.windows.com",
            "0.pool.ntp.org",
            "ntp.ubuntu.com",
            "www.msftconnecttest.com",
            "captive.apple.com",
        ] {
            let ans =
                wire::parse_response_addrs(&udp_ask(server, name, wire::TYPE_A).await).unwrap();
            assert_eq!(
                ans.addrs,
                vec![IpAddr::from(real)],
                "{name} must resolve to real IP"
            );
            assert!(!dns.service().owns(ans.addrs[0]));
        }
        assert_eq!(mock.seen.load(Ordering::SeqCst), 8);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn resolve_real_hedges_hung_primary_upstream_without_waiting_full_timeout() {
    timeout(LIMIT, async {
        // Primary upstream binds a loopback socket and never replies.
        let dead = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let dead_addr = dead.local_addr().unwrap();
        let answer = Ipv4Addr::new(198, 51, 100, 88);
        let backup = mock_resolver(answer).await;
        let cfg = DnsServerConfig {
            enabled: true,
            mode: DnsServerMode::Normal,
            upstreams: vec![dead_addr.to_string(), backup.addr.to_string()],
            ..DnsServerConfig::default()
        };
        let dns = DnsRuntime::start_unpublished(
            &cfg,
            false,
            OutboundGuard::None,
            None,
            Duration::from_secs(4),
        )
        .unwrap();

        let started = tokio::time::Instant::now();
        let ips = dns.service().resolve_real("hedge.example").await.unwrap();
        let elapsed = started.elapsed();
        assert_eq!(ips, vec![IpAddr::from(answer)]);
        assert!(
            elapsed < Duration::from_millis(2500),
            "hedged resolve_real should not wait for full 4s primary timeout (took {elapsed:?})"
        );
        assert!(backup.seen.load(Ordering::SeqCst) >= 1);

        // When the primary upstream is healthy and fast, the backup is not queried.
        let primary_ok = mock_resolver(Ipv4Addr::new(192, 0, 2, 10)).await;
        let backup_idle = mock_resolver(Ipv4Addr::new(192, 0, 2, 20)).await;
        let fast_cfg = DnsServerConfig {
            enabled: true,
            mode: DnsServerMode::Normal,
            upstreams: vec![primary_ok.addr.to_string(), backup_idle.addr.to_string()],
            ..DnsServerConfig::default()
        };
        let fast_dns = DnsRuntime::start_unpublished(
            &fast_cfg,
            false,
            OutboundGuard::None,
            None,
            Duration::from_secs(4),
        )
        .unwrap();
        let fast_ips = fast_dns
            .service()
            .resolve_real("fast-primary.example")
            .await
            .unwrap();
        assert_eq!(fast_ips, vec![IpAddr::from(Ipv4Addr::new(192, 0, 2, 10))]);
        assert_eq!(backup_idle.seen.load(Ordering::SeqCst), 0);
        drop(dead);
    })
    .await
    .unwrap();
}
