//! The capture engines' relay with a node that has DNS of its own.

use super::*;
use crate::dns::wire as dns_wire;
use crate::LoopGuard;
use arc_swap::ArcSwap;
use proxyfilter_core::{
    AdvancedProtectionConfig, DnsAndLeakConfig, EngineMode, FlowQuery, RuleEngine, TelemetryStore,
};
use std::sync::Mutex;
use std::time::Duration;
use tokio::net::TcpListener;

/// SOCKS5 proxy that is also the resolver at 10.53.53.53, and records what it
/// is asked to reach.
async fn proxy() -> (SocketAddr, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        loop {
            let (mut s, _) = listener.accept().await.unwrap();
            let log = Arc::clone(&log);
            tokio::spawn(async move {
                let mut head = [0u8; 3];
                s.read_exact(&mut head).await.ok()?;
                s.write_all(&[5, 0]).await.ok()?;
                let mut request = [0u8; 4];
                s.read_exact(&mut request).await.ok()?;
                assert_eq!(request[3], 1, "asked for a name");
                let mut ip = [0u8; 4];
                s.read_exact(&mut ip).await.ok()?;
                let port = s.read_u16().await.ok()?;
                let host = Ipv4Addr::from(ip).to_string();
                if request[1] == 3 {
                    let relay = UdpSocket::bind("127.0.0.1:0").await.ok()?;
                    let mut reply = vec![5, 0, 0, 1, 127, 0, 0, 1];
                    reply.extend_from_slice(&relay.local_addr().ok()?.port().to_be_bytes());
                    s.write_all(&reply).await.ok()?;
                    let mut buf = [0u8; 2048];
                    loop {
                        let (n, peer) = relay.recv_from(&mut buf).await.ok()?;
                        let entry = format!("udp {:?}", &buf[3..10]);
                        log.lock().unwrap().push(entry);
                        relay.send_to(&buf[..n], peer).await.ok()?;
                    }
                }
                log.lock().unwrap().push(format!("{host}:{port}"));
                s.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0]).await.ok()?;
                if host == "10.53.53.53" {
                    let len = s.read_u16().await.ok()?;
                    let mut packet = vec![0u8; usize::from(len)];
                    s.read_exact(&mut packet).await.ok()?;
                    let query = dns_wire::parse_query(&packet).ok()?;
                    let ips: &[IpAddr] = if query.qtype == dns_wire::TYPE_A {
                        &[IpAddr::V4(Ipv4Addr::new(192, 0, 2, 7))]
                    } else {
                        &[]
                    };
                    let reply = dns_wire::build_response(&query, dns_wire::RCODE_OK, ips, 60);
                    s.write_all(&(reply.len() as u16).to_be_bytes())
                        .await
                        .ok()?;
                    s.write_all(&reply).await.ok()?;
                }
                Some(())
            });
        }
    });
    (addr, seen)
}

fn target(proxy: SocketAddr, id: &str, dst: SocketAddr, udp: bool) -> UpstreamTarget {
    let node = ProxyNode {
        ipsec_psk: None,
        id: id.into(),
        name: id.into(),
        protocol: ProxyProtocol::Socks5,
        host: proxy.ip().to_string(),
        port: proxy.port(),
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        tls_fragment: false,
        supports_udp: udp,
        bind_nic_id: None,
        dns: vec!["10.53.53.53".into()],
        tags: vec![],
        latency_ms: None,
        healthy: false,
    };
    let action = RuleAction::Proxy(id.into());
    let ctx = Arc::new(crate::EngineContext {
        rules: Arc::new(RuleEngine::new(vec![], vec![node.clone()], action.clone())),
        telemetry: Arc::new(TelemetryStore::new()),
        loop_guard: Arc::new(LoopGuard::new()),
        dns_cfg: Arc::new(ArcSwap::from_pointee(DnsAndLeakConfig::default())),
        protection: Arc::new(ArcSwap::from_pointee(AdvancedProtectionConfig::default())),
        mixed_listen_addr: "127.0.0.1:1".into(),
        tun_name: String::new(),
        tun_mtu: 1500,
        tun_ipv6: false,
        port: None,
        stack: Default::default(),
    });
    let protocol = TransportProtocol::Tcp;
    let outcome = ctx.rules.snapshot().evaluate(&FlowQuery {
        process_name: "",
        process_path: "",
        dst_domain: Some("site.example"),
        dst_ip: Some(dst.ip()),
        dst_port: dst.port(),
        protocol,
    });
    let record = crate::tun::stack::build_record_for(
        EngineMode::Tun,
        "test",
        0,
        "",
        "",
        protocol,
        "10.0.0.2:40000".parse().unwrap(),
        dst,
        &outcome,
        None,
    );
    let flow = ctx.telemetry.begin_flow(record, 0, &action, true);
    UpstreamTarget {
        forwarded: None,
        ctx,
        dst,
        domain: Some("site.example".into()),
        named: true,
        pid: 0,
        process_name: String::new(),
        process_path: String::new(),
        action,
        node: Some(UpstreamRoute::direct(node)),
        nic: None,
        nic_missing_policy: Default::default(),
        guard: OutboundGuard::None,
        flow,
    }
}

#[tokio::test]
async fn tcp_and_udp_reach_the_address_the_nodes_dns_gave() {
    tokio::time::timeout(Duration::from_secs(10), async {
        let (addr, seen) = proxy().await;
        let dst: SocketAddr = "198.51.100.1:5000".parse().unwrap();
        let req = target(addr, "tun-tcp", dst, false);
        connect_tcp(&req, dst).await.unwrap();
        assert_eq!(*seen.lock().unwrap(), ["10.53.53.53:53", "192.0.2.7:5000"]);
        seen.lock().unwrap().clear();

        let req = target(addr, "tun-udp", dst, true);
        let (to_up, rx) = mpsc::channel(4);
        let (reply, mut replies) = mpsc::channel(4);
        let src: SocketAddr = "10.0.0.2:40000".parse().unwrap();
        tokio::spawn(run_udp(
            req,
            src,
            Duration::from_secs(5),
            rx,
            UdpReply::Payload(reply),
        ));
        to_up.send(b"ping".to_vec()).await.unwrap();
        assert_eq!(replies.recv().await.unwrap(), b"ping");
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen[0], "10.53.53.53:53");
        // IPv4 address type, 192.0.2.7, port 5000.
        assert_eq!(seen.last().unwrap(), "udp [1, 192, 0, 2, 7, 19, 136]");
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn dns_goes_over_tcp_through_a_node_without_udp() {
    tokio::time::timeout(Duration::from_secs(10), async {
        let (addr, seen) = proxy().await;
        let dst: SocketAddr = "10.53.53.53:53".parse().unwrap();
        let mut req = target(addr, "tcp-only", dst, false);
        req.domain = None;
        req.named = false;
        let (to_up, rx) = mpsc::channel(4);
        let (reply, mut replies) = mpsc::channel(4);
        let src: SocketAddr = "10.0.0.2:40000".parse().unwrap();
        tokio::spawn(run_udp(
            req,
            src,
            Duration::from_secs(5),
            rx,
            UdpReply::Payload(reply),
        ));
        let query = dns_wire::build_query(7, "site.example", dns_wire::TYPE_A).unwrap();
        to_up.send(query).await.unwrap();
        let answer = dns_wire::parse_response_addrs(&replies.recv().await.unwrap()).unwrap();
        assert_eq!(answer.addrs, [IpAddr::V4(Ipv4Addr::new(192, 0, 2, 7))]);
        assert_eq!(*seen.lock().unwrap(), ["10.53.53.53:53"]);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn bytes_from_upstream_wake_and_unstalled_uploads_skip_wake() {
    tokio::time::timeout(Duration::from_secs(10), async {
        let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dst = server.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut peer, _) = server.accept().await.unwrap();
            let mut buf = [0u8; 4];
            peer.read_exact(&mut buf).await.unwrap();
            peer.write_all(b"hello").await.unwrap();
        });
        let mut req = target(dst, "direct", dst, false);
        req.domain = None;
        req.named = false;
        req.action = RuleAction::Direct;
        req.node = None;
        let wakes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&wakes);
        let wake: crate::tun::device::Waker = Arc::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        let rx_stalled = AtomicBool::new(false);
        let (to_up, rx) = mpsc::channel(4);
        let (from_up, mut replies) = mpsc::channel(4);
        to_up.send(b"ping".to_vec()).await.unwrap();
        drop(to_up);
        let reset = AtomicBool::new(false);
        run_tcp(req, Vec::new(), rx, from_up, &reset, &wake, &rx_stalled).await;
        assert_eq!(replies.recv().await.unwrap(), b"hello");
        // Only the downstream reply should wake; the unstalled upload chunk must not.
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn socks5_udp_associate_sends_zero_address_and_learns_peer_from_first_datagram() {
    tokio::time::timeout(Duration::from_secs(10), async {
        // Test IPv4 (0.0.0.0:0) and, when available on host, IPv6 ([::]:0).
        let mut cases: Vec<(&str, IpAddr, u8)> =
            vec![("127.0.0.1:0", IpAddr::V4(Ipv4Addr::UNSPECIFIED), 1)];
        if TcpListener::bind("[::1]:0").await.is_ok() {
            cases.push(("[::1]:0", IpAddr::V6(Ipv6Addr::UNSPECIFIED), 4));
        }

        for (bind_addr, expected_ip, expected_atyp) in cases {
            let tcp = TcpListener::bind(bind_addr).await.unwrap();
            let proxy_addr = tcp.local_addr().unwrap();
            let udp = UdpSocket::bind(bind_addr).await.unwrap();
            let relay_port = udp.local_addr().unwrap().port();
            let assoc_seen = Arc::new(Mutex::new(None::<(u8, IpAddr, u16)>));
            let seen_clone = Arc::clone(&assoc_seen);
            let (done_tx, done_rx) = tokio::sync::oneshot::channel::<()>();

            let server = tokio::spawn(async move {
                let (mut ctl, _) = tcp.accept().await.unwrap();
                let mut greet = [0u8; 3];
                ctl.read_exact(&mut greet).await.unwrap();
                ctl.write_all(&[5, 0]).await.unwrap();

                let mut head = [0u8; 4];
                ctl.read_exact(&mut head).await.unwrap();
                assert_eq!(&head[..3], &[5, 3, 0]);
                let atyp = head[3];
                let ip = match atyp {
                    1 => {
                        let mut b = [0u8; 4];
                        ctl.read_exact(&mut b).await.unwrap();
                        IpAddr::V4(Ipv4Addr::from(b))
                    }
                    4 => {
                        let mut b = [0u8; 16];
                        ctl.read_exact(&mut b).await.unwrap();
                        IpAddr::V6(Ipv6Addr::from(b))
                    }
                    other => panic!("unexpected ATYP {other}"),
                };
                let port = ctl.read_u16().await.unwrap();
                *seen_clone.lock().unwrap() = Some((atyp, ip, port));

                let mut rep = vec![5, 0, 0, atyp];
                match ip {
                    IpAddr::V4(_) => rep.extend_from_slice(&[0; 4]),
                    IpAddr::V6(_) => rep.extend_from_slice(&[0; 16]),
                }
                rep.extend_from_slice(&relay_port.to_be_bytes());
                ctl.write_all(&rep).await.unwrap();

                // Learn peer from the first UDP datagram and echo it back,
                // keeping the TCP control connection alive until the client finishes.
                let mut buf = [0u8; 2048];
                let (n, peer) = udp.recv_from(&mut buf).await.unwrap();
                udp.send_to(&buf[..n], peer).await.unwrap();
                let _ = done_rx.await;
                drop(ctl);
            });

            let dst: SocketAddr = if expected_atyp == 4 {
                "[2001:db8::5]:19132".parse().unwrap()
            } else {
                "198.51.100.5:19132".parse().unwrap()
            };
            let mut req = target(proxy_addr, "assoc-zero", dst, true);
            req.domain = None;
            req.named = false;
            req.node.as_mut().unwrap().exit.dns.clear();
            let (to_up, rx) = mpsc::channel(4);
            let (reply_tx, mut replies) = mpsc::channel(4);
            let src: SocketAddr = if expected_atyp == 4 {
                "[fd00::2]:40001".parse().unwrap()
            } else {
                "10.0.0.2:40001".parse().unwrap()
            };
            let task = tokio::spawn(run_udp(
                req,
                src,
                Duration::from_secs(5),
                rx,
                UdpReply::Payload(reply_tx),
            ));
            to_up.send(b"hello-zero".to_vec()).await.unwrap();
            assert_eq!(replies.recv().await.unwrap(), b"hello-zero");
            let _ = done_tx.send(());
            drop(to_up);
            let _ = task.await;
            server.await.unwrap();

            assert_eq!(
                *assoc_seen.lock().unwrap(),
                Some((expected_atyp, expected_ip, 0)),
                "SOCKS5 UDP ASSOCIATE must advertise wildcard zero address for {bind_addr}"
            );
        }
    })
    .await
    .unwrap();
}
