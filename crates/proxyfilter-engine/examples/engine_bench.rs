//! Reproducible loopback throughput, latency, and stress benchmark across all
//! ProxyFilterGUI protocols, FakeIP DNS, IPC, and the in-memory `TunStack`.
//!
//! Uses only `127.0.0.1:0`, temporary directories, and an in-memory `TunDevice`.
//! Never alters host routes, DNS, system proxy settings, drivers, or services.
//!
//! Run:
//!   cargo run --locked --release -p proxyfilter-engine --example engine_bench

use anyhow::Result;
use arc_swap::ArcSwap;
use parking_lot::{Condvar, Mutex};
use proxyfilter_core::ipc::{Reply, Request, Response, PROTOCOL_VERSION};
use proxyfilter_core::tun_tuning::{TunBufferConfig, TunStackProfile};
use proxyfilter_core::{
    AdvancedProtectionConfig, DnsAndLeakConfig, DnsServerConfig, DnsServerMode, ProxyNode,
    ProxyProtocol, RoutingRule, RuleAction, RuleEngine, ShadowsocksCipher, TelemetryStore,
    TransportProtocol, UpstreamRoute,
};
use proxyfilter_engine::chain;
use proxyfilter_engine::dns::{wire, DnsRuntime, FakePool};
use proxyfilter_engine::ipc::{call, Endpoint, IpcServer};
use proxyfilter_engine::mixed::serve_listener;
use proxyfilter_engine::tun::device::{OutboundGuard, TunConfig, TunDevice};
use proxyfilter_engine::tun::stack::TunStack;
use proxyfilter_engine::upstream::{
    http, shadowsocks, socks4, socks5, tls, Credentials, UpstreamStream,
};
use proxyfilter_engine::{assess_engine, probe_host, EngineContext, EngineRegistry, LoopGuard};
use smoltcp::iface::{Config as IfaceConfig, Interface, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::tcp::{Socket as TcpSocket, SocketBuffer};
use smoltcp::time::Instant as SmolInstant;
use smoltcp::wire::{HardwareAddress, IpAddress, IpCidr, Ipv4Address};
use std::collections::VecDeque;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{
    copy_bidirectional_with_sizes, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt,
};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::watch;
use tokio_rustls::rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::TlsAcceptor;

const CHUNK: usize = 64 * 1024;
const BULK_1: usize = 64 * 1024 * 1024; // 64 MiB single-stream
const BULK_PAR_STREAMS: usize = 8;
const BULK_PAR_EACH: usize = 16 * 1024 * 1024; // 128 MiB aggregate

fn report_lat(label: &str, mut samples: Vec<Duration>) {
    samples.sort_unstable();
    let pick = |p: usize| samples[(samples.len() * p).div_ceil(100) - 1];
    println!(
        "  {label:<34} n={:>5} p50={:>7.3}ms p95={:>7.3}ms p99={:>7.3}ms max={:>7.3}ms",
        samples.len(),
        pick(50).as_secs_f64() * 1e3,
        pick(95).as_secs_f64() * 1e3,
        pick(99).as_secs_f64() * 1e3,
        pick(100).as_secs_f64() * 1e3
    );
}

fn report_bw(label: &str, bytes: usize, elapsed: Duration) {
    // Roundtrip echo transfers `bytes` up AND `bytes` down.
    let mib_one_way = bytes as f64 / (1024.0 * 1024.0);
    let secs = elapsed.as_secs_f64();
    let one_way_mibs = mib_one_way / secs;
    let total_mibs = (mib_one_way * 2.0) / secs;
    println!(
        "  {label:<34} {:>6.1}MiB RT in {:>6.3}s | {:>8.1} MiB/s 1-way | {:>8.1} MiB/s bidir",
        mib_one_way, secs, one_way_mibs, total_mibs
    );
}

async fn echo_roundtrip<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    total_bytes: usize,
) -> Result<()> {
    let (mut r, mut w) = tokio::io::split(stream);
    let payload = vec![0xA5u8; CHUNK];
    let write_task = async move {
        let mut remaining = total_bytes;
        while remaining > 0 {
            let n = remaining.min(CHUNK);
            w.write_all(&payload[..n]).await?;
            remaining -= n;
        }
        w.flush().await?;
        Ok::<_, std::io::Error>(())
    };
    let read_task = async move {
        let mut recv_buf = vec![0u8; CHUNK];
        let mut remaining = total_bytes;
        while remaining > 0 {
            let n = remaining.min(CHUNK);
            r.read_exact(&mut recv_buf[..n]).await?;
            remaining -= n;
        }
        Ok::<_, std::io::Error>(())
    };
    let (wr, rr) = tokio::join!(write_task, read_task);
    wr?;
    rr?;
    Ok(())
}

async fn ping_rtt<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    rounds: usize,
) -> Vec<Duration> {
    let tx = [0x5Au8; 64];
    let mut rx = [0u8; 64];
    let mut samples = Vec::with_capacity(rounds);
    for _ in 0..rounds {
        let t0 = Instant::now();
        stream.write_all(&tx).await.unwrap();
        stream.read_exact(&mut rx).await.unwrap();
        samples.push(t0.elapsed());
    }
    samples
}

fn bare_node(addr: SocketAddr, protocol: ProxyProtocol) -> ProxyNode {
    ProxyNode {
        ipsec_psk: None,
        id: "bench".into(),
        name: "bench".into(),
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
        latency_ms: None,
        healthy: true,
        tags: vec![],
    }
}

async fn spawn_echo_tcp() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let _ = s.set_nodelay(true);
            tokio::spawn(async move {
                let mut buf = vec![0u8; CHUNK];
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

async fn spawn_echo_udp() -> SocketAddr {
    let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let addr = sock.local_addr().unwrap();
    tokio::spawn(async move {
        let mut buf = vec![0u8; 65536];
        while let Ok((n, peer)) = sock.recv_from(&mut buf).await {
            let _ = sock.send_to(&buf[..n], peer).await;
        }
    });
    addr
}

async fn read_http_head<S: AsyncRead + Unpin>(stream: &mut S) -> String {
    let mut head = Vec::with_capacity(256);
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut b).await.unwrap();
        head.push(b[0]);
    }
    String::from_utf8(head).unwrap()
}

fn parse_http_connect_target(head: &str) -> SocketAddr {
    let first = head.lines().next().unwrap();
    let target = first.split_whitespace().nth(1).unwrap();
    target.parse().unwrap()
}

async fn read_socks5_addr<S: AsyncRead + Unpin>(s: &mut S) -> (String, u16) {
    let atyp = s.read_u8().await.unwrap();
    let host = match atyp {
        1 => {
            let mut b = [0u8; 4];
            s.read_exact(&mut b).await.unwrap();
            Ipv4Addr::from(b).to_string()
        }
        4 => {
            let mut b = [0u8; 16];
            s.read_exact(&mut b).await.unwrap();
            std::net::Ipv6Addr::from(b).to_string()
        }
        3 => {
            let len = s.read_u8().await.unwrap() as usize;
            let mut b = vec![0u8; len];
            s.read_exact(&mut b).await.unwrap();
            String::from_utf8(b).unwrap()
        }
        other => panic!("unexpected atyp {other}"),
    };
    let port = s.read_u16().await.unwrap();
    (host, port)
}

async fn relay_tcp<A: AsyncRead + AsyncWrite + Unpin>(mut a: A, target: SocketAddr) {
    if let Ok(mut b) = TcpStream::connect(target).await {
        let _ = b.set_nodelay(true);
        let _ = copy_bidirectional_with_sizes(&mut a, &mut b, CHUNK, CHUNK).await;
    }
}

fn tls_server_cfg(dns_name: &str) -> Arc<ServerConfig> {
    let mut ca_params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
    ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let ca_key = rcgen::KeyPair::generate().unwrap();
    let leaf_params = rcgen::CertificateParams::new(vec![dns_name.to_owned()]).unwrap();
    let leaf_key = rcgen::KeyPair::generate().unwrap();
    let leaf_cert = leaf_params
        .signed_by(&leaf_key, &rcgen::Issuer::from_params(&ca_params, &ca_key))
        .unwrap();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf_key.serialize_der()));
    #[expect(
        deprecated,
        reason = "rustls 0.23.49 flags ring's lack of post-quantum key exchange"
    )]
    let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
    Arc::new(
        ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![leaf_cert.der().clone()], key)
            .unwrap(),
    )
}

async fn spawn_http_proxy(tls_cfg: Option<Arc<ServerConfig>>) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let acceptor = tls_cfg.map(TlsAcceptor::from);
        while let Ok((s, _)) = listener.accept().await {
            let _ = s.set_nodelay(true);
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                if let Some(acc) = acceptor {
                    let Ok(mut ts) = acc.accept(s).await else {
                        return;
                    };
                    let head = read_http_head(&mut ts).await;
                    let target = parse_http_connect_target(&head);
                    ts.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                        .await
                        .unwrap();
                    relay_tcp(ts, target).await;
                } else {
                    let mut s = s;
                    let head = read_http_head(&mut s).await;
                    let target = parse_http_connect_target(&head);
                    s.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                        .await
                        .unwrap();
                    relay_tcp(s, target).await;
                }
            });
        }
    });
    addr
}

async fn spawn_socks4_proxy() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let _ = s.set_nodelay(true);
            tokio::spawn(async move {
                let mut hdr = [0u8; 8];
                if s.read_exact(&mut hdr).await.is_err() {
                    return;
                }
                let port = u16::from_be_bytes([hdr[2], hdr[3]]);
                let ip = Ipv4Addr::new(hdr[4], hdr[5], hdr[6], hdr[7]);
                // Read NUL-terminated userid
                let mut b = [0u8; 1];
                loop {
                    if s.read_exact(&mut b).await.is_err() {
                        return;
                    }
                    if b[0] == 0 {
                        break;
                    }
                }
                let target: SocketAddr = if ip == Ipv4Addr::new(0, 0, 0, 1) {
                    let mut name = Vec::new();
                    loop {
                        if s.read_exact(&mut b).await.is_err() {
                            return;
                        }
                        if b[0] == 0 {
                            break;
                        }
                        name.push(b[0]);
                    }
                    format!("{}:{port}", String::from_utf8(name).unwrap())
                        .parse()
                        .unwrap()
                } else {
                    SocketAddr::new(ip.into(), port)
                };
                s.write_all(&[0, 0x5A, 0, 0, 0, 0, 0, 0]).await.unwrap();
                relay_tcp(s, target).await;
            });
        }
    });
    addr
}

async fn spawn_socks5_proxy(require_auth: bool) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let _ = s.set_nodelay(true);
            tokio::spawn(async move {
                let ver = s.read_u8().await.unwrap();
                assert_eq!(ver, 5);
                let n = s.read_u8().await.unwrap() as usize;
                let mut methods = vec![0u8; n];
                s.read_exact(&mut methods).await.unwrap();
                if require_auth {
                    s.write_all(&[5, 2]).await.unwrap();
                    let mut hdr = [0u8; 2];
                    s.read_exact(&mut hdr).await.unwrap();
                    let mut u = vec![0u8; hdr[1] as usize];
                    s.read_exact(&mut u).await.unwrap();
                    let plen = s.read_u8().await.unwrap() as usize;
                    let mut p = vec![0u8; plen];
                    s.read_exact(&mut p).await.unwrap();
                    s.write_all(&[1, 0]).await.unwrap();
                } else {
                    s.write_all(&[5, 0]).await.unwrap();
                }
                let mut req = [0u8; 3];
                s.read_exact(&mut req).await.unwrap();
                let (host, port) = read_socks5_addr(&mut s).await;
                s.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0])
                    .await
                    .unwrap();
                let target: SocketAddr = format!("{host}:{port}").parse().unwrap();
                relay_tcp(s, target).await;
            });
        }
    });
    addr
}

fn bench_key() -> String {
    ring::rand::generate::<[u8; 16]>(&ring::rand::SystemRandom::new())
        .expect("the system random source is available")
        .expose()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

async fn spawn_ss_proxy(cipher: ShadowsocksCipher, pass: String) -> (SocketAddr, SocketAddr) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tcp_addr = listener.local_addr().unwrap();
    let master = shadowsocks::master_key(&pass, cipher.key_len());
    tokio::spawn(async move {
        while let Ok((s, _)) = listener.accept().await {
            let _ = s.set_nodelay(true);
            let pass = pass.clone();
            tokio::spawn(async move {
                let mut ss = shadowsocks::ShadowsocksStream::new(s, cipher, &pass);
                let (host, port) = read_socks5_addr(&mut ss).await;
                let target: SocketAddr = format!("{host}:{port}").parse().unwrap();
                relay_tcp(ss, target).await;
            });
        }
    });
    let udp = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let udp_addr = udp.local_addr().unwrap();
    tokio::spawn(async move {
        let mut buf = vec![0u8; 65536];
        while let Ok((n, peer)) = udp.recv_from(&mut buf).await {
            if let Some(((host, port), payload)) =
                shadowsocks::open_packet(cipher, &master, &buf[..n])
            {
                let addr_bytes = shadowsocks::encode_address(&host, port).unwrap();
                let resp = shadowsocks::seal_packet(cipher, &master, &addr_bytes, &payload);
                let _ = udp.send_to(&resp, peer).await;
            }
        }
    });
    (tcp_addr, udp_addr)
}

async fn spawn_mixed(echo_ip: IpAddr) -> (SocketAddr, watch::Sender<bool>) {
    let rule = RoutingRule {
        id: "allow-echo".into(),
        name: "allow echo".into(),
        enabled: true,
        priority: 1,
        processes: vec![],
        domains: vec![],
        cidrs: vec![format!("{echo_ip}/32")],
        ports: vec![],
        protocol: TransportProtocol::Any,
        action: RuleAction::Direct,
        via_nic: None,
        nic_missing_policy: Default::default(),
        udp_action: None,
        udp_egress: None,
        match_any_host: false,
        group: None,
        tags: vec![],
        hit_count: 0,
    };
    let mut protection = AdvancedProtectionConfig::default();
    // Raise loop repeat cap so 100+ rapid benchmark handshakes do not trip loop protection.
    protection.loop_detection.burst_max_conns_per_target = 10_000;
    let ctx = Arc::new(EngineContext {
        rules: Arc::new(RuleEngine::new(vec![rule], vec![], RuleAction::Block)),
        telemetry: Arc::new(TelemetryStore::new()),
        loop_guard: Arc::new(LoopGuard::new()),
        dns_cfg: Arc::new(ArcSwap::from_pointee(DnsAndLeakConfig::default())),
        protection: Arc::new(ArcSwap::from_pointee(protection)),
        mixed_listen_addr: "127.0.0.1:0".into(),
        tun_name: "bench-tun0".into(),
        tun_mtu: 1500,
        tun_ipv6: false,
        port: None,
        stack: Default::default(),
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = watch::channel(false);
    tokio::spawn(serve_listener(listener, ctx, rx));
    (addr, tx)
}

async fn bench_direct_and_mixed(echo_tcp: SocketAddr, echo_udp: SocketAddr) {
    println!("\n=== TCP/UDP Loopback Throughput & Latency ===");
    // 1. Direct TCP baseline
    let mut s = TcpStream::connect(echo_tcp).await.unwrap();
    s.set_nodelay(true).unwrap();
    let pings = ping_rtt(&mut s, 1000).await;
    report_lat("Direct TCP 64B ping RTT", pings);
    let t0 = Instant::now();
    echo_roundtrip(s, BULK_1).await.unwrap();
    report_bw("Direct TCP 1-stream", BULK_1, t0.elapsed());

    let t0 = Instant::now();
    let mut futs = Vec::new();
    for _ in 0..BULK_PAR_STREAMS {
        futs.push(tokio::spawn(async move {
            let s = TcpStream::connect(echo_tcp).await.unwrap();
            s.set_nodelay(true).unwrap();
            echo_roundtrip(s, BULK_PAR_EACH).await.unwrap();
        }));
    }
    for f in futs {
        f.await.unwrap();
    }
    report_bw(
        "Direct TCP 8-stream",
        BULK_PAR_STREAMS * BULK_PAR_EACH,
        t0.elapsed(),
    );

    // 2. MixedInbound HTTP CONNECT
    let (mixed_addr, mixed_stop) = spawn_mixed(echo_tcp.ip()).await;
    let mut hs_samples = Vec::with_capacity(100);
    for _ in 0..100 {
        let t0 = Instant::now();
        let mut s = TcpStream::connect(mixed_addr).await.unwrap();
        s.set_nodelay(true).unwrap();
        http::connect(&mut s, None, &echo_tcp.ip().to_string(), echo_tcp.port())
            .await
            .unwrap();
        hs_samples.push(t0.elapsed());
    }
    report_lat("Mixed HTTP CONNECT handshake", hs_samples);

    let mut s = TcpStream::connect(mixed_addr).await.unwrap();
    s.set_nodelay(true).unwrap();
    http::connect(&mut s, None, &echo_tcp.ip().to_string(), echo_tcp.port())
        .await
        .unwrap();
    report_lat("Mixed HTTP 64B ping RTT", ping_rtt(&mut s, 500).await);
    let t0 = Instant::now();
    echo_roundtrip(s, BULK_1).await.unwrap();
    report_bw("Mixed HTTP 1-stream", BULK_1, t0.elapsed());

    let t0 = Instant::now();
    let mut futs = Vec::new();
    for _ in 0..BULK_PAR_STREAMS {
        futs.push(tokio::spawn(async move {
            let mut s = TcpStream::connect(mixed_addr).await.unwrap();
            s.set_nodelay(true).unwrap();
            http::connect(&mut s, None, &echo_tcp.ip().to_string(), echo_tcp.port())
                .await
                .unwrap();
            echo_roundtrip(s, BULK_PAR_EACH).await.unwrap();
        }));
    }
    for f in futs {
        f.await.unwrap();
    }
    report_bw(
        "Mixed HTTP 8-stream",
        BULK_PAR_STREAMS * BULK_PAR_EACH,
        t0.elapsed(),
    );

    // 3. MixedInbound SOCKS5 TCP
    let mut hs_samples = Vec::with_capacity(100);
    for _ in 0..100 {
        let t0 = Instant::now();
        let mut s = TcpStream::connect(mixed_addr).await.unwrap();
        s.set_nodelay(true).unwrap();
        socks5::request(
            &mut s,
            None,
            socks5::CONNECT,
            &echo_tcp.ip().to_string(),
            echo_tcp.port(),
        )
        .await
        .unwrap();
        hs_samples.push(t0.elapsed());
    }
    report_lat("Mixed SOCKS5 handshake", hs_samples);

    let mut s = TcpStream::connect(mixed_addr).await.unwrap();
    s.set_nodelay(true).unwrap();
    socks5::request(
        &mut s,
        None,
        socks5::CONNECT,
        &echo_tcp.ip().to_string(),
        echo_tcp.port(),
    )
    .await
    .unwrap();
    let t0 = Instant::now();
    echo_roundtrip(s, BULK_1).await.unwrap();
    report_bw("Mixed SOCKS5 1-stream", BULK_1, t0.elapsed());

    let t0 = Instant::now();
    let mut futs = Vec::new();
    for _ in 0..BULK_PAR_STREAMS {
        futs.push(tokio::spawn(async move {
            let mut s = TcpStream::connect(mixed_addr).await.unwrap();
            s.set_nodelay(true).unwrap();
            socks5::request(
                &mut s,
                None,
                socks5::CONNECT,
                &echo_tcp.ip().to_string(),
                echo_tcp.port(),
            )
            .await
            .unwrap();
            echo_roundtrip(s, BULK_PAR_EACH).await.unwrap();
        }));
    }
    for f in futs {
        f.await.unwrap();
    }
    report_bw(
        "Mixed SOCKS5 8-stream",
        BULK_PAR_STREAMS * BULK_PAR_EACH,
        t0.elapsed(),
    );

    // 4. MixedInbound SOCKS5 UDP relay
    let mut ctrl = TcpStream::connect(mixed_addr).await.unwrap();
    ctrl.write_all(&[5, 1, 0]).await.unwrap();
    let mut rep = [0u8; 2];
    ctrl.read_exact(&mut rep).await.unwrap();
    ctrl.write_all(&[5, 3, 0, 1, 0, 0, 0, 0, 0, 0])
        .await
        .unwrap();
    let mut head = [0u8; 4];
    ctrl.read_exact(&mut head).await.unwrap();
    let mut ipb = [0u8; 4];
    ctrl.read_exact(&mut ipb).await.unwrap();
    let relay_port = ctrl.read_u16().await.unwrap();
    let relay_addr = SocketAddr::new(Ipv4Addr::from(ipb).into(), relay_port);

    let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mut dgram = vec![0u8, 0, 0, 1];
    match echo_udp.ip() {
        IpAddr::V4(v4) => dgram.extend_from_slice(&v4.octets()),
        _ => unreachable!(),
    }
    dgram.extend_from_slice(&echo_udp.port().to_be_bytes());
    let payload = [0x33u8; 512];
    dgram.extend_from_slice(&payload);
    let mut rbuf = vec![0u8; 2048];
    let mut udp_samples = Vec::with_capacity(500);
    for _ in 0..500 {
        let t0 = Instant::now();
        udp.send_to(&dgram, relay_addr).await.unwrap();
        let (n, _) = udp.recv_from(&mut rbuf).await.unwrap();
        assert_eq!(n, dgram.len());
        udp_samples.push(t0.elapsed());
    }
    report_lat("Mixed SOCKS5 UDP 512B RTT", udp_samples);
    drop(ctrl);
    let _ = mixed_stop.send(true);
}

async fn bench_upstreams_and_chain(echo_tcp: SocketAddr) {
    println!("\n=== Upstream Protocols & 3-Hop Chain ===");
    let target_ip = echo_tcp.ip().to_string();
    let target_port = echo_tcp.port();

    // SOCKS4a
    let s4_addr = spawn_socks4_proxy().await;
    let mut hs = Vec::with_capacity(100);
    for _ in 0..100 {
        let t0 = Instant::now();
        let mut s = TcpStream::connect(s4_addr).await.unwrap();
        s.set_nodelay(true).unwrap();
        socks4::connect(&mut s, "bench", &target_ip, target_port)
            .await
            .unwrap();
        hs.push(t0.elapsed());
    }
    report_lat("Upstream SOCKS4a handshake", hs);
    let mut s = TcpStream::connect(s4_addr).await.unwrap();
    s.set_nodelay(true).unwrap();
    socks4::connect(&mut s, "bench", &target_ip, target_port)
        .await
        .unwrap();
    let t0 = Instant::now();
    echo_roundtrip(s, BULK_1).await.unwrap();
    report_bw("Upstream SOCKS4a 1-stream", BULK_1, t0.elapsed());

    // SOCKS5 RFC 1929 auth
    let s5_addr = spawn_socks5_proxy(true).await;
    let auth_pass = bench_key();
    let auth = Some(Credentials {
        username: "u",
        password: &auth_pass,
    });
    let mut hs = Vec::with_capacity(100);
    for _ in 0..100 {
        let t0 = Instant::now();
        let mut s = TcpStream::connect(s5_addr).await.unwrap();
        s.set_nodelay(true).unwrap();
        socks5::request(&mut s, auth, socks5::CONNECT, &target_ip, target_port)
            .await
            .unwrap();
        hs.push(t0.elapsed());
    }
    report_lat("Upstream SOCKS5+auth handshake", hs);
    let mut s = TcpStream::connect(s5_addr).await.unwrap();
    s.set_nodelay(true).unwrap();
    socks5::request(&mut s, auth, socks5::CONNECT, &target_ip, target_port)
        .await
        .unwrap();
    let t0 = Instant::now();
    echo_roundtrip(s, BULK_1).await.unwrap();
    report_bw("Upstream SOCKS5+auth 1-stream", BULK_1, t0.elapsed());

    // HTTP CONNECT Basic auth
    let h_addr = spawn_http_proxy(None).await;
    let mut hs = Vec::with_capacity(100);
    for _ in 0..100 {
        let t0 = Instant::now();
        let mut s = TcpStream::connect(h_addr).await.unwrap();
        s.set_nodelay(true).unwrap();
        http::connect(&mut s, auth, &target_ip, target_port)
            .await
            .unwrap();
        hs.push(t0.elapsed());
    }
    report_lat("Upstream HTTP+Basic handshake", hs);
    let mut s = TcpStream::connect(h_addr).await.unwrap();
    s.set_nodelay(true).unwrap();
    http::connect(&mut s, auth, &target_ip, target_port)
        .await
        .unwrap();
    let t0 = Instant::now();
    echo_roundtrip(s, BULK_1).await.unwrap();
    report_bw("Upstream HTTP+Basic 1-stream", BULK_1, t0.elapsed());

    // HTTPS proxy (rustls TLS, loopback test cert)
    let tls_addr = spawn_http_proxy(Some(tls_server_cfg("bench.local"))).await;
    let mut hs = Vec::with_capacity(50);
    for _ in 0..50 {
        let t0 = Instant::now();
        let s = TcpStream::connect(tls_addr).await.unwrap();
        s.set_nodelay(true).unwrap();
        let mut ts = tls::connect(Box::new(s), "bench.local", true)
            .await
            .unwrap();
        http::connect(&mut ts, auth, &target_ip, target_port)
            .await
            .unwrap();
        hs.push(t0.elapsed());
    }
    report_lat("Upstream HTTPS(TLS) handshake", hs);
    let s = TcpStream::connect(tls_addr).await.unwrap();
    s.set_nodelay(true).unwrap();
    let mut ts = tls::connect(Box::new(s), "bench.local", true)
        .await
        .unwrap();
    http::connect(&mut ts, auth, &target_ip, target_port)
        .await
        .unwrap();
    let t0 = Instant::now();
    echo_roundtrip(ts, BULK_1).await.unwrap();
    report_bw("Upstream HTTPS(TLS) 1-stream", BULK_1, t0.elapsed());

    // Shadowsocks AEAD (all 3 ciphers, TCP + UDP)
    for cipher in ShadowsocksCipher::ALL {
        let pass = bench_key();
        let (ss_tcp, ss_udp) = spawn_ss_proxy(cipher, pass.clone()).await;
        let raw = TcpStream::connect(ss_tcp).await.unwrap();
        raw.set_nodelay(true).unwrap();
        let ss = shadowsocks::connect(Box::new(raw), cipher, &pass, &target_ip, target_port)
            .await
            .unwrap();
        let t0 = Instant::now();
        echo_roundtrip(ss, BULK_1).await.unwrap();
        report_bw(&format!("SS {cipher:?} TCP"), BULK_1, t0.elapsed());

        if cipher == ShadowsocksCipher::Aes128Gcm {
            let t0 = Instant::now();
            let mut futs = Vec::new();
            for _ in 0..BULK_PAR_STREAMS {
                let target_ip = target_ip.clone();
                let pass = pass.clone();
                futs.push(tokio::spawn(async move {
                    let raw = TcpStream::connect(ss_tcp).await.unwrap();
                    raw.set_nodelay(true).unwrap();
                    let ss =
                        shadowsocks::connect(Box::new(raw), cipher, &pass, &target_ip, target_port)
                            .await
                            .unwrap();
                    echo_roundtrip(ss, BULK_PAR_EACH).await.unwrap();
                }));
            }
            for f in futs {
                f.await.unwrap();
            }
            report_bw(
                "SS Aes128Gcm TCP 8-stream",
                BULK_PAR_STREAMS * BULK_PAR_EACH,
                t0.elapsed(),
            );
        }

        // SS UDP roundtrip RTT
        let mut ss_node = bare_node(ss_udp, ProxyProtocol::Shadowsocks);
        ss_node.cipher = Some(cipher);
        ss_node.password = Some(pass);
        let sess = shadowsocks::UdpSession::from_node(&ss_node).unwrap();
        let client_udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let payload = [0x42u8; 512];
        let mut rbuf = vec![0u8; 2048];
        let mut samples = Vec::with_capacity(500);
        for _ in 0..500 {
            let t0 = Instant::now();
            let pkt = sess.seal(&target_ip, target_port, &payload).unwrap();
            client_udp.send_to(&pkt, ss_udp).await.unwrap();
            let (n, _) = client_udp.recv_from(&mut rbuf).await.unwrap();
            let (_, got) = sess.open(&rbuf[..n]).unwrap();
            assert_eq!(got.len(), payload.len());
            samples.push(t0.elapsed());
        }
        report_lat(&format!("SS {cipher:?} UDP 512B"), samples);
    }

    // 3-hop chain: HTTPS -> SOCKS5 -> Shadowsocks (chacha20-ietf-poly1305) -> echo
    let hop1 = spawn_http_proxy(Some(tls_server_cfg("hop1.local"))).await;
    let hop2 = spawn_socks5_proxy(true).await;
    let hop3_key = bench_key();
    let (hop3, _) = spawn_ss_proxy(ShadowsocksCipher::Chacha20IetfPoly1305, hop3_key.clone()).await;
    let mut n1 = bare_node(hop1, ProxyProtocol::Https);
    n1.tls_skip_verify = true;
    let mut n2 = bare_node(hop2, ProxyProtocol::Socks5);
    n2.username = Some("u".into());
    n2.password = Some(bench_key());
    let mut n3 = bare_node(hop3, ProxyProtocol::Shadowsocks);
    n3.cipher = Some(ShadowsocksCipher::Chacha20IetfPoly1305);
    n3.password = Some(hop3_key);
    let route = UpstreamRoute {
        via: vec![n1, n2],
        exit: n3,
    };

    let mut hs = Vec::with_capacity(30);
    for _ in 0..30 {
        let t0 = Instant::now();
        let raw = TcpStream::connect(hop1).await.unwrap();
        raw.set_nodelay(true).unwrap();
        let stream = UpstreamStream::new(raw).unwrap();
        let _s = chain::connect_route(stream, &route, &target_ip, target_port)
            .await
            .unwrap();
        hs.push(t0.elapsed());
    }
    report_lat("3-hop HTTPS->S5->SS handshake", hs);
    let raw = TcpStream::connect(hop1).await.unwrap();
    raw.set_nodelay(true).unwrap();
    let s = chain::connect_route(
        UpstreamStream::new(raw).unwrap(),
        &route,
        &target_ip,
        target_port,
    )
    .await
    .unwrap();
    let bulk3 = 32 * 1024 * 1024;
    let t0 = Instant::now();
    echo_roundtrip(s, bulk3).await.unwrap();
    report_bw("3-hop HTTPS->S5->SS 1-stream", bulk3, t0.elapsed());
}

async fn bench_fakeip_dns() {
    println!("\n=== FakeIP Pool (1M ops) & Built-in DNS Server ===");
    let pool = FakePool::new(
        "198.18.0.0/15".parse().unwrap(),
        None,
        1_000_000,
        Duration::from_secs(600),
    )
    .unwrap();
    let cap = pool.capacity();
    let names: Vec<String> = (0..1024).map(|i| format!("d{i}.bench.test")).collect();
    let t0 = Instant::now();
    let mut last_ip = None;
    for i in 0..1_000_000usize {
        // Mix of hot hits and fresh unique names to exercise LRU eviction.
        let ip = if i % 4 == 0 {
            let unique = format!("u{i}.bench.test");
            pool.map(&unique, false).unwrap()
        } else {
            pool.map(&names[i & 1023], false).unwrap()
        };
        last_ip = Some(pool.lookup(ip));
    }
    let elapsed = t0.elapsed();
    let stats = pool.stats();
    println!(
        "  FakePool(198.18/15 cap={cap}) 1M map+lookup: {:.3}s ({:.2}M ops/s) evictions={} last_hit={}",
        elapsed.as_secs_f64(),
        1.0 / elapsed.as_secs_f64(),
        stats.evictions,
        last_ip.flatten().is_some()
    );

    let cfg = DnsServerConfig {
        enabled: true,
        mode: DnsServerMode::FakeIp,
        upstreams: vec!["127.0.0.1:9".into()],
        ..DnsServerConfig::default()
    };
    let dns = DnsRuntime::start_unpublished(
        &cfg,
        false,
        OutboundGuard::None,
        Some("127.0.0.1:0".parse().unwrap()),
        Duration::from_millis(200),
    )
    .unwrap();
    let addr = dns.listen_addr().unwrap();

    // Serial UDP RTT
    let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let q = wire::build_query(0x1234, "hot.bench.test", wire::TYPE_A).unwrap();
    let mut buf = vec![0u8; 512];
    let mut samples = Vec::with_capacity(1000);
    for _ in 0..1000 {
        let t0 = Instant::now();
        sock.send_to(&q, addr).await.unwrap();
        let (n, _) = sock.recv_from(&mut buf).await.unwrap();
        assert!(n >= 12);
        samples.push(t0.elapsed());
    }
    report_lat("FakeIP DNS UDP serial RTT", samples);

    // Concurrent UDP QPS (64 tasks x 500 = 32,000 queries)
    let workers = 64usize;
    let per = 500usize;
    let t0 = Instant::now();
    let mut futs = Vec::new();
    for w in 0..workers {
        futs.push(tokio::spawn(async move {
            let s = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let mut b = vec![0u8; 512];
            for i in 0..per {
                let q = wire::build_query(
                    i as u16,
                    &format!("w{w}-{}.bench.test", i & 63),
                    wire::TYPE_A,
                )
                .unwrap();
                s.send_to(&q, addr).await.unwrap();
                let _ = s.recv_from(&mut b).await.unwrap();
            }
        }));
    }
    for f in futs {
        f.await.unwrap();
    }
    let elapsed = t0.elapsed();
    let total = workers * per;
    println!(
        "  FakeIP DNS UDP 64-way {total} queries: {:.3}s ({:.0} QPS)",
        elapsed.as_secs_f64(),
        total as f64 / elapsed.as_secs_f64()
    );

    // TCP DNS pipelined (1000 queries)
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.set_nodelay(true).unwrap();
    let mut framed = (q.len() as u16).to_be_bytes().to_vec();
    framed.extend_from_slice(&q);
    let t0 = Instant::now();
    for _ in 0..1000 {
        stream.write_all(&framed).await.unwrap();
        let mut len = [0u8; 2];
        stream.read_exact(&mut len).await.unwrap();
        let mut body = vec![0u8; u16::from_be_bytes(len) as usize];
        stream.read_exact(&mut body).await.unwrap();
    }
    let elapsed = t0.elapsed();
    println!(
        "  FakeIP DNS TCP 1000 serial queries: {:.3}s ({:.0} QPS)",
        elapsed.as_secs_f64(),
        1000.0 / elapsed.as_secs_f64()
    );
}

fn bench_ipc() {
    println!("\n=== Service IPC (Real OS Pipe / Unix Socket) ===");
    let dir = tempfile::tempdir().unwrap();
    let endpoint = Endpoint::for_data_dir(dir.path()).unwrap();
    let _server = IpcServer::start(
        endpoint.clone(),
        Arc::new(|req| match req {
            Request::Ping => Response::ok(Reply::Pong {
                protocol: PROTOCOL_VERSION,
            }),
            _ => Response::ok(Reply::Ack),
        }),
    )
    .unwrap();
    let timeout = Duration::from_secs(5);
    // Warmup
    let _ = call(&endpoint, &Request::Ping, timeout).unwrap();
    let mut samples = Vec::with_capacity(500);
    for _ in 0..500 {
        let t0 = Instant::now();
        let _ = call(&endpoint, &Request::Ping, timeout).unwrap();
        samples.push(t0.elapsed());
    }
    report_lat("IPC Ping serial RTT", samples);

    let threads = 16usize;
    let per = 250usize;
    let done = Arc::new(AtomicUsize::new(0));
    let t0 = Instant::now();
    let mut handles = Vec::new();
    for _ in 0..threads {
        let ep = endpoint.clone();
        let done = Arc::clone(&done);
        handles.push(std::thread::spawn(move || {
            for _ in 0..per {
                let _ = call(&ep, &Request::Ping, timeout).unwrap();
                done.fetch_add(1, Ordering::Relaxed);
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    let elapsed = t0.elapsed();
    let total = done.load(Ordering::Relaxed);
    println!(
        "  IPC 16-client {total} pings: {:.3}s ({:.0} req/s)",
        elapsed.as_secs_f64(),
        total as f64 / elapsed.as_secs_f64()
    );
}

struct BenchTunDevice {
    mtu: usize,
    to_stack: Mutex<VecDeque<Vec<u8>>>,
    from_stack: Mutex<VecDeque<Vec<u8>>>,
    ready: Condvar,
}

impl BenchTunDevice {
    fn new(mtu: usize) -> Self {
        Self {
            mtu,
            to_stack: Mutex::new(VecDeque::new()),
            from_stack: Mutex::new(VecDeque::new()),
            ready: Condvar::new(),
        }
    }
}

impl TunDevice for BenchTunDevice {
    fn name(&self) -> &str {
        "bench-tun0"
    }
    fn mtu(&self) -> usize {
        self.mtu
    }
    fn try_recv(&self) -> Result<Option<Vec<u8>>> {
        Ok(self.to_stack.lock().pop_front())
    }
    fn wait_readable(&self, timeout: Duration) {
        let mut g = self.to_stack.lock();
        if g.is_empty() {
            self.ready.wait_for(&mut g, timeout);
        }
    }
    fn send(&self, packet: &[u8]) -> Result<()> {
        self.from_stack.lock().push_back(packet.to_vec());
        Ok(())
    }
}

struct MemPhy {
    rx: VecDeque<Vec<u8>>,
    tx: Vec<Vec<u8>>,
    mtu: usize,
}

impl Device for MemPhy {
    type RxToken<'a> = MemRx;
    type TxToken<'a> = MemTx<'a>;

    fn receive(&mut self, _ts: SmolInstant) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        let pkt = self.rx.pop_front()?;
        Some((MemRx(pkt), MemTx(&mut self.tx)))
    }
    fn transmit(&mut self, _ts: SmolInstant) -> Option<Self::TxToken<'_>> {
        Some(MemTx(&mut self.tx))
    }
    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ip;
        caps.max_transmission_unit = self.mtu;
        caps
    }
}

struct MemRx(Vec<u8>);
impl RxToken for MemRx {
    fn consume<R, F>(self, f: F) -> R
    where
        F: FnOnce(&[u8]) -> R,
    {
        f(&self.0)
    }
}

struct MemTx<'a>(&'a mut Vec<Vec<u8>>);
impl TxToken for MemTx<'_> {
    fn consume<R, F>(self, len: usize, f: F) -> R
    where
        F: FnOnce(&mut [u8]) -> R,
    {
        let mut buf = vec![0u8; len];
        let r = f(&mut buf);
        self.0.push(buf);
        r
    }
}

fn bench_tun_stack_profile(
    profile: TunStackProfile,
    echo_tcp: SocketAddr,
    rt: &tokio::runtime::Handle,
) {
    let cfg = TunConfig {
        buffer: TunBufferConfig {
            profile,
            ..TunBufferConfig::default()
        },
        ..TunConfig::default()
    };
    let dev = Arc::new(BenchTunDevice::new(usize::from(cfg.mtu)));
    let rule = RoutingRule {
        id: "allow-echo".into(),
        name: "allow echo".into(),
        enabled: true,
        priority: 1,
        processes: vec![],
        domains: vec![],
        cidrs: vec![format!("{}/32", echo_tcp.ip())],
        ports: vec![],
        protocol: TransportProtocol::Any,
        action: RuleAction::Direct,
        via_nic: None,
        nic_missing_policy: Default::default(),
        udp_action: None,
        udp_egress: None,
        match_any_host: false,
        group: None,
        tags: vec![],
        hit_count: 0,
    };
    let protection = AdvancedProtectionConfig {
        tun_buffer: cfg.buffer.clone(),
        ..AdvancedProtectionConfig::default()
    };
    let ctx = Arc::new(EngineContext {
        rules: Arc::new(RuleEngine::new(vec![rule], vec![], RuleAction::Block)),
        telemetry: Arc::new(TelemetryStore::new()),
        loop_guard: Arc::new(LoopGuard::new()),
        dns_cfg: Arc::new(ArcSwap::from_pointee(DnsAndLeakConfig::default())),
        protection: Arc::new(ArcSwap::from_pointee(protection)),
        mixed_listen_addr: "127.0.0.1:0".into(),
        tun_name: cfg.name.clone(),
        tun_mtu: cfg.mtu,
        tun_ipv6: false,
        port: None,
        stack: Default::default(),
    });
    let mut stack = TunStack::new(&cfg);

    // Guest smoltcp client representing an app inside the TUN route.
    let mut cphy = MemPhy {
        rx: VecDeque::new(),
        tx: Vec::new(),
        mtu: usize::from(cfg.mtu),
    };
    let mut ciface_cfg = IfaceConfig::new(HardwareAddress::Ip);
    ciface_cfg.random_seed = 0x1234_5678;
    let mut ciface = Interface::new(ciface_cfg, &mut cphy, SmolInstant::from_millis(0));
    ciface.update_ip_addrs(|a| {
        let _ = a.push(IpCidr::new(
            IpAddress::Ipv4(Ipv4Address::new(198, 18, 0, 2)),
            15,
        ));
    });
    let _ = ciface
        .routes_mut()
        .add_default_ipv4_route(Ipv4Address::new(198, 18, 0, 1));
    let mut csocks = SocketSet::new(vec![]);
    let mut sock = TcpSocket::new(
        SocketBuffer::new(vec![0u8; 128 * 1024]),
        SocketBuffer::new(vec![0u8; 128 * 1024]),
    );
    sock.set_nagle_enabled(false);
    sock.set_ack_delay(None);
    let handle = csocks.add(sock);
    let IpAddr::V4(v4) = echo_tcp.ip() else {
        unreachable!()
    };
    csocks
        .get_mut::<TcpSocket>(handle)
        .connect(
            ciface.context(),
            (Ipv4Address::from(v4.octets()), echo_tcp.port()),
            45000,
        )
        .unwrap();

    let total_bytes = 32 * 1024 * 1024; // 32 MiB echo through full smoltcp -> TunStack -> TCP loopback echo
    let send_buf = vec![0x55u8; 32 * 1024];
    let mut recv_buf = vec![0u8; 32 * 1024];
    let mut sent = 0usize;
    let mut recvd = 0usize;
    let mut first_byte_at = None;
    let mut peak_staging = 0usize;
    let mut peak_ring = 0usize;
    let mut grow_events = 0u64;
    let mut shrink_events = 0u64;
    let started = Instant::now();
    let deadline = started + Duration::from_secs(15);

    while recvd < total_bytes && Instant::now() < deadline {
        let now = SmolInstant::from_millis(started.elapsed().as_millis() as i64);
        ciface.poll(now, &mut cphy, &mut csocks);
        {
            let mut g = dev.to_stack.lock();
            g.extend(cphy.tx.drain(..));
        }
        stack.step(dev.as_ref(), &ctx, rt);
        {
            let mut g = dev.from_stack.lock();
            cphy.rx.extend(g.drain(..));
        }
        ciface.poll(now, &mut cphy, &mut csocks);

        let sock = csocks.get_mut::<TcpSocket>(handle);
        if sock.can_send() && sent < total_bytes {
            let n = (total_bytes - sent).min(send_buf.len());
            if let Ok(w) = sock.send_slice(&send_buf[..n]) {
                sent += w;
            }
        }
        while sock.can_recv() {
            if let Ok(r) = sock.recv_slice(&mut recv_buf) {
                if r > 0 {
                    if first_byte_at.is_none() {
                        first_byte_at = Some(started.elapsed());
                    }
                    recvd += r;
                }
            }
        }
        let bs = stack.buffer_stats();
        peak_staging = peak_staging.max(bs.staging_bytes_allocated);
        peak_ring = peak_ring.max(bs.ring_bytes_total);
        grow_events = grow_events.max(bs.grow_events);
        shrink_events = shrink_events.max(bs.shrink_events);
        if cphy.tx.is_empty() && dev.from_stack.lock().is_empty() {
            std::thread::yield_now();
        }
    }
    let burst_elapsed = started.elapsed();

    // Idle phase: keep TCP socket open with no traffic and wait for idle_shrink to release Tier-2.
    let (_, _, _, idle_dur) = cfg.buffer.effective_params();
    let idle_wait = idle_dur + Duration::from_millis(400);
    let idle_start = Instant::now();
    while idle_start.elapsed() < idle_wait {
        let now = SmolInstant::from_millis(started.elapsed().as_millis() as i64);
        ciface.poll(now, &mut cphy, &mut csocks);
        dev.to_stack.lock().extend(cphy.tx.drain(..));
        stack.step(dev.as_ref(), &ctx, rt);
        cphy.rx.extend(dev.from_stack.lock().drain(..));
        std::thread::sleep(Duration::from_millis(50));
    }
    let after_idle = stack.buffer_stats();
    let mibs = (recvd as f64 / (1024.0 * 1024.0)) / burst_elapsed.as_secs_f64();
    let fb_ms = first_byte_at.map_or(-1.0, |d| d.as_secs_f64() * 1e3);
    println!(
        "  TUN {:<14} {recvd:>7}/{total_bytes}B in {:>5.2}s | {:>6.2} MiB/s 1-way | 1stB={fb_ms:>5.2}ms | peakRing={:>4}KiB peakStage={:>4}KiB idleStage={:>3}KiB grow={} shrink={}",
        format!("{profile:?}"),
        burst_elapsed.as_secs_f64(),
        mibs,
        peak_ring / 1024,
        peak_staging / 1024,
        after_idle.staging_bytes_allocated / 1024,
        after_idle.grow_events,
        after_idle.shrink_events
    );
}

fn print_engine_inventory() {
    println!(
        "=== Registered Engine Modes on {}-{} ===",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    let host = probe_host(None);
    let reg = EngineRegistry::with_defaults();
    for d in reg.descriptors() {
        let r = assess_engine(d.mode, &host);
        println!(
            "  {:<20} stage={:<16} tcp={:<5} udp={:<5} admin={:<5} driver={:<5} readiness={:?}",
            format!("{:?}", d.mode),
            format!("{:?}", d.stage),
            d.capabilities.tcp,
            d.capabilities.udp,
            d.capabilities.requires_admin,
            d.capabilities.requires_driver,
            r.level
        );
    }
}

fn main() -> Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()?;
    let handle = rt.handle().clone();

    print_engine_inventory();

    rt.block_on(async {
        let echo_tcp = spawn_echo_tcp().await;
        let echo_udp = spawn_echo_udp().await;
        bench_direct_and_mixed(echo_tcp, echo_udp).await;
        bench_upstreams_and_chain(echo_tcp).await;
        bench_fakeip_dns().await;
    });

    bench_ipc();

    println!("\n=== In-Memory TunStack (Two-Tier Adaptive TCP Buffer, 32 MiB Echo) ===");
    let echo_tcp = rt.block_on(spawn_echo_tcp());
    for profile in [
        TunStackProfile::LowMemory,
        TunStackProfile::Adaptive,
        TunStackProfile::HighThroughput,
    ] {
        bench_tun_stack_profile(profile, echo_tcp, &handle);
    }
    Ok(())
}
