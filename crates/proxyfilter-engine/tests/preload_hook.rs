//! `proxyfilter run` against real processes: a copy of this test program is
//! started with the library preloaded and connects to documentation addresses
//! that answer nowhere. Only a hooked connection can come back, through a fake
//! SOCKS5 proxy that says where it was asked to go. Needs no root.
//!
//! Opt in with PROXYFILTER_HOOK_SO pointing at the built library:
//! `cargo build -p proxyfilter-hook`, then
//! `PROXYFILTER_HOOK_SO=$PWD/target/debug/libproxyfilter_hook.so`.
#![cfg(target_os = "linux")]

use arc_swap::ArcSwap;
use proxyfilter_core::{
    AdvancedProtectionConfig, DefaultRulePolicy, DnsAndLeakConfig, EngineMode, ProxyNode,
    ProxyProtocol, RoutingRule, RuleAction, RuleEngine, Tables, TelemetryStore, TransportProtocol,
};
use proxyfilter_engine::redirect::{run_preloaded, RunRefusal};
use proxyfilter_engine::{EngineContext, EngineRegistry, EngineStatus, LoopGuard};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

/// TEST-NET-3 and the IPv6 documentation prefix: routed nowhere.
const TARGET: Ipv4Addr = Ipv4Addr::new(203, 0, 113, 7);
const TARGET6: Ipv6Addr = Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 7);
const ROLE: &str = "PROXYFILTER_HOOK_ROLE";
const CLIENT_NAME: &str = "pfhook_client";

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
    let mut address = vec![0u8; if head[3] == 1 { 4 } else { 16 }];
    conn.read_exact(&mut address)?;
    let mut port = [0u8; 2];
    conn.read_exact(&mut port)?;
    conn.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])?;
    let ip: std::net::IpAddr = match <[u8; 4]>::try_from(address.as_slice()) {
        Ok(v4) => v4.into(),
        Err(_) => <[u8; 16]>::try_from(address.as_slice()).unwrap().into(),
    };
    let asked = SocketAddr::new(ip, u16::from_be_bytes(port));
    writeln!(conn, "via-proxy {asked}")?;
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

fn expect_proxied(stream: std::io::Result<TcpStream>, to: SocketAddr, how: &str) {
    let line = stream.and_then(first_line);
    let line = line.unwrap_or_else(|err| panic!("{how}: {err}"));
    assert_eq!(line, format!("via-proxy {to}"), "{how}");
}

fn connects() {
    let v4 = |port| SocketAddr::from((TARGET, port));
    // Blocking `connect`.
    expect_proxied(TcpStream::connect(v4(80)), v4(80), "connect");
    // Non-blocking `connect`, then poll.
    let timed = TcpStream::connect_timeout(&v4(82), Duration::from_secs(5));
    expect_proxied(timed, v4(82), "connect with a timeout");
    // `tokio` connects with mio.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let stream = runtime
        .block_on(tokio::net::TcpStream::connect(v4(83)))
        .and_then(|s| s.into_std())
        .and_then(|s| s.set_nonblocking(false).map(|()| s));
    expect_proxied(stream, v4(83), "tokio connect");
    if TcpListener::bind("[::1]:0").is_ok() {
        let v6 = SocketAddr::from((TARGET6, 84));
        expect_proxied(TcpStream::connect(v6), v6, "IPv6 connect");
    } else {
        eprintln!("skipped: this machine has no IPv6 loopback");
    }
    // A block rule must not fall back to a direct connection.
    let blocked = TcpStream::connect_timeout(&v4(81), Duration::from_secs(5)).and_then(first_line);
    assert!(
        !matches!(&blocked, Ok(line) if !line.is_empty()),
        "{blocked:?}"
    );
}

fn again(role: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", "hooked_process", "--nocapture"])
        .env(ROLE, role);
    command
}

/// Does nothing as a test; the other processes of this file are started as it.
#[test]
fn hooked_process() {
    let Ok(role) = std::env::var(ROLE) else {
        return;
    };
    match role.as_str() {
        // What `proxyfilter run` does.
        "launch" => {
            std::env::set_var(ROLE, "client");
            let command: Vec<OsString> = [
                std::env::current_exe().unwrap().into_os_string(),
                "--exact".into(),
                "hooked_process".into(),
                "--nocapture".into(),
            ]
            .into();
            let error = run_preloaded(&command).unwrap_err();
            let refused = error.downcast_ref::<RunRefusal>();
            std::process::exit(match refused {
                Some(RunRefusal::EngineNotRunning) => 3,
                _ => 1,
            });
        }
        "client" => {
            connects();
            // The programs it starts inherit the routing.
            assert!(again("child").status().unwrap().success(), "child");
        }
        "child" => {
            let to = SocketAddr::from((TARGET, 85));
            expect_proxied(TcpStream::connect(to), to, "child process");
        }
        other => panic!("unknown role {other}"),
    }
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
        // By default an IPv6 target is not sent through a proxy reached over
        // IPv4; the fake proxy here is one, and the IPv6 hook is under test.
        protection: Arc::new(ArcSwap::from_pointee(AdvancedProtectionConfig {
            dns_ip_leak_protection: false,
            ..Default::default()
        })),
        mixed_listen_addr: "127.0.0.1:0".into(),
        tun_name: "unused".into(),
        tun_mtu: 1500,
        tun_ipv6: false,
        port: None,
        stack: Default::default(),
    })
}

#[test]
fn a_preloaded_program_and_its_children_follow_the_rules() {
    let Some(library) = std::env::var_os("PROXYFILTER_HOOK_SO") else {
        eprintln!("skipped: set PROXYFILTER_HOOK_SO to the built libproxyfilter_hook.so");
        return;
    };
    let ctx = context(proxy());
    let engine = EngineRegistry::with_defaults()
        .try_create(EngineMode::ProcessHook)
        .unwrap();

    let dir = std::env::temp_dir().join(format!("pfhook-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let client = dir.join(CLIENT_NAME);
    std::fs::copy(std::env::current_exe().unwrap(), &client).unwrap();
    std::fs::copy(Path::new(&library), dir.join("libproxyfilter_hook.so")).unwrap();
    let launch = || {
        Command::new(&client)
            .args(["--exact", "hooked_process", "--nocapture"])
            .env(ROLE, "launch")
            .env("XDG_CACHE_HOME", &dir)
            .status()
            .unwrap()
    };

    assert_eq!(launch().code(), Some(3), "started without an engine");
    engine.start(Arc::clone(&ctx)).unwrap();
    assert_eq!(engine.status(), EngineStatus::Running);
    let status = launch();
    for log in ctx.telemetry.mem_logs().snapshot("", None, 100).entries {
        eprintln!("{}: {}", log.target, log.message);
    }
    engine.stop().unwrap();
    assert_eq!(launch().code(), Some(3), "started after the engine stopped");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(status.success(), "the hooked client failed: {status}");
}
