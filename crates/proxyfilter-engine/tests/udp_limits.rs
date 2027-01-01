//! Bounded loopback fixtures for the per-association resource cap and live
//! mode handoff. Never enable system proxy settings or issue external probes.
use arc_swap::ArcSwap;
use proxyfilter_core::{
    AdvancedProtectionConfig, DnsAndLeakConfig, EngineMode, RuleAction, RuleEngine, TelemetryStore,
    UdpPolicy,
};
use proxyfilter_engine::{mixed::MixedInboundEngine, EngineContext, LoopGuard, TrafficEngine};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::time::timeout;

const LIMIT: Duration = Duration::from_secs(10);
const LOCAL: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

fn context(addr: SocketAddr, action: RuleAction) -> Arc<EngineContext> {
    Arc::new(EngineContext {
        rules: Arc::new(RuleEngine::new(vec![], vec![], action)),
        telemetry: Arc::new(TelemetryStore::new()),
        loop_guard: Arc::new(LoopGuard::new()),
        protection: Arc::new(ArcSwap::from_pointee(AdvancedProtectionConfig::default())),
        dns_cfg: Arc::new(ArcSwap::from_pointee(DnsAndLeakConfig::default())),
        mixed_listen_addr: addr.to_string(),
        tun_name: String::new(),
        tun_mtu: 1500,
        tun_ipv6: false,
        port: None,
        stack: Default::default(),
    })
}

struct Run {
    engine: MixedInboundEngine,
    ctx: Arc<EngineContext>,
    control: TcpStream,
    socket: UdpSocket,
    addr: SocketAddr,
}

fn packet(addr: SocketAddr, bytes: &[u8]) -> Vec<u8> {
    let mut buf = vec![0; 3];
    match addr.ip() {
        IpAddr::V4(ip) => {
            buf.push(1);
            buf.extend_from_slice(&ip.octets());
        }
        IpAddr::V6(ip) => {
            buf.push(4);
            buf.extend_from_slice(&ip.octets());
        }
    }
    buf.extend_from_slice(&addr.port().to_be_bytes());
    buf.extend_from_slice(bytes);
    buf
}

impl Run {
    async fn open(ip: IpAddr) -> Self {
        let addr = TcpListener::bind((ip, 0))
            .await
            .unwrap()
            .local_addr()
            .unwrap();
        let engine = MixedInboundEngine::new();
        let ctx = context(addr, RuleAction::Direct);
        engine.prepare(ctx.clone()).unwrap();
        engine.start(ctx.clone()).unwrap();
        let socket = UdpSocket::bind((ip, 0)).await.unwrap();
        let mut control = TcpStream::connect(addr).await.unwrap();
        control.write_all(&[5, 1, 0]).await.unwrap();
        let mut method = [0; 2];
        control.read_exact(&mut method).await.unwrap();
        assert_eq!(method, [5, 0]);
        let mut request = packet(socket.local_addr().unwrap(), b"");
        request[..3].copy_from_slice(&[5, 3, 0]);
        control.write_all(&request).await.unwrap();
        let mut reply = vec![0; request.len()];
        control.read_exact(&mut reply).await.unwrap();
        let n = reply.len();
        let relay = SocketAddr::new(ip, u16::from_be_bytes([reply[n - 2], reply[n - 1]]));
        let mut expected = packet(relay, b"");
        expected[0] = 5;
        assert_eq!(reply, expected);
        socket.connect(relay).await.unwrap();
        Self {
            engine,
            ctx,
            control,
            socket,
            addr,
        }
    }

    async fn target(&self) -> UdpSocket {
        let bind = (self.addr.ip(), 0);
        let socket = UdpSocket::bind(bind).await.unwrap();
        // TCP and UDP ephemeral port ranges overlap. Keep any colliding UDP
        // port occupied while choosing a target distinct from the listener.
        if socket.local_addr().unwrap().port() == self.addr.port() {
            UdpSocket::bind(bind).await.unwrap()
        } else {
            socket
        }
    }

    async fn send(&self, remote: &UdpSocket, payload: &[u8]) {
        let data = packet(remote.local_addr().unwrap(), payload);
        self.socket.send(&data).await.unwrap();
    }

    async fn exchange(&self, remote: &UdpSocket) {
        self.send(remote, b"ping").await;
        let mut buf = [0; 64];
        let (n, peer) = remote.recv_from(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], b"ping");
        remote.send_to(b"pong", peer).await.unwrap();
        let n = self.socket.recv(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], packet(remote.local_addr().unwrap(), b"pong"));
    }

    async fn stop(mut self) {
        self.engine.stop().unwrap();
        assert_eq!(self.control.read(&mut [0]).await.unwrap(), 0);
        assert_eq!(self.ctx.telemetry.snapshot(1).active_connections, 0);
    }
}

#[tokio::test]
async fn udp_destination_budget_is_bounded_and_does_not_evict_active_peers() {
    const MAX_FLOWS: usize = 64;
    timeout(LIMIT, async {
        let run = Run::open(LOCAL).await;
        let mut remotes = Vec::new();
        for _ in 0..=MAX_FLOWS {
            remotes.push(run.target().await);
        }
        for remote in &remotes[..MAX_FLOWS] {
            run.exchange(remote).await;
        }
        run.send(&remotes[MAX_FLOWS], b"overflow").await;
        run.exchange(&remotes[0]).await;
        let snapshot = run.ctx.telemetry.snapshot(MAX_FLOWS + 4);
        assert_eq!(snapshot.active_connections, MAX_FLOWS);
        assert_eq!(snapshot.blocked_connections, 1);
        assert_eq!(snapshot.direct_up_bytes, (MAX_FLOWS as u64 + 1) * 4);
        run.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn udp_ipv6_loopback_echo_when_available() {
    timeout(LIMIT, async {
        let ip = IpAddr::V6(Ipv6Addr::LOCALHOST);
        if UdpSocket::bind((ip, 0)).await.is_err() {
            return;
        }
        let run = Run::open(ip).await;
        let remote = run.target().await;
        run.exchange(&remote).await;
        let snapshot = run.ctx.telemetry.snapshot(4);
        assert!(snapshot.recent_connections[0].is_ipv6);
        run.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn udp_mode_change_rechecks_the_same_cached_destination_and_updates_telemetry() {
    timeout(LIMIT, async {
        let run = Run::open(LOCAL).await;
        let remote = run.target().await;
        run.exchange(&remote).await;
        let denied = context(run.addr, RuleAction::Block);
        run.engine
            .replace_mode_context(EngineMode::MixedInbound, denied.clone())
            .unwrap();
        run.send(&remote, b"blocked").await;
        assert!(
            timeout(Duration::from_millis(250), remote.recv(&mut [0; 64]))
                .await
                .is_err()
        );
        let snapshot = denied.telemetry.snapshot(4);
        assert_eq!(snapshot.blocked_connections, 1);
        assert_eq!(
            snapshot.recent_connections[0].engine_used,
            EngineMode::MixedInbound
        );
        assert_eq!(run.ctx.telemetry.snapshot(1).active_connections, 0);
        run.engine
            .replace_mode_context(EngineMode::MixedInbound, run.ctx.clone())
            .unwrap();
        run.exchange(&remote).await;
        run.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn udp_unavailable_nic_does_not_fall_back_or_log_private_direct_data() {
    timeout(LIMIT, async {
        let run = Run::open(LOCAL).await;
        let remote = run.target().await;
        run.ctx.protection.store(Arc::new(AdvancedProtectionConfig {
            handle_direct_connections: false,
            ..Default::default()
        }));
        run.exchange(&remote).await;
        run.ctx.rules.hot_reload(
            vec![],
            vec![],
            RuleAction::DirectNic("invalid test interface".into()),
        );
        run.send(&remote, b"denied").await;
        assert!(
            timeout(Duration::from_millis(250), remote.recv(&mut [0; 64]))
                .await
                .is_err()
        );
        run.ctx.rules.hot_reload(vec![], vec![], RuleAction::Direct);
        run.ctx.protection.store(Arc::new(AdvancedProtectionConfig {
            handle_direct_connections: false,
            udp_policy: UdpPolicy::BlockAllUdpOnRuleMatch,
            ..Default::default()
        }));
        run.send(&remote, b"policy denied").await;
        assert!(
            timeout(Duration::from_millis(250), remote.recv(&mut [0; 64]))
                .await
                .is_err()
        );
        run.engine.stop().unwrap();
        let stats = run.ctx.telemetry.snapshot(4);
        assert_eq!((stats.direct_up_bytes, stats.direct_down_bytes), (4, 4));
        assert_eq!(stats.error_connections, 1);
        assert_eq!(stats.blocked_connections, 1);
        assert!(stats.recent_connections.is_empty());
        assert!(stats.app_summaries.is_empty());
    })
    .await
    .unwrap();
}
