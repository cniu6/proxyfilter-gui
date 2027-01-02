//! Proxy chains stacked every way: each protocol in each position, group hops of
//! every strategy, and every local entrance. Everything listens on loopback.

use crate::chain;
use crate::forward::PortForwardWorker;
use crate::mixed::{serve_listener, PortBinding};
use crate::udp_chain::tests as udp_fixtures;
use crate::upstream::{shadowsocks, UpstreamStream};
use crate::EngineContext;
use parking_lot::Mutex;
use proxyfilter_core::{
    DefaultRulePolicy, PortForward, PortForwardProtocol, ProxyChain, ProxyGroup,
    ProxyGroupStrategy, ProxyNode, ProxyPort, ProxyProtocol, RuleAction, RuleEngine,
    ShadowsocksCipher, Tables, TransportProtocol, UpstreamRoute,
};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::io::{copy_bidirectional, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::watch;
use tokio::time::timeout;

const LIMIT: Duration = Duration::from_secs(10);

const PROTOCOLS: [ProxyProtocol; 5] = [
    ProxyProtocol::Http,
    ProxyProtocol::Https,
    ProxyProtocol::Socks4a,
    ProxyProtocol::Socks5,
    ProxyProtocol::Shadowsocks,
];

const CIPHERS: [ShadowsocksCipher; 3] = [
    ShadowsocksCipher::Aes128Gcm,
    ShadowsocksCipher::Aes256Gcm,
    ShadowsocksCipher::Chacha20IetfPoly1305,
];

/// The Shadowsocks password of this run, made at run time.
fn secret() -> &'static str {
    static SECRET: OnceLock<String> = OnceLock::new();
    SECRET.get_or_init(udp_fixtures::random_password)
}

type Seen = Arc<Mutex<Vec<String>>>;

/// A proxy server of one protocol and what it was asked to reach.
struct Server {
    node: ProxyNode,
    seen: Seen,
}

fn tls_acceptor() -> tokio_rustls::TlsAcceptor {
    use tokio_rustls::rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
    use tokio_rustls::rustls::ServerConfig;
    let key = rcgen::KeyPair::generate().unwrap();
    let cert = rcgen::CertificateParams::new(vec!["localhost".to_owned()])
        .unwrap()
        .self_signed(&key)
        .unwrap();
    #[expect(
        deprecated,
        reason = "rustls 0.23.49 flags ring's lack of post-quantum key exchange"
    )]
    let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![cert.der().clone()],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der())),
        )
        .unwrap();
    tokio_rustls::TlsAcceptor::from(Arc::new(config))
}

async fn read_address<S: AsyncRead + Unpin>(s: &mut S, atyp: u8) -> std::io::Result<String> {
    let host = match atyp {
        1 => {
            let mut ip = [0; 4];
            s.read_exact(&mut ip).await?;
            std::net::Ipv4Addr::from(ip).to_string()
        }
        3 => {
            let mut name = vec![0; usize::from(s.read_u8().await?)];
            s.read_exact(&mut name).await?;
            String::from_utf8(name).unwrap()
        }
        other => panic!("unexpected address type {other}"),
    };
    Ok(format!("{host}:{}", s.read_u16().await?))
}

async fn until<S: AsyncRead + Unpin>(s: &mut S, end: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut got = Vec::new();
    while !got.ends_with(end) {
        got.push(s.read_u8().await?);
    }
    Ok(got)
}

/// Reach `target` for `client`, saying `reply` once connected.
async fn forward<S: AsyncRead + AsyncWrite + Unpin>(
    mut client: S,
    target: String,
    reply: &[u8],
    seen: &Seen,
) {
    seen.lock().push(target.clone());
    let Ok(mut onward) = TcpStream::connect(target).await else {
        return;
    };
    if client.write_all(reply).await.is_ok() && client.flush().await.is_ok() {
        let _ = copy_bidirectional(&mut client, &mut onward).await;
    }
}

async fn http<S: AsyncRead + AsyncWrite + Unpin>(mut s: S, seen: &Seen) -> std::io::Result<()> {
    let head = String::from_utf8(until(&mut s, b"\r\n\r\n").await?).unwrap();
    let target = head.split(' ').nth(1).unwrap().to_owned();
    forward(s, target, b"HTTP/1.1 200 OK\r\n\r\n", seen).await;
    Ok(())
}

async fn socks4a(mut s: TcpStream, seen: &Seen) -> std::io::Result<()> {
    assert_eq!((s.read_u8().await?, s.read_u8().await?), (4, 1));
    let port = s.read_u16().await?;
    let mut ip = [0; 4];
    s.read_exact(&mut ip).await?;
    until(&mut s, &[0]).await?;
    let host = if ip[..3] == [0, 0, 0] && ip[3] != 0 {
        let mut name = until(&mut s, &[0]).await?;
        name.pop();
        String::from_utf8(name).unwrap()
    } else {
        std::net::Ipv4Addr::from(ip).to_string()
    };
    forward(
        s,
        format!("{host}:{port}"),
        &[0, 90, 0, 0, 0, 0, 0, 0],
        seen,
    )
    .await;
    Ok(())
}

async fn socks5(mut s: TcpStream, seen: &Seen) -> std::io::Result<()> {
    let mut greeting = [0; 3];
    s.read_exact(&mut greeting).await?;
    s.write_all(&[5, 0]).await?;
    let mut head = [0; 4];
    s.read_exact(&mut head).await?;
    let target = read_address(&mut s, head[3]).await?;
    forward(s, target, &[5, 0, 0, 1, 127, 0, 0, 1, 0, 0], seen).await;
    Ok(())
}

async fn server(protocol: ProxyProtocol, cipher: ShadowsocksCipher) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut node = udp_fixtures::node(listener.local_addr().unwrap(), protocol);
    node.supports_udp = false;
    if protocol == ProxyProtocol::Shadowsocks {
        node.cipher = Some(cipher);
        node.password = Some(secret().into());
    }
    node.tls_skip_verify = protocol == ProxyProtocol::Https;
    let seen: Seen = Default::default();
    let log = Arc::clone(&seen);
    let acceptor = tls_acceptor();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (log, acceptor) = (Arc::clone(&log), acceptor.clone());
            tokio::spawn(async move {
                let _ = match protocol {
                    ProxyProtocol::Http => http(stream, &log).await,
                    ProxyProtocol::Https => match acceptor.accept(stream).await {
                        Ok(stream) => http(stream, &log).await,
                        Err(error) => Err(error),
                    },
                    ProxyProtocol::Socks4a => socks4a(stream, &log).await,
                    ProxyProtocol::Socks5 => socks5(stream, &log).await,
                    ProxyProtocol::L2tp | ProxyProtocol::Pptp => {
                        unreachable!("no local VPN server in these tests")
                    }
                    ProxyProtocol::Shadowsocks => {
                        let mut s = shadowsocks::ShadowsocksStream::new(stream, cipher, secret());
                        match s.read_u8().await {
                            Ok(atyp) => match read_address(&mut s, atyp).await {
                                Ok(target) => {
                                    forward(s, target, &[], &log).await;
                                    Ok(())
                                }
                                Err(error) => Err(error),
                            },
                            Err(error) => Err(error),
                        }
                    }
                };
            });
        }
    });
    Server { node, seen }
}

/// Answers `ping` with `ping`, and an HTTP request with its request line.
async fn target() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0; 4096];
                while let Ok(n) = s.read(&mut buf).await {
                    if n == 0 || s.write_all(&buf[..n]).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    addr
}

async fn echoes<S: AsyncRead + AsyncWrite + Unpin>(s: &mut S, what: &str) {
    let sent = [0x5au8; 40_000];
    let mut got = vec![0; sent.len()];
    timeout(LIMIT, async {
        s.write_all(b"ping").await.unwrap();
        s.flush().await.unwrap();
        s.read_exact(&mut got[..4]).await.unwrap();
        assert_eq!(&got[..4], b"ping", "{what}");
        // More than one Shadowsocks chunk and TLS record.
        s.write_all(&sent).await.unwrap();
        s.flush().await.unwrap();
        s.read_exact(&mut got).await.unwrap();
    })
    .await
    .unwrap_or_else(|_| panic!("{what}: no echo"));
    assert!(got == sent, "{what}: bytes changed");
}

/// Dial `hops` as every engine does and check each proxy was asked for the
/// next one only.
async fn through(hops: &[&Server], to: SocketAddr, what: &str) {
    let mut via: Vec<ProxyNode> = hops.iter().map(|s| s.node.clone()).collect();
    let exit = via.pop().unwrap();
    let route = UpstreamRoute { via, exit };
    for hop in hops {
        hop.seen.lock().clear();
    }
    chain::check_route(&route).unwrap();
    let entry = (route.entry().host.clone(), route.entry().port);
    let tcp = TcpStream::connect(entry).await.unwrap();
    let mut stream = timeout(
        LIMIT,
        chain::connect_route(
            UpstreamStream::new(tcp).unwrap(),
            &route,
            &to.ip().to_string(),
            to.port(),
        ),
    )
    .await
    .unwrap_or_else(|_| panic!("{what}: dial timed out"))
    .unwrap_or_else(|error| panic!("{what}: {error:#}"));
    echoes(&mut stream, what).await;
    for (i, hop) in hops.iter().enumerate() {
        let next = hops.get(i + 1).map_or_else(
            || to.to_string(),
            |n| format!("{}:{}", n.node.host, n.node.port),
        );
        assert_eq!(hop.seen.lock().as_slice(), [next], "{what}: hop {i}");
    }
}

#[tokio::test]
async fn every_protocol_in_every_position_of_a_three_hop_chain() {
    let mut positions = Vec::new();
    for _ in 0..3 {
        let mut servers = Vec::new();
        for protocol in PROTOCOLS {
            servers.push(server(protocol, CIPHERS[2]).await);
        }
        positions.push(servers);
    }
    let to = target().await;
    for a in &positions[0] {
        for b in &positions[1] {
            let what = format!("{:?} -> {:?}", a.node.protocol, b.node.protocol);
            through(&[a, b], to, &what).await;
            for c in &positions[2] {
                through(&[a, b, c], to, &format!("{what} -> {:?}", c.node.protocol)).await;
            }
        }
    }
}

#[tokio::test]
async fn eight_hops_of_mixed_protocols_and_every_cipher() {
    let mut hops = Vec::new();
    for i in 0..proxyfilter_core::MAX_CHAIN_HOPS {
        hops.push(server(PROTOCOLS[(i + 4) % 5], CIPHERS[i % 3]).await);
    }
    // The same protocol twice in a row is its own case.
    for cipher in CIPHERS {
        hops.push(server(ProxyProtocol::Shadowsocks, cipher).await);
        hops.push(server(ProxyProtocol::Https, cipher).await);
        hops.push(server(ProxyProtocol::Https, cipher).await);
    }
    let to = target().await;
    let (mixed, doubled) = hops.split_at(proxyfilter_core::MAX_CHAIN_HOPS);
    through(&mixed.iter().collect::<Vec<_>>(), to, "eight hops").await;
    for three in doubled.chunks(3) {
        let what = "Shadowsocks, then HTTPS twice";
        through(&three.iter().collect::<Vec<_>>(), to, what).await;
    }
}

fn context(
    servers: &[&Server],
    groups: Vec<ProxyGroup>,
    chains: Vec<ProxyChain>,
    action: &str,
) -> Arc<EngineContext> {
    let ctx = crate::transparent::tests::ctx(RuleAction::Direct);
    let mut ctx = Arc::try_unwrap(ctx).ok().unwrap();
    ctx.rules = Arc::new(RuleEngine::new_with_chains(
        Tables {
            rules: Vec::new(),
            proxies: servers.iter().map(|s| s.node.clone()).collect(),
            groups,
            chains,
        },
        RuleAction::Proxy(action.into()),
        DefaultRulePolicy::default(),
    ));
    Arc::new(ctx)
}

fn chain_of(id: &str, hops: &[&str]) -> ProxyChain {
    ProxyChain {
        id: id.into(),
        name: id.into(),
        hops: hops.iter().map(|h| (*h).into()).collect(),
        ..Default::default()
    }
}

fn group_of(id: &str, strategy: ProxyGroupStrategy, members: &[&str]) -> ProxyGroup {
    ProxyGroup {
        id: id.into(),
        name: id.into(),
        strategy,
        members: members.iter().map(|m| (*m).into()).collect(),
        ..Default::default()
    }
}

/// How an application reaches the local listener.
#[derive(Debug, Clone, Copy)]
enum Client {
    Connect,
    Socks5,
    Socks4a,
    PlainHttp,
}

const CLIENTS: [Client; 4] = [
    Client::Connect,
    Client::Socks5,
    Client::Socks4a,
    Client::PlainHttp,
];

async fn request(listener: SocketAddr, client: Client, to: SocketAddr, what: &str) {
    let what = format!("{what}, {client:?}");
    let mut s = TcpStream::connect(listener).await.unwrap();
    let port = to.port().to_be_bytes();
    timeout(LIMIT, async {
        match client {
            Client::Connect => {
                s.write_all(format!("CONNECT {to} HTTP/1.1\r\nHost: {to}\r\n\r\n").as_bytes())
                    .await
                    .unwrap();
                let head = until(&mut s, b"\r\n\r\n").await.unwrap();
                assert!(head.starts_with(b"HTTP/1.1 200"), "{what}");
            }
            Client::Socks5 => {
                s.write_all(&[5, 1, 0]).await.unwrap();
                s.read_exact(&mut [0; 2]).await.unwrap();
                s.write_all(&[5, 1, 0, 1, 127, 0, 0, 1, port[0], port[1]])
                    .await
                    .unwrap();
                let mut reply = [0; 10];
                s.read_exact(&mut reply).await.unwrap();
                assert_eq!(reply[1], 0, "{what}");
            }
            Client::Socks4a => {
                s.write_all(&[4, 1, port[0], port[1], 127, 0, 0, 1, 0])
                    .await
                    .unwrap();
                let mut reply = [0; 8];
                s.read_exact(&mut reply).await.unwrap();
                assert_eq!(reply[1], 90, "{what}");
            }
            Client::PlainHttp => {
                s.write_all(format!("GET http://{to}/x HTTP/1.1\r\nHost: {to}\r\n\r\n").as_bytes())
                    .await
                    .unwrap();
                let echoed = until(&mut s, b"\r\n\r\n").await.unwrap();
                assert!(echoed.starts_with(b"GET /x HTTP/1.1\r\n"), "{what}");
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what}: no answer"));
    if !matches!(client, Client::PlainHttp) {
        echoes(&mut s, &what).await;
    }
}

/// Every kind of client against one local listener serving `ctx`.
async fn every_client(listener: TcpListener, ctx: Arc<EngineContext>, what: &str) {
    let addr = listener.local_addr().unwrap();
    let (stop, rx) = watch::channel(false);
    let serving = tokio::spawn(serve_listener(listener, ctx, rx));
    let to = target().await;
    for client in CLIENTS {
        request(addr, client, to, what).await;
    }
    stop.send(true).unwrap();
    serving.await.unwrap();
}

#[tokio::test]
async fn every_client_reaches_a_chain_through_the_mixed_listener() {
    let mut servers = Vec::new();
    for protocol in PROTOCOLS {
        servers.push(server(protocol, CIPHERS[0]).await);
    }
    let all: Vec<&Server> = servers.iter().collect();
    for exit in 0..servers.len() {
        let entry = (exit + 1) % servers.len();
        let hops = [
            servers[entry].node.id.clone(),
            servers[exit].node.id.clone(),
        ];
        let ctx = context(
            &all,
            Vec::new(),
            vec![chain_of("ch", &[&hops[0], &hops[1]])],
            "ch",
        );
        every_client(
            TcpListener::bind("127.0.0.1:0").await.unwrap(),
            ctx,
            &format!("exit {:?}", servers[exit].node.protocol),
        )
        .await;
    }
}

#[tokio::test]
async fn groups_of_every_strategy_work_as_hops_and_around_chains() {
    use ProxyGroupStrategy::{AutoFastest, Failover, LoadBalance, Manual, Random};
    let a = server(ProxyProtocol::Socks5, CIPHERS[0]).await;
    let b = server(ProxyProtocol::Http, CIPHERS[0]).await;
    let c = server(ProxyProtocol::Shadowsocks, CIPHERS[1]).await;
    let d = server(ProxyProtocol::Https, CIPHERS[0]).await;
    let all = [&a, &b, &c, &d];
    let (ia, ib, ic, id) = (&a.node.id, &b.node.id, &c.node.id, &d.node.id);
    for strategy in [Manual, Failover, AutoFastest, LoadBalance, Random] {
        // A group, and a group inside a group, as hops.
        let ctx = context(
            &all,
            vec![
                group_of("front", strategy, &[ia, ib]),
                group_of("inner", strategy, &[ic, id]),
                group_of("back", strategy, &["inner"]),
            ],
            vec![chain_of("ch", &["front", "back"])],
            "ch",
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        every_client(listener, ctx, &format!("{strategy:?} hops")).await;
        // Chains as the members of a group, and of a group around that one.
        let ctx = context(
            &all,
            vec![
                group_of("of-chains", strategy, &["one", "two"]),
                group_of("outer", strategy, &["of-chains"]),
            ],
            vec![chain_of("one", &[ia, ib]), chain_of("two", &[ic, id])],
            "outer",
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        every_client(listener, ctx, &format!("{strategy:?} over chains")).await;
    }
}

#[tokio::test]
async fn a_proxy_port_and_a_port_forward_pinned_to_a_chain() {
    let a = server(ProxyProtocol::Shadowsocks, CIPHERS[2]).await;
    let b = server(ProxyProtocol::Https, CIPHERS[0]).await;
    let c = server(ProxyProtocol::Socks5, CIPHERS[0]).await;
    let all = [&a, &b, &c];
    let hops = [a.node.id.as_str(), b.node.id.as_str(), c.node.id.as_str()];
    for pinned in ["ch", "around"] {
        let groups = vec![group_of("around", ProxyGroupStrategy::Manual, &["ch"])];
        let chains = vec![chain_of("ch", &hops)];
        // The default action is direct, so only the pin sends it up the chain.
        let ctx = context(&all, groups.clone(), chains.clone(), &a.node.id);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let config = ProxyPort {
            id: "p".into(),
            name: "p".into(),
            enabled: true,
            listen_addr: listener.local_addr().unwrap().to_string(),
            proxy_id: Some(pinned.into()),
            follow_rules: false,
            ..ProxyPort::default()
        };
        let binding = Arc::new(PortBinding::staged(&config, Default::default()).unwrap());
        binding.activate();
        let mut port_ctx = Arc::try_unwrap(context(&all, groups, chains, &a.node.id))
            .ok()
            .unwrap();
        port_ctx.port = Some(binding);
        c.seen.lock().clear();
        every_client(listener, Arc::new(port_ctx), &format!("port on {pinned}")).await;
        assert_eq!(c.seen.lock().len(), CLIENTS.len(), "port on {pinned}");

        let to = target().await;
        let listen = free_port().await;
        let forward = PortForward {
            id: "f".into(),
            name: "f".into(),
            enabled: true,
            listen_addr: listen.to_string(),
            protocol: PortForwardProtocol::Tcp,
            target_host: to.ip().to_string(),
            target_port: to.port(),
            proxy_id: Some(pinned.into()),
            ..PortForward::default()
        };
        let worker = PortForwardWorker::start(forward, ctx, Default::default()).unwrap();
        c.seen.lock().clear();
        let mut s = TcpStream::connect(listen).await.unwrap();
        echoes(&mut s, &format!("forward on {pinned}")).await;
        assert_eq!(c.seen.lock().as_slice(), [to.to_string()]);
        worker.stop();
    }
}

/// A proxy that carries TCP and datagrams, and how many datagrams it relayed.
/// A Shadowsocks server listens for both on one port.
async fn udp_hop(protocol: ProxyProtocol) -> (ProxyNode, Arc<AtomicUsize>) {
    if protocol != ProxyProtocol::Shadowsocks {
        let (addr, forwarded) = udp_fixtures::socks5_server().await;
        return (udp_fixtures::node(addr, protocol), forwarded);
    }
    // The port was picked for TCP. Windows reserves some ranges for UDP alone
    // and refuses the bind there, so take another server then. It hands ports
    // out in order and reserves them by the hundred, so try well past one range.
    for _ in 0..256 {
        let mut node = server(protocol, ShadowsocksCipher::Aes256Gcm).await.node;
        let Ok(socket) = UdpSocket::bind(("127.0.0.1", node.port)).await else {
            continue;
        };
        let forwarded = udp_fixtures::shadowsocks_relay(socket, &node);
        node.supports_udp = true;
        return (node, forwarded);
    }
    panic!("no port free for both TCP and UDP");
}

async fn free_port() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    listener.local_addr().unwrap()
}

#[tokio::test]
async fn udp_passes_every_pair_and_triple_that_can_carry_it() {
    let udp = [ProxyProtocol::Socks5, ProxyProtocol::Shadowsocks];
    let mut shapes: Vec<Vec<ProxyProtocol>> = Vec::new();
    for a in udp {
        for b in udp {
            shapes.push(vec![a, b]);
            shapes.extend(udp.iter().map(|&c| vec![a, b, c]));
        }
    }
    for shape in shapes {
        let mut via = Vec::new();
        let mut counts = Vec::new();
        for protocol in &shape {
            let (node, count) = udp_hop(*protocol).await;
            via.push(node);
            counts.push(count);
        }
        let exit = via.pop().unwrap();
        let route = UpstreamRoute { via, exit };
        assert!(route.carries_udp(), "{shape:?}");
        let entry = SocketAddr::new("127.0.0.1".parse().unwrap(), route.entry().port);
        udp_fixtures::round_trip(&route, entry).await;
        for (i, count) in counts.iter().enumerate() {
            assert_eq!(count.load(Ordering::SeqCst), 1, "{shape:?}: hop {i}");
        }
    }
}

#[tokio::test]
async fn a_udp_port_forward_goes_up_a_chain_or_a_group_of_chains() {
    for pinned in ["ch", "around"] {
        // The Shadowsocks fixture serves one client, so each pin gets its own.
        let (first, first_count) = udp_hop(ProxyProtocol::Shadowsocks).await;
        let (second, second_count) = udp_hop(ProxyProtocol::Socks5).await;
        let hops = [first.id.clone(), second.id.clone()];
        let ctx = crate::transparent::tests::ctx(RuleAction::Direct);
        ctx.rules.hot_reload_with_chains(
            Tables {
                rules: Vec::new(),
                proxies: vec![first.clone(), second.clone()],
                groups: vec![group_of("around", ProxyGroupStrategy::Manual, &["ch"])],
                chains: vec![chain_of("ch", &[&hops[0], &hops[1]])],
            },
            RuleAction::Direct,
            DefaultRulePolicy::default(),
        );
        assert!(ctx
            .rules
            .snapshot()
            .lookup_route_for("ch", TransportProtocol::Udp)
            .is_some_and(|route| route.carries_udp()));
        let to = udp_fixtures::echo().await;
        let listen = free_port().await;
        let forward = PortForward {
            id: "f".into(),
            name: "f".into(),
            enabled: true,
            listen_addr: listen.to_string(),
            protocol: PortForwardProtocol::Udp,
            target_host: to.ip().to_string(),
            target_port: to.port(),
            proxy_id: Some(pinned.into()),
            ..PortForward::default()
        };
        let worker = PortForwardWorker::start(forward, ctx, Default::default()).unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        client.send_to(b"ping", listen).await.unwrap();
        let mut buf = [0; 16];
        let (n, _) = timeout(LIMIT, client.recv_from(&mut buf))
            .await
            .unwrap_or_else(|_| panic!("forward on {pinned}: no echo"))
            .unwrap();
        assert_eq!(&buf[..n], b"ping");
        assert_eq!(first_count.load(Ordering::SeqCst), 1, "{pinned}");
        assert_eq!(second_count.load(Ordering::SeqCst), 1, "{pinned}");
        worker.stop();
    }
}

#[tokio::test]
async fn a_udp_port_forward_to_a_name_goes_through_a_single_node() {
    for protocol in [ProxyProtocol::Socks5, ProxyProtocol::Shadowsocks] {
        let (node, count) = udp_hop(protocol).await;
        let ctx = crate::transparent::tests::ctx(RuleAction::Direct);
        ctx.rules.hot_reload_with_chains(
            Tables {
                rules: Vec::new(),
                proxies: vec![node.clone()],
                groups: Vec::new(),
                chains: Vec::new(),
            },
            RuleAction::Direct,
            DefaultRulePolicy::default(),
        );
        let to = udp_fixtures::echo().await;
        let listen = free_port().await;
        let forward = PortForward {
            id: "f".into(),
            name: "f".into(),
            enabled: true,
            listen_addr: listen.to_string(),
            protocol: PortForwardProtocol::Udp,
            target_host: "localhost".into(),
            target_port: to.port(),
            proxy_id: Some(node.id.clone()),
            ..PortForward::default()
        };
        let worker = PortForwardWorker::start(forward, ctx, Default::default()).unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let mut buf = [0; 16];
        // Twice: the second datagram travels on the open session.
        for ping in [b"ping", b"pong"] {
            client.send_to(ping, listen).await.unwrap();
            let (n, _) = timeout(LIMIT, client.recv_from(&mut buf))
                .await
                .unwrap_or_else(|_| panic!("{protocol:?}: no echo"))
                .unwrap();
            assert_eq!(&buf[..n], ping);
        }
        assert_eq!(count.load(Ordering::SeqCst), 2, "{protocol:?}");
        worker.stop();
    }
}

/// A VPN node against a real server, named as in `vpn/server_tests.rs`.
/// `PROXYFILTER_L2TP_BACK` is an address of this machine the VPN server can
/// reach, and `PROXYFILTER_L2TP_BACK_NAME` a name only its resolver knows for it.
#[tokio::test]
#[ignore = "needs a real L2TP server"]
async fn a_vpn_node_works_alone_and_as_the_first_hop() {
    let value = std::env::var("PROXYFILTER_L2TP_TEST").expect("PROXYFILTER_L2TP_TEST");
    let mut parts = value.split(',');
    let address: SocketAddr = parts.next().unwrap().parse().unwrap();
    let mut vpn = udp_fixtures::node(address, ProxyProtocol::L2tp);
    vpn.id = "vpn".into();
    vpn.username = parts.next().map(str::to_owned);
    vpn.password = parts.next().map(str::to_owned);
    vpn.ipsec_psk = std::env::var("PROXYFILTER_L2TP_PSK").ok();
    let echo: SocketAddr = parts.next().unwrap().parse().unwrap();
    let back: std::net::IpAddr = std::env::var("PROXYFILTER_L2TP_BACK")
        .expect("PROXYFILTER_L2TP_BACK")
        .parse()
        .unwrap();
    let name = std::env::var("PROXYFILTER_L2TP_BACK_NAME").expect("PROXYFILTER_L2TP_BACK_NAME");

    // A second hop the VPN server can reach: a SOCKS5 proxy on this machine.
    let listener = TcpListener::bind((back, 0)).await.unwrap();
    let seen: Seen = Default::default();
    let mut second = udp_fixtures::node(listener.local_addr().unwrap(), ProxyProtocol::Socks5);
    second.supports_udp = false;
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let log = Arc::clone(&log);
            tokio::spawn(async move { socks5(stream, &log).await });
        }
    });
    let hop = Server { node: second, seen };
    let node = Server {
        node: vpn,
        seen: Default::default(),
    };

    let service = TcpListener::bind((back, 0)).await.unwrap();
    let service_port = service.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = service.accept().await {
            tokio::spawn(async move {
                let (mut read, mut write) = stream.split();
                let _ = tokio::io::copy(&mut read, &mut write).await;
            });
        }
    });

    let connect = |to: String| async move {
        let mut s = TcpStream::connect(to.split_once(' ').unwrap().0)
            .await
            .unwrap();
        let to = to.split_once(' ').unwrap().1.to_owned();
        s.write_all(format!("CONNECT {to} HTTP/1.1\r\nHost: {to}\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let head = timeout(LIMIT, until(&mut s, b"\r\n\r\n"))
            .await
            .expect("answer")
            .unwrap();
        assert!(
            head.starts_with(b"HTTP/1.1 200"),
            "{to}: {}",
            String::from_utf8_lossy(&head)
        );
        echoes(&mut s, &to).await;
    };

    for (chains, action, what) in [
        (Vec::new(), "vpn", "alone"),
        (
            vec![chain_of("ch", &["vpn", &hop.node.id])],
            "ch",
            "then SOCKS5",
        ),
    ] {
        let ctx = context(&[&node, &hop], Vec::new(), chains, action);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let listen = listener.local_addr().unwrap();
        let (_stop, stopped) = watch::channel(false);
        tokio::spawn(serve_listener(listener, ctx, stopped));
        if what == "alone" {
            connect(format!("{listen} {echo}")).await;
            // A name is looked up through the VPN.
            connect(format!("{listen} {name}:{service_port}")).await;
            datagrams(listen, echo).await;
        } else {
            connect(format!("{listen} {back}:{service_port}")).await;
            assert_eq!(
                hop.seen.lock().as_slice(),
                [format!("{back}:{service_port}")]
            );
        }
    }
    // Hang up as the app's exit does, before the runtime goes.
    tokio::task::spawn_blocking(|| crate::vpn::hang_up_all(LIMIT))
        .await
        .unwrap();
}

/// SOCKS5 UDP ASSOCIATE on `listen`, then datagrams to `echo` and back.
async fn datagrams(listen: SocketAddr, echo: SocketAddr) {
    let mut control = TcpStream::connect(listen).await.unwrap();
    control.write_all(&[5, 1, 0]).await.unwrap();
    control.read_exact(&mut [0; 2]).await.unwrap();
    control
        .write_all(&[5, 3, 0, 1, 0, 0, 0, 0, 0, 0])
        .await
        .unwrap();
    let mut reply = [0; 10];
    control.read_exact(&mut reply).await.unwrap();
    assert_eq!(reply[1], 0, "UDP ASSOCIATE");
    let relay = u16::from_be_bytes([reply[8], reply[9]]);
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    socket.connect(("127.0.0.1", relay)).await.unwrap();
    let std::net::IpAddr::V4(ip) = echo.ip() else {
        panic!("IPv4 echo address");
    };
    let mut header = vec![0, 0, 0, 1];
    header.extend_from_slice(&ip.octets());
    header.extend_from_slice(&echo.port().to_be_bytes());
    let mut got = [0; 4096];
    // The last one is larger than the link carries in one packet.
    for size in [1, 1200, 3000] {
        let mut frame = header.clone();
        frame.resize(header.len() + size, 7);
        socket.send(&frame).await.unwrap();
        let n = timeout(LIMIT, socket.recv(&mut got))
            .await
            .unwrap_or_else(|_| panic!("no datagram of {size}"))
            .unwrap();
        assert_eq!(&got[..n], &frame[..], "datagram of {size}");
    }
}
