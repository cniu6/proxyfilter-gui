//! End-to-end tests. Every network peer is a loopback fixture on an ephemeral port.

use arc_swap::ArcSwap;
use proxyfilter_core::{
    AdvancedProtectionConfig, ConnectionState, DnsAndLeakConfig, ProxyNode, ProxyProtocol,
    RuleAction, RuleEngine, TelemetryStore,
};
use proxyfilter_engine::mixed::{serve_listener, MixedInboundEngine};
use proxyfilter_engine::{EngineContext, EngineStatus, LoopGuard, TrafficEngine};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::time::timeout;

#[path = "mixed_tcp/plain_http.rs"]
mod plain_http;
#[path = "mixed_tcp/policy.rs"]
mod policy;
#[path = "mixed_tcp/proxy.rs"]
mod proxy;

const LIMIT: Duration = Duration::from_secs(10);
const OK: &[u8] = b"HTTP/1.1 200 Connection Established\r\n\r\n";

fn context(addr: SocketAddr, action: RuleAction, proxies: Vec<ProxyNode>) -> Arc<EngineContext> {
    Arc::new(EngineContext {
        rules: Arc::new(RuleEngine::new(Vec::new(), proxies, action)),
        telemetry: Arc::new(TelemetryStore::new()),
        loop_guard: Arc::new(LoopGuard::new()),
        dns_cfg: Arc::new(ArcSwap::from_pointee(DnsAndLeakConfig::default())),
        protection: Arc::new(ArcSwap::from_pointee(AdvancedProtectionConfig::default())),
        mixed_listen_addr: addr.to_string(),
        tun_name: String::new(),
        tun_mtu: 1500,
        tun_ipv6: false,
        port: None,
    })
}

async fn local() -> TcpListener {
    TcpListener::bind("127.0.0.1:0").await.unwrap()
}

fn node(proxy: &TcpListener, protocol: ProxyProtocol) -> ProxyNode {
    let addr = proxy.local_addr().unwrap();
    ProxyNode {
        id: "fixture".into(),
        name: "fixture".into(),
        protocol,
        host: addr.ip().to_string(),
        port: addr.port(),
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        supports_udp: false,
        bind_nic_id: None,
        tags: vec![],
        latency_ms: None,
        healthy: false,
    }
}

async fn through(proxy: &TcpListener, protocol: ProxyProtocol) -> Mixed {
    Mixed::new(
        RuleAction::Proxy("fixture".into()),
        vec![node(proxy, protocol)],
    )
    .await
}

struct Mixed {
    addr: SocketAddr,
    ctx: Arc<EngineContext>,
    tx: watch::Sender<bool>,
    server: tokio::task::JoinHandle<()>,
}

impl Mixed {
    async fn new(action: RuleAction, proxies: Vec<ProxyNode>) -> Self {
        let listener = local().await;
        let addr = listener.local_addr().unwrap();
        let ctx = context(addr, action, proxies);
        let (tx, rx) = watch::channel(false);
        let server = tokio::spawn(serve_listener(listener, Arc::clone(&ctx), rx));
        Self {
            addr,
            ctx,
            tx,
            server,
        }
    }

    async fn client(&self) -> TcpStream {
        TcpStream::connect(self.addr).await.unwrap()
    }

    async fn stop(self) {
        self.tx.send(true).unwrap();
        self.server.await.unwrap();
        assert_eq!(self.ctx.telemetry.snapshot(10).active_connections, 0);
    }
}

async fn connect(client: &mut TcpStream, target: &str, data: &[u8]) {
    let mut request = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n").into_bytes();
    request.extend_from_slice(data);
    client.write_all(&request).await.unwrap();
}

async fn expect(stream: &mut TcpStream, bytes: &[u8]) {
    let mut got = vec![0u8; bytes.len()];
    stream.read_exact(&mut got).await.unwrap();
    assert_eq!(got, bytes);
}

#[tokio::test]
async fn direct_http_is_live_before_close_and_only_counts_early_payload_once() {
    timeout(LIMIT, async {
        let target = local().await;
        let mixed = Mixed::new(RuleAction::Direct, vec![]).await;
        let mut client = mixed.client().await;
        connect(
            &mut client,
            &target.local_addr().unwrap().to_string(),
            b"hello",
        )
        .await;
        let (mut server, _) = target.accept().await.unwrap();
        expect(&mut client, OK).await;
        expect(&mut server, b"hello").await;
        server.write_all(b"world").await.unwrap();
        expect(&mut client, b"world").await;
        let live = mixed.ctx.telemetry.snapshot(1);
        assert_eq!(live.active_connections, 1);
        assert_eq!((live.direct_up_bytes, live.direct_down_bytes), (5, 5));
        assert_eq!(live.recent_connections[0].state, ConnectionState::Active);
        #[cfg(windows)]
        assert_eq!(live.recent_connections[0].pid, std::process::id());
        client.shutdown().await.unwrap();
        assert_eq!(server.read(&mut [0]).await.unwrap(), 0);
        server.write_all(b"!").await.unwrap();
        server.shutdown().await.unwrap();
        expect(&mut client, b"!").await;
        assert_eq!(client.read(&mut [0]).await.unwrap(), 0);
        let done = mixed.ctx.telemetry.snapshot(10);
        assert_eq!((done.total_up_bytes, done.total_down_bytes), (5, 6));
        assert_eq!(done.recent_connections.len(), 1);
        assert_eq!(done.recent_connections[0].state, ConnectionState::Closed);
        mixed.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn shutdown_joins_active_and_partial_sessions_and_releases_port() {
    timeout(LIMIT, async {
        let target = local().await;
        let mixed = Mixed::new(RuleAction::Direct, vec![]).await;
        let addr = mixed.addr;
        let mut pending = mixed.client().await;
        pending.write_all(b"CONNE").await.unwrap();
        let mut client = mixed.client().await;
        connect(&mut client, &target.local_addr().unwrap().to_string(), b"x").await;
        let (mut server, _) = target.accept().await.unwrap();
        expect(&mut client, OK).await;
        expect(&mut server, b"x").await;
        mixed.stop().await;
        for stream in [&mut client, &mut server, &mut pending] {
            assert!(!matches!(stream.read(&mut [0]).await, Ok(1..)));
        }
        drop(TcpListener::bind(addr).await.unwrap());
    })
    .await
    .unwrap();
}

#[test]
fn lifecycle_reserves_loopback_and_reports_bind_failure_even_without_a_runtime() {
    let engine = MixedInboundEngine::new();
    let occupied = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = occupied.local_addr().unwrap();
    let ctx = context(addr, RuleAction::Block, vec![]);
    assert!(engine.start(Arc::clone(&ctx)).is_err());
    assert_eq!(engine.status(), EngineStatus::Stopped);
    drop(occupied);
    engine.prepare(Arc::clone(&ctx)).unwrap();
    assert_eq!(engine.status(), EngineStatus::Stopped);
    assert!(std::net::TcpListener::bind(addr).is_err());
    engine.stop().unwrap();
    engine.prepare(Arc::clone(&ctx)).unwrap();
    engine.start(Arc::clone(&ctx)).unwrap();
    assert!(engine.start(Arc::clone(&ctx)).is_err());
    assert_eq!(engine.status(), EngineStatus::Running);
    engine.stop().unwrap();
    engine.start(Arc::clone(&ctx)).unwrap();
    drop(engine);
    drop(std::net::TcpListener::bind(addr).unwrap());
    for bad in [
        "0.0.0.0:12345",
        "[::]:12345",
        "not-a-loopback-address.invalid:80",
    ] {
        let mut invalid = context(addr, RuleAction::Block, vec![]);
        Arc::get_mut(&mut invalid).unwrap().mixed_listen_addr = bad.to_owned();
        assert!(MixedInboundEngine::new()
            .prepare(Arc::clone(&invalid))
            .is_err());
        assert!(MixedInboundEngine::new().start(invalid).is_err());
    }
}
