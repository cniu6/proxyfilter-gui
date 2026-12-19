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
