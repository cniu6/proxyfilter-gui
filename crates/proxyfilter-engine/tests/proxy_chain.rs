//! Multi-hop chains through real loopback HTTP CONNECT and SOCKS5 fixtures.
//! Every peer listens on 127.0.0.1 with an ephemeral port.

use arc_swap::ArcSwap;
use parking_lot::Mutex;
use proxyfilter_core::{
    AdvancedProtectionConfig, DefaultRulePolicy, DnsAndLeakConfig, ProxyChain, ProxyGroup,
    ProxyNode, ProxyProtocol, RuleAction, RuleEngine, Tables, TelemetryStore, UpstreamRoute,
};
use proxyfilter_engine::chain;
use proxyfilter_engine::mixed::serve_listener;
use proxyfilter_engine::upstream::UpstreamStream;
use proxyfilter_engine::{EngineContext, LoopGuard};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{copy_bidirectional, AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::time::timeout;

const LIMIT: Duration = Duration::from_secs(10);

/// How a fixture proxy answers.
#[derive(Clone, Copy)]
enum Mode {
    Http,
    Socks5,
    HttpRefuse,
    HttpHugeHead,
}

struct Fixture {
    addr: SocketAddr,
    /// Targets this proxy was asked to reach, in order.
    seen: Arc<Mutex<Vec<String>>>,
}

async fn read_http_head(stream: &mut TcpStream) -> String {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).await.unwrap();
        head.push(byte[0]);
    }
    let line = String::from_utf8(head).unwrap();
    line.split(' ').nth(1).unwrap().to_owned()
}

async fn read_socks_target(stream: &mut TcpStream) -> String {
    let mut greet = [0u8; 3];
    stream.read_exact(&mut greet).await.unwrap();
    assert_eq!(greet, [5, 1, 0]);
    stream.write_all(&[5, 0]).await.unwrap();
    let mut head = [0u8; 4];
    stream.read_exact(&mut head).await.unwrap();
    assert_eq!(&head[..3], &[5, 1, 0]);
    let host = match head[3] {
        1 => {
            let mut ip = [0u8; 4];
            stream.read_exact(&mut ip).await.unwrap();
            std::net::Ipv4Addr::from(ip).to_string()
        }
        3 => {
            let mut len = [0u8; 1];
            stream.read_exact(&mut len).await.unwrap();
            let mut name = vec![0u8; usize::from(len[0])];
            stream.read_exact(&mut name).await.unwrap();
            String::from_utf8(name).unwrap()
        }
        other => panic!("unexpected ATYP {other}"),
    };
    let mut port = [0u8; 2];
    stream.read_exact(&mut port).await.unwrap();
    format!("{host}:{}", u16::from_be_bytes(port))
}

async fn fixture(mode: Mode) -> Fixture {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            let log = Arc::clone(&log);
            tokio::spawn(async move {
                let target = match mode {
                    Mode::Socks5 => read_socks_target(&mut client).await,
                    _ => read_http_head(&mut client).await,
                };
                log.lock().push(target.clone());
                match mode {
                    Mode::HttpRefuse => {
                        let _ = client.write_all(b"HTTP/1.1 403 Forbidden\r\n\r\n").await;
                        return;
                    }
                    Mode::HttpHugeHead => {
                        let filler = format!("HTTP/1.1 200 OK\r\nX: {}\r\n", "a".repeat(9000));
                        let _ = client.write_all(filler.as_bytes()).await;
                        return;
                    }
                    _ => {}
                }
                // Names resolve here, at the proxy in front of the next hop.
                let target = target.replace("localhost", "127.0.0.1");
                let Ok(mut upstream) = TcpStream::connect(&target).await else {
                    return;
                };
                let reply: &[u8] = match mode {
                    Mode::Socks5 => &[5, 0, 0, 1, 127, 0, 0, 1, 0, 0],
                    _ => b"HTTP/1.1 200 Connection Established\r\n\r\n",
                };
                client.write_all(reply).await.unwrap();
                let _ = copy_bidirectional(&mut client, &mut upstream).await;
            });
        }
    });
    Fixture { addr, seen }
}

async fn echo() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut r, mut w) = stream.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    addr
}

fn node(id: &str, fixture: &Fixture, protocol: ProxyProtocol) -> ProxyNode {
    ProxyNode {
        ipsec_psk: None,
        id: id.into(),
        name: id.into(),
        protocol,
        host: fixture.addr.ip().to_string(),
        port: fixture.addr.port(),
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        tls_fragment: false,
        supports_udp: false,
        bind_nic_id: None,
        dns: Vec::new(),
        tags: vec![],
        latency_ms: None,
        healthy: false,
    }
}

fn route(nodes: Vec<ProxyNode>) -> UpstreamRoute {
    let mut nodes = nodes;
    let exit = nodes.pop().unwrap();
    UpstreamRoute { via: nodes, exit }
}

async fn ping<S: AsyncReadExt + AsyncWriteExt + Unpin>(stream: &mut S) {
    stream.write_all(b"ping").await.unwrap();
    let mut got = [0u8; 4];
    timeout(LIMIT, stream.read_exact(&mut got))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&got, b"ping");
}

#[tokio::test]
async fn three_hop_chain_asks_each_proxy_for_the_next_hop_only() {
    let dst = echo().await;
    let (a, b, c) = (
        fixture(Mode::Http).await,
        fixture(Mode::Socks5).await,
        fixture(Mode::Http).await,
    );
    let mut second = node("b", &b, ProxyProtocol::Socks5);
    // A name keeps ATYP=domain so the hop in front of it resolves it.
    second.host = "localhost".into();
    let path = route(vec![
        node("a", &a, ProxyProtocol::Http),
        second,
        node("c", &c, ProxyProtocol::Http),
    ]);
    chain::check_route(&path).unwrap();
    let stream = UpstreamStream::new(TcpStream::connect(a.addr).await.unwrap()).unwrap();
    let stream = chain::reach_exit(stream, &path).await.unwrap();
    let exit = &path.exit;
    let mut stream = chain::tunnel(stream, exit, &dst.ip().to_string(), dst.port())
        .await
        .unwrap();
    ping(&mut stream).await;
    assert_eq!(
        a.seen.lock().as_slice(),
        [format!("localhost:{}", b.addr.port())]
    );
    assert_eq!(b.seen.lock().as_slice(), [c.addr.to_string()]);
    assert_eq!(c.seen.lock().as_slice(), [dst.to_string()]);
}

#[tokio::test]
async fn refused_or_oversized_hop_fails_the_whole_chain() {
    let c = fixture(Mode::Http).await;
    for mode in [Mode::HttpRefuse, Mode::HttpHugeHead] {
        let a = fixture(mode).await;
        let path = route(vec![
            node("a", &a, ProxyProtocol::Http),
            node("c", &c, ProxyProtocol::Http),
        ]);
        let stream = UpstreamStream::new(TcpStream::connect(a.addr).await.unwrap()).unwrap();
        let result = timeout(LIMIT, chain::reach_exit(stream, &path))
            .await
            .unwrap();
        assert!(result.is_err());
    }
    assert!(c.seen.lock().is_empty(), "exit never reached");
}

#[tokio::test]
async fn invalid_credentials_or_missing_cipher_are_rejected_before_dialing() {
    let a = fixture(Mode::Http).await;
    let mut bad_creds = node("a", &a, ProxyProtocol::Http);
    bad_creds.password = Some("x".into());
    let ok = node("b", &a, ProxyProtocol::Socks5);
    assert!(chain::check_route(&route(vec![bad_creds, ok.clone()])).is_err());
    let mut bad_ss = ok.clone();
    bad_ss.protocol = ProxyProtocol::Shadowsocks;
    assert!(chain::check_route(&route(vec![ok.clone(), bad_ss])).is_err());
    let mut bad_tls = ok.clone();
    bad_tls.tls_skip_verify = true;
    assert!(chain::check_route(&route(vec![ok, bad_tls])).is_err());
}

#[tokio::test]
async fn mixed_listener_routes_a_rule_through_a_chain_end_to_end() {
    let dst = echo().await;
    let (a, b) = (fixture(Mode::Socks5).await, fixture(Mode::Http).await);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let group = ProxyGroup {
        id: "exit-group".into(),
        name: "exit".into(),
        members: vec!["b".into()],
        ..Default::default()
    };
    let chain = ProxyChain {
        id: "chain".into(),
        name: "chain".into(),
        hops: vec!["a".into(), "exit-group".into()],
        ..Default::default()
    };
    let rules = RuleEngine::new_with_chains(
        Tables {
            rules: Vec::new(),
            proxies: vec![
                node("a", &a, ProxyProtocol::Socks5),
                node("b", &b, ProxyProtocol::Http),
            ],
            groups: vec![group],
            chains: vec![chain],
        },
        RuleAction::Proxy("chain".into()),
        DefaultRulePolicy::default(),
    );
    let ctx = Arc::new(EngineContext {
        rules: Arc::new(rules),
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
    });
    let (tx, rx) = watch::channel(false);
    let server = tokio::spawn(serve_listener(listener, Arc::clone(&ctx), rx));
    let mut client = TcpStream::connect(addr).await.unwrap();
    client
        .write_all(format!("CONNECT {dst} HTTP/1.1\r\nHost: {dst}\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let ok = b"HTTP/1.1 200 Connection Established\r\n\r\n";
    let mut got = vec![0u8; ok.len()];
    timeout(LIMIT, client.read_exact(&mut got))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got, ok);
    ping(&mut client).await;
    assert_eq!(a.seen.lock().as_slice(), [b.addr.to_string()]);
    assert_eq!(b.seen.lock().as_slice(), [dst.to_string()]);
    drop(client);
    tx.send(true).unwrap();
    server.await.unwrap();
}
