//! A node's own DNS, end to end over loopback: the proxy fixture is also the
//! only way to the node's resolver, and records everything it is asked for.

use arc_swap::ArcSwap;
use proxyfilter_core::{
    AdvancedProtectionConfig, DnsAndLeakConfig, ProxyNode, ProxyProtocol, RuleAction, RuleEngine,
    TelemetryStore,
};
use proxyfilter_engine::dns::wire;
use proxyfilter_engine::mixed::serve_listener;
use proxyfilter_engine::{EngineContext, LoopGuard};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::watch;
use tokio::time::timeout;

const LIMIT: Duration = Duration::from_secs(20);
/// Only reachable "through the proxy": the fixture answers for it.
const RESOLVER: &str = "10.53.53.53";
const ANSWER: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 7);

type Seen = Arc<Mutex<Vec<String>>>;

fn answer(packet: &[u8], ip: Ipv4Addr) -> Vec<u8> {
    let query = wire::parse_query(packet).unwrap();
    let ips: &[IpAddr] = if query.qtype == wire::TYPE_A {
        &[IpAddr::V4(ip)]
    } else {
        &[]
    };
    wire::build_response(&query, wire::RCODE_OK, ips, 60)
}

/// SOCKS5 CONNECT: serves TCP DNS for [`RESOLVER`], echoes anything else.
async fn socks5() -> (SocketAddr, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Seen::default();
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        loop {
            let (mut s, _) = listener.accept().await.unwrap();
            let log = Arc::clone(&log);
            tokio::spawn(async move {
                let mut head = [0u8; 2];
                s.read_exact(&mut head).await.ok()?;
                let mut methods = vec![0u8; usize::from(head[1])];
                s.read_exact(&mut methods).await.ok()?;
                s.write_all(&[5, 0]).await.ok()?;
                let mut request = [0u8; 4];
                s.read_exact(&mut request).await.ok()?;
                let host = match request[3] {
                    1 => {
                        let mut ip = [0u8; 4];
                        s.read_exact(&mut ip).await.ok()?;
                        Ipv4Addr::from(ip).to_string()
                    }
                    3 => {
                        let len = s.read_u8().await.ok()?;
                        let mut name = vec![0u8; usize::from(len)];
                        s.read_exact(&mut name).await.ok()?;
                        format!("name:{}", String::from_utf8(name).ok()?)
                    }
                    _ => return None,
                };
                let port = s.read_u16().await.ok()?;
                if request[1] == 3 {
                    let relay = UdpSocket::bind("127.0.0.1:0").await.ok()?;
                    let mut reply = vec![5, 0, 0, 1, 127, 0, 0, 1];
                    reply.extend_from_slice(&relay.local_addr().ok()?.port().to_be_bytes());
                    s.write_all(&reply).await.ok()?;
                    let mut buf = [0u8; 2048];
                    loop {
                        let (n, peer) = relay.recv_from(&mut buf).await.ok()?;
                        // Record the address type and address the proxy got.
                        let entry = format!("udp:{:?}", &buf[3..n - 4]);
                        log.lock().unwrap().push(entry);
                        relay.send_to(&buf[..n], peer).await.ok()?;
                    }
                }
                log.lock().unwrap().push(format!("{host}:{port}"));
                s.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0]).await.ok()?;
                if host == RESOLVER {
                    let len = s.read_u16().await.ok()?;
                    let mut query = vec![0u8; usize::from(len)];
                    s.read_exact(&mut query).await.ok()?;
                    let reply = answer(&query, ANSWER);
                    s.write_all(&(reply.len() as u16).to_be_bytes())
                        .await
                        .ok()?;
                    s.write_all(&reply).await.ok()?;
                } else {
                    let (mut read, mut write) = s.split();
                    tokio::io::copy(&mut read, &mut write).await.ok()?;
                }
                Some(())
            });
        }
    });
    (addr, seen)
}

/// A SOCKS5 UDP datagram header naming `host`, followed by `data`.
fn datagram(host: &str, port: u16, data: &[u8]) -> Vec<u8> {
    let mut raw = vec![0, 0, 0, 3, host.len() as u8];
    raw.extend_from_slice(host.as_bytes());
    raw.extend_from_slice(&port.to_be_bytes());
    raw.extend_from_slice(data);
    raw
}

fn node(id: &str, host: &str, port: u16, dns: &[String]) -> ProxyNode {
    ProxyNode {
        ipsec_psk: None,
        id: id.into(),
        name: id.into(),
        protocol: ProxyProtocol::Socks5,
        host: host.into(),
        port,
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        tls_fragment: false,
        supports_udp: false,
        bind_nic_id: None,
        dns: dns.to_vec(),
        tags: vec![],
        latency_ms: None,
        healthy: false,
    }
}

/// A Mixed listener that sends everything to `node`.
async fn mixed(node: ProxyNode) -> (SocketAddr, watch::Sender<bool>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let id = node.id.clone();
    let ctx = Arc::new(EngineContext {
        rules: Arc::new(RuleEngine::new(
            Vec::new(),
            vec![node],
            RuleAction::Proxy(id),
        )),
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
    tokio::spawn(serve_listener(listener, ctx, rx));
    (addr, tx)
}

/// CONNECT `target` through such a listener.
async fn connect(node: ProxyNode, target: &str) -> (String, watch::Sender<bool>) {
    let (addr, tx) = mixed(node).await;
    let mut client = TcpStream::connect(addr).await.unwrap();
    let request = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n");
    client.write_all(request.as_bytes()).await.unwrap();
    let mut response = [0u8; 12];
    client.read_exact(&mut response).await.unwrap();
    (String::from_utf8_lossy(&response).into_owned(), tx)
}

#[tokio::test]
async fn a_node_with_its_own_dns_asks_through_itself_and_connects_by_address() {
    timeout(LIMIT, async {
        let (proxy, seen) = socks5().await;
        let own = node("own", "127.0.0.1", proxy.port(), &[RESOLVER.to_owned()]);
        for _ in 0..2 {
            let (response, _engine) = connect(own.clone(), "site.example:443").await;
            assert_eq!(response, "HTTP/1.1 200");
        }
        // The second connection used the cached answer.
        assert_eq!(
            *seen.lock().unwrap(),
            ["10.53.53.53:53", "192.0.2.7:443", "192.0.2.7:443"]
        );
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_node_without_dns_leaves_the_name_to_the_proxy() {
    timeout(LIMIT, async {
        let (proxy, seen) = socks5().await;
        let follow = node("follow", "127.0.0.1", proxy.port(), &[]);
        let (response, _engine) = connect(follow, "site.example:443").await;
        assert_eq!(response, "HTTP/1.1 200");
        assert_eq!(*seen.lock().unwrap(), ["name:site.example:443"]);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_failing_node_dns_fails_the_connection_and_never_sends_the_name() {
    timeout(LIMIT, async {
        let (proxy, seen) = socks5().await;
        // The fixture echoes this one instead of answering DNS.
        let broken = node(
            "broken",
            "127.0.0.1",
            proxy.port(),
            &["10.9.9.9".to_owned()],
        );
        let (response, _engine) = connect(broken, "other.example:443").await;
        assert_ne!(response, "HTTP/1.1 200");
        assert!(seen
            .lock()
            .unwrap()
            .iter()
            .all(|t| t.starts_with("10.9.9.9:")));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_node_server_name_is_looked_up_with_the_nodes_dns() {
    timeout(LIMIT, async {
        let resolver = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let resolver_addr = resolver.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            let mut buf = [0u8; 512];
            loop {
                let (n, peer) = resolver.recv_from(&mut buf).await.unwrap();
                let reply = answer(&buf[..n], Ipv4Addr::LOCALHOST);
                resolver.send_to(&reply, peer).await.unwrap();
            }
        });
        let (proxy, seen) = socks5().await;
        // `.test` never resolves outside this fixture's resolver.
        let named = node("named", "node.fixture.test", proxy.port(), &[resolver_addr]);
        let (response, _engine) = connect(named, "203.0.113.9:443").await;
        assert_eq!(response, "HTTP/1.1 200");
        assert_eq!(*seen.lock().unwrap(), ["203.0.113.9:443"]);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn udp_through_a_node_with_its_own_dns_is_sent_to_the_address() {
    timeout(LIMIT, async {
        let (proxy, seen) = socks5().await;
        let mut own = node("udp", "127.0.0.1", proxy.port(), &[RESOLVER.to_owned()]);
        own.supports_udp = true;
        let (addr, _engine) = mixed(own).await;
        let mut control = TcpStream::connect(addr).await.unwrap();
        control
            .write_all(&[5, 1, 0, 5, 3, 0, 1, 0, 0, 0, 0, 0, 0])
            .await
            .unwrap();
        let mut reply = [0u8; 12];
        control.read_exact(&mut reply).await.unwrap();
        let relay = (
            Ipv4Addr::LOCALHOST,
            u16::from_be_bytes([reply[10], reply[11]]),
        );
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let sent = datagram("udp.example", 5000, b"ping");
        let mut buf = [0u8; 512];
        for _ in 0..2 {
            client.send_to(&sent, relay).await.unwrap();
            let (n, _) = client.recv_from(&mut buf).await.unwrap();
            // The reply still names what the client asked for.
            assert_eq!(&buf[..n], sent.as_slice());
        }
        let proxied = "udp:[1, 192, 0, 2, 7, 19, 136]".to_owned();
        assert_eq!(
            *seen.lock().unwrap(),
            ["10.53.53.53:53".to_owned(), proxied.clone(), proxied]
        );
    })
    .await
    .unwrap();
}
