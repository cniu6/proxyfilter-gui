use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, UdpSocket};

pub(crate) fn node(addr: SocketAddr, protocol: ProxyProtocol) -> ProxyNode {
    ProxyNode {
        ipsec_psk: None,
        id: format!("n{}", addr.port()),
        name: "n".into(),
        protocol,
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

/// Read one SOCKS5 address into `host:port`.
async fn read_target(stream: &mut TcpStream, atyp: u8) -> (String, u16) {
    let host = match atyp {
        1 => {
            let mut ip = [0; 4];
            stream.read_exact(&mut ip).await.unwrap();
            IpAddr::from(ip).to_string()
        }
        3 => {
            let len = stream.read_u8().await.unwrap();
            let mut name = vec![0; len as usize];
            stream.read_exact(&mut name).await.unwrap();
            String::from_utf8(name).unwrap()
        }
        _ => {
            let mut ip = [0; 16];
            stream.read_exact(&mut ip).await.unwrap();
            IpAddr::from(ip).to_string()
        }
    };
    (host, stream.read_u16().await.unwrap())
}

/// The fixtures send from IPv4 sockets, and a name like `localhost` may list
/// its IPv6 address first.
async fn lookup(host: &str, port: u16) -> SocketAddr {
    let found: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
        .await
        .unwrap()
        .collect();
    *found.iter().find(|a| a.is_ipv4()).unwrap_or(&found[0])
}

/// The relay of one UDP association: the first sender is the client.
async fn relay(socket: UdpSocket, forwarded: Arc<AtomicUsize>) {
    let mut client = None;
    let mut buf = vec![0; 65_535];
    while let Ok((n, from)) = socket.recv_from(&mut buf).await {
        if *client.get_or_insert(from) == from {
            let frame = Datagram::parse_raw(&buf[..n]).unwrap();
            forwarded.fetch_add(1, Ordering::SeqCst);
            let to = lookup(&frame.target.host, frame.target.port).await;
            socket.send_to(frame.payload, to).await.unwrap();
        } else {
            let mut reply = wire::header(from);
            reply.extend_from_slice(&buf[..n]);
            socket.send_to(&reply, client.unwrap()).await.unwrap();
        }
    }
}

/// A SOCKS5 server without authentication: CONNECT and UDP ASSOCIATE.
pub(crate) async fn socks5_server() -> (SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let forwarded = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&forwarded);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let count = Arc::clone(&count);
            tokio::spawn(async move {
                let mut greeting = [0; 3];
                stream.read_exact(&mut greeting).await.unwrap();
                stream.write_all(&[5, 0]).await.unwrap();
                let mut head = [0; 4];
                stream.read_exact(&mut head).await.unwrap();
                let (host, port) = read_target(&mut stream, head[3]).await;
                if head[1] == 1 {
                    let mut onward = TcpStream::connect((host.as_str(), port)).await.unwrap();
                    stream
                        .write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])
                        .await
                        .unwrap();
                    let _ = tokio::io::copy_bidirectional(&mut stream, &mut onward).await;
                } else {
                    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
                    let [hi, lo] = socket.local_addr().unwrap().port().to_be_bytes();
                    stream
                        .write_all(&[5, 0, 0, 1, 0, 0, 0, 0, hi, lo])
                        .await
                        .unwrap();
                    let task = tokio::spawn(relay(socket, count));
                    let _ = stream.read(&mut [0]).await;
                    task.abort();
                }
            });
        }
    });
    (addr, forwarded)
}

pub(crate) async fn echo() -> SocketAddr {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let addr = socket.local_addr().unwrap();
    tokio::spawn(async move {
        let mut buf = [0; 2048];
        while let Ok((n, from)) = socket.recv_from(&mut buf).await {
            socket.send_to(&buf[..n], from).await.unwrap();
        }
    });
    addr
}

pub(crate) fn random_password() -> String {
    let bytes = ring::rand::generate::<[u8; 16]>(&ring::rand::SystemRandom::new())
        .expect("system random")
        .expose();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A Shadowsocks server's UDP side.
async fn shadowsocks_server(node: &mut ProxyNode) -> Arc<AtomicUsize> {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    node.port = socket.local_addr().unwrap().port();
    node.cipher = Some(proxyfilter_core::ShadowsocksCipher::Aes256Gcm);
    node.password = Some(random_password());
    shadowsocks_relay(socket, node)
}

/// [`shadowsocks_server`] on a socket already bound to the node's port.
pub(crate) fn shadowsocks_relay(socket: UdpSocket, node: &ProxyNode) -> Arc<AtomicUsize> {
    let session = shadowsocks::UdpSession::from_node(node).unwrap();
    let forwarded = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&forwarded);
    tokio::spawn(async move {
        let mut client = None;
        let mut buf = vec![0; 65_535];
        while let Ok((n, from)) = socket.recv_from(&mut buf).await {
            if *client.get_or_insert(from) == from {
                let ((host, port), payload) = session.open(&buf[..n]).unwrap();
                count.fetch_add(1, Ordering::SeqCst);
                let to = lookup(&host, port).await;
                socket.send_to(&payload, to).await.unwrap();
            } else {
                let source = from.ip().to_string();
                let reply = session.seal(&source, from.port(), &buf[..n]).unwrap();
                socket.send_to(&reply, client.unwrap()).await.unwrap();
            }
        }
    });
    forwarded
}

pub(crate) async fn round_trip(route: &UpstreamRoute, entry: SocketAddr) -> UdpChain {
    let (chain, relay) = UdpChain::connect(route, entry, || async move {
        Ok::<_, anyhow::Error>(TcpStream::connect(entry).await?)
    })
    .await
    .unwrap();
    let target = echo().await;
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    socket.connect(relay).await.unwrap();
    let sealed = chain.seal("127.0.0.1", target.port(), b"ping").unwrap();
    socket.send(&sealed).await.unwrap();
    let mut buf = vec![0; 65_535];
    let n = tokio::time::timeout(Duration::from_secs(5), socket.recv(&mut buf))
        .await
        .unwrap()
        .unwrap();
    let ((host, port), payload) = chain.open(&buf[..n]).unwrap();
    assert_eq!((host.as_str(), port), ("127.0.0.1", target.port()));
    assert_eq!(payload, b"ping");
    chain
}

#[tokio::test]
async fn datagrams_pass_every_socks5_hop() {
    let (first, first_count) = socks5_server().await;
    let (second, second_count) = socks5_server().await;
    let (third, third_count) = socks5_server().await;
    let route = UpstreamRoute {
        via: vec![
            node(first, ProxyProtocol::Socks5),
            node(second, ProxyProtocol::Socks5),
        ],
        exit: node(third, ProxyProtocol::Socks5),
    };
    round_trip(&route, first).await;
    for count in [first_count, second_count, third_count] {
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn a_shadowsocks_exit_is_reached_through_a_socks5_entry() {
    let (entry, entry_count) = socks5_server().await;
    let mut exit = node("127.0.0.1:1".parse().unwrap(), ProxyProtocol::Shadowsocks);
    let exit_count = shadowsocks_server(&mut exit).await;
    let route = UpstreamRoute {
        via: vec![node(entry, ProxyProtocol::Socks5)],
        exit,
    };
    round_trip(&route, entry).await;
    assert_eq!(entry_count.load(Ordering::SeqCst), 1);
    assert_eq!(exit_count.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_hop_without_udp_keeps_the_whole_chain_off() {
    let (entry, _) = socks5_server().await;
    let route = UpstreamRoute {
        via: vec![node(entry, ProxyProtocol::Http)],
        exit: node(entry, ProxyProtocol::Socks5),
    };
    let refused = UdpChain::connect(&route, entry, || async move {
        Ok::<_, anyhow::Error>(TcpStream::connect(entry).await?)
    })
    .await;
    assert!(refused.is_err());
}

#[test]
fn a_relay_elsewhere_is_refused() {
    let hop: IpAddr = "192.0.2.1".parse().unwrap();
    assert!(check_relay_host("0.0.0.0", "192.0.2.1", Some(hop)).is_ok());
    assert!(check_relay_host("192.0.2.1", "proxy.example", Some(hop)).is_ok());
    assert!(check_relay_host("198.51.100.7", "proxy.example", Some(hop)).is_err());
    assert!(check_relay_host("198.51.100.7", "192.0.2.1", None).is_err());
    assert!(check_relay_host("relay.example", "proxy.example", None).is_err());
}

/// A context whose default action is a chain through two fresh SOCKS5 servers,
/// and how many datagrams each of them forwarded.
pub(crate) async fn chain_ctx() -> (Arc<crate::EngineContext>, [Arc<AtomicUsize>; 2]) {
    let (entry, entry_count) = socks5_server().await;
    let (exit, exit_count) = socks5_server().await;
    let ctx = crate::transparent::tests::ctx(proxyfilter_core::RuleAction::Direct);
    ctx.rules.hot_reload_with_chains(
        proxyfilter_core::Tables {
            rules: Vec::new(),
            proxies: vec![
                node(entry, ProxyProtocol::Socks5),
                node(exit, ProxyProtocol::Socks5),
            ],
            groups: Vec::new(),
            chains: vec![proxyfilter_core::ProxyChain {
                id: "ch".into(),
                name: "ch".into(),
                hops: vec![format!("n{}", entry.port()), format!("n{}", exit.port())],
                ..Default::default()
            }],
        },
        proxyfilter_core::RuleAction::Proxy("ch".into()),
        proxyfilter_core::DefaultRulePolicy::default(),
    );
    (ctx, [entry_count, exit_count])
}
