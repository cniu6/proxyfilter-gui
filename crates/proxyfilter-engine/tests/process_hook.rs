//! The process injection engine against a real second process: a copy of this
//! test program is named by a rule, gets the DLL, and connects to a
//! documentation address that answers nowhere. Only a hooked connection can
//! come back, through a fake SOCKS5 proxy that says where it was asked to go.
//!
//! Opt in with PROXYFILTER_HOOK_TEST=1, and build with PROXYFILTER_EMBED_HOOK
//! set so the DLL is inside the test program.
#![cfg(windows)]

use arc_swap::ArcSwap;
use proxyfilter_core::{
    AdvancedProtectionConfig, DefaultRulePolicy, DnsAndLeakConfig, EngineMode, ProxyNode,
    ProxyProtocol, RoutingRule, RuleAction, RuleEngine, Tables, TelemetryStore, TransportProtocol,
};
use proxyfilter_engine::{EngineContext, EngineRegistry, EngineStatus, LoopGuard};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::Win32::Networking::WinSock as ws;

/// TEST-NET-3: routed nowhere, so a direct connection never succeeds.
const TARGET: [u8; 4] = [203, 0, 113, 7];
const CLIENT_ENV: &str = "PROXYFILTER_HOOK_CLIENT";
const CLIENT_NAME: &str = "pfhook_client.exe";

fn target(port: u16) -> SocketAddr {
    SocketAddr::from((TARGET, port))
}

/// A SOCKS5 proxy that answers each CONNECT with the address it was given.
fn proxy() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let _ = serve(conn);
            });
        }
    });
    port
}

fn serve(mut conn: TcpStream) -> std::io::Result<()> {
    let mut hello = [0u8; 2];
    conn.read_exact(&mut hello)?;
    conn.read_exact(&mut vec![0u8; usize::from(hello[1])])?;
    conn.write_all(&[5, 0])?;
    let mut head = [0u8; 4];
    conn.read_exact(&mut head)?;
    assert_eq!(head[3], 1, "an IPv4 target");
    let mut a = [0u8; 6];
    conn.read_exact(&mut a)?;
    conn.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])?;
    let port = u16::from_be_bytes([a[4], a[5]]);
    writeln!(conn, "via-proxy {}.{}.{}.{}:{port}", a[0], a[1], a[2], a[3])?;
    let mut rest = [0u8; 64];
    while conn.read(&mut rest)? > 0 {}
    Ok(())
}

// ------------------------------------------------------------ the hooked app

fn first_line(mut stream: TcpStream) -> std::io::Result<String> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        if stream.read(&mut byte)? == 0 || byte[0] == b'\n' {
            return Ok(String::from_utf8_lossy(&line).into_owned());
        }
        line.push(byte[0]);
    }
}

/// Connect with `WSAConnect`, which some programs call instead of `connect`.
fn wsa_connect(port: u16) -> std::io::Result<TcpStream> {
    use std::os::windows::io::FromRawSocket;
    // SAFETY: plain Winsock calls on a socket owned by the returned stream.
    unsafe {
        let socket = ws::socket(i32::from(ws::AF_INET), ws::SOCK_STREAM, ws::IPPROTO_TCP);
        assert_ne!(socket, ws::INVALID_SOCKET);
        let stream = TcpStream::from_raw_socket(socket as _);
        let mut to: ws::SOCKADDR_IN = std::mem::zeroed();
        to.sin_family = ws::AF_INET;
        to.sin_port = port.to_be();
        to.sin_addr.S_un.S_addr = u32::from_ne_bytes(TARGET);
        let done = ws::WSAConnect(
            socket,
            std::ptr::addr_of!(to).cast(),
            std::mem::size_of::<ws::SOCKADDR_IN>() as i32,
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
        );
        if done != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(stream)
    }
}

/// Runs only as the copy the rule names; the report is its exit code.
#[test]
fn hooked_client() {
    if std::env::var_os(CLIENT_ENV).is_none() {
        return;
    }
    // Non-blocking `connect`, until the DLL is in.
    let deadline = Instant::now() + Duration::from_secs(20);
    let line = loop {
        let answer = TcpStream::connect_timeout(&target(80), Duration::from_millis(500))
            .and_then(first_line);
        match answer {
            Ok(line) => break line,
            Err(err) => assert!(Instant::now() < deadline, "never hooked: {err}"),
        }
    };
    assert_eq!(line, "via-proxy 203.0.113.7:80", "connect");
    let line = wsa_connect(82).and_then(first_line).unwrap();
    assert_eq!(line, "via-proxy 203.0.113.7:82", "WSAConnect");
    // `tokio` connects with mio, a second non-blocking path.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let line = runtime
        .block_on(tokio::net::TcpStream::connect(target(83)))
        .and_then(|s| s.into_std())
        .and_then(|s| {
            s.set_nonblocking(false)?;
            first_line(s)
        })
        .unwrap();
    assert_eq!(line, "via-proxy 203.0.113.7:83", "tokio connect");
    // A block rule must not fall back to a direct connection.
    let blocked =
        TcpStream::connect_timeout(&target(81), Duration::from_secs(5)).and_then(first_line);
    assert!(
        !matches!(&blocked, Ok(line) if !line.is_empty()),
        "{blocked:?}"
    );
}

// ------------------------------------------------------------------ engine

fn rule(id: &str, priority: i32, port: &str, action: RuleAction) -> RoutingRule {
    RoutingRule {
        id: id.into(),
        name: id.into(),
        enabled: true,
        priority,
        processes: vec![CLIENT_NAME.into()],
        domains: Vec::new(),
        cidrs: Vec::new(),
        ports: (!port.is_empty())
            .then(|| port.to_owned())
            .into_iter()
            .collect(),
        protocol: TransportProtocol::Any,
        action,
        via_nic: None,
        nic_missing_policy: Default::default(),
        udp_action: None,
        udp_egress: None,
        match_any_host: false,
        group: None,
        tags: Vec::new(),
        hit_count: 0,
    }
}

fn context(proxy_port: u16) -> Arc<EngineContext> {
    let tables = Tables {
        rules: vec![
            rule("block-81", 100, "81", RuleAction::Block),
            rule("client", 50, "", RuleAction::Proxy("p".into())),
        ],
        proxies: vec![ProxyNode {
            id: "p".into(),
            name: "p".into(),
            protocol: ProxyProtocol::Socks5,
            host: Ipv4Addr::LOCALHOST.to_string(),
            port: proxy_port,
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            supports_udp: false,
            bind_nic_id: None,
            dns: Vec::new(),
            tags: Vec::new(),
            latency_ms: Some(1),
            healthy: true,
        }],
        ..Default::default()
    };
    Arc::new(EngineContext {
        rules: Arc::new(RuleEngine::new_with_chains(
            tables,
            RuleAction::Direct,
            DefaultRulePolicy::default(),
        )),
        telemetry: Arc::new(TelemetryStore::new()),
        loop_guard: Arc::new(LoopGuard::new()),
        dns_cfg: Arc::new(ArcSwap::from_pointee(DnsAndLeakConfig::default())),
        protection: Arc::new(ArcSwap::from_pointee(AdvancedProtectionConfig::default())),
        mixed_listen_addr: "127.0.0.1:0".into(),
        tun_name: "unused".into(),
        tun_mtu: 1500,
        tun_ipv6: false,
        port: None,
        stack: Default::default(),
    })
}

#[test]
fn a_named_program_is_routed_and_blocked_through_the_hook() {
    if std::env::var_os("PROXYFILTER_HOOK_TEST").is_none() {
        eprintln!("skipped: set PROXYFILTER_HOOK_TEST=1 on a disposable Windows machine");
        return;
    }
    let ctx = context(proxy());
    let engine = EngineRegistry::with_defaults()
        .try_create(EngineMode::ProcessHook)
        .unwrap();
    engine.start(Arc::clone(&ctx)).unwrap();
    assert_eq!(engine.status(), EngineStatus::Running);

    let dir = std::env::temp_dir().join(format!("pfhook-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let client = dir.join(CLIENT_NAME);
    // Another build of this test program, to cover a 32-bit app under a
    // 64-bit engine.
    let source = std::env::var_os("PROXYFILTER_HOOK_CLIENT_EXE")
        .map_or_else(|| std::env::current_exe().unwrap(), Into::into);
    std::fs::copy(source, &client).unwrap();
    let status = std::process::Command::new(&client)
        .args(["--exact", "hooked_client", "--nocapture"])
        .env(CLIENT_ENV, "1")
        .status()
        .unwrap();
    for log in ctx.telemetry.mem_logs().snapshot("", None, 100).entries {
        eprintln!("{}: {}", log.target, log.message);
    }
    engine.stop().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(status.success(), "the hooked client failed: {status}");
}
