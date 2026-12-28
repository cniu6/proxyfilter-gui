//! Where each flow actually leaves, for every Linux engine. Real apps (copies
//! of the Python interpreter under other names) connect to a server in another
//! network namespace; the server reports the source address it saw, and two
//! fake SOCKS5 proxies log every target they relay. Together that tells apart
//! "direct", "through A", "through B", "through the chain A then B", "out of
//! the second NIC" and "blocked". A third proxy R sits behind both links, so
//! the NIC used to reach a proxy shows too.
//!
//! The fake proxies run as a separate process with no rule exempting them, so
//! the engines must recognise a local proxy core by themselves; a loop would
//! show up as a flood of connections and wrong exits.
//!
//! Runs only inside the namespaces of `scripts/netns/route-exits.sh`, which
//! sets PROXYFILTER_NETNS.
#![cfg(target_os = "linux")]

use arc_swap::ArcSwap;
use proxyfilter_core::{
    AdvancedProtectionConfig, DefaultRulePolicy, DnsAndLeakConfig, EngineMode, NicMissingPolicy,
    ProxyChain, ProxyNode, ProxyProtocol, RoutingRule, RuleAction, RuleEngine, Tables,
    TelemetryStore, TransportProtocol, UdpEgress,
};
use proxyfilter_engine::{EngineContext, EngineRegistry, EngineStatus, LoopGuard};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

const SERVER: &str = "100.64.0.5";
/// Source address of the main interface (veth-a) and of the second one (veth-b).
const MAIN_NIC: &str = "203.0.113.1";
const SECOND_NIC: &str = "198.51.100.1";
const PROXY_A: &str = "127.0.0.1:18001";
const PROXY_B: &str = "127.0.0.1:18002";
const PROXY_R: &str = "100.64.0.6:18003";
const MIXED: &str = "127.0.0.1:17890";
/// Set in the child process that hosts the fake proxies; holds the log path.
const PROXY_ENV: &str = "PROXYFILTER_EXIT_PROXIES";

fn enabled() -> bool {
    let on = std::env::var_os("PROXYFILTER_NETNS").is_some();
    if !on {
        eprintln!("skipped: run through scripts/netns/route-exits.sh");
    }
    on
}

// ---------------------------------------------------------------- fake proxies

mod socks {
    use std::io::Write;
    use std::net::SocketAddr;
    use std::path::PathBuf;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream, UdpSocket};

    fn log(path: &PathBuf, line: String) {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        writeln!(file, "{line}").unwrap();
    }

    async fn read_target(conn: &mut TcpStream) -> std::io::Result<(u8, String)> {
        let mut head = [0u8; 4];
        conn.read_exact(&mut head).await?;
        let target = match head[3] {
            1 => {
                let mut a = [0u8; 6];
                conn.read_exact(&mut a).await?;
                let port = u16::from_be_bytes([a[4], a[5]]);
                format!("{}.{}.{}.{}:{port}", a[0], a[1], a[2], a[3])
            }
            3 => {
                let len = conn.read_u8().await? as usize;
                let mut a = vec![0u8; len + 2];
                conn.read_exact(&mut a).await?;
                let port = u16::from_be_bytes([a[len], a[len + 1]]);
                format!("{}:{port}", String::from_utf8_lossy(&a[..len]))
            }
            _ => return Err(std::io::Error::other("address type")),
        };
        Ok((head[1], target))
    }

    async fn relay_udp(name: &str, log_path: &PathBuf, mut ctl: TcpStream) -> std::io::Result<()> {
        let relay = UdpSocket::bind("127.0.0.1:0").await?;
        let out = UdpSocket::bind("0.0.0.0:0").await?;
        let port = relay.local_addr()?.port().to_be_bytes();
        ctl.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, port[0], port[1]])
            .await?;
        let (mut buf, mut back, mut eof) = (vec![0u8; 65536], vec![0u8; 65536], [0u8; 1]);
        let mut client = None;
        loop {
            tokio::select! {
                got = relay.recv_from(&mut buf) => {
                    let (n, from) = got?;
                    client = Some(from);
                    let d = &buf[..n];
                    if n < 10 || d[3] != 1 {
                        continue;
                    }
                    let dst = SocketAddr::from(([d[4], d[5], d[6], d[7]], u16::from_be_bytes([d[8], d[9]])));
                    log(log_path, format!("{name} udp {dst}"));
                    out.send_to(&d[10..], dst).await?;
                }
                got = out.recv_from(&mut back) => {
                    let (n, from) = got?;
                    if let (Some(client), SocketAddr::V4(from)) = (client, from) {
                        let mut packet = vec![0, 0, 0, 1];
                        packet.extend_from_slice(&from.ip().octets());
                        packet.extend_from_slice(&from.port().to_be_bytes());
                        packet.extend_from_slice(&back[..n]);
                        relay.send_to(&packet, client).await?;
                    }
                }
                got = ctl.read(&mut eof) => if got? == 0 { return Ok(()) },
            }
        }
    }

    async fn session(name: &str, log_path: &PathBuf, mut conn: TcpStream) -> std::io::Result<()> {
        let mut hello = [0u8; 2];
        conn.read_exact(&mut hello).await?;
        let mut methods = vec![0u8; hello[1] as usize];
        conn.read_exact(&mut methods).await?;
        conn.write_all(&[5, 0]).await?;
        let (command, target) = read_target(&mut conn).await?;
        if command == 3 {
            return relay_udp(name, log_path, conn).await;
        }
        log(log_path, format!("{name} tcp {target}"));
        let mut upstream = TcpStream::connect(&target).await?;
        conn.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
        tokio::io::copy_bidirectional(&mut conn, &mut upstream).await?;
        Ok(())
    }

    /// A minimal SOCKS5 server (no auth, CONNECT and UDP ASSOCIATE) that logs
    /// every target it relays to.
    pub async fn serve(name: &'static str, addr: &str, log_path: PathBuf) {
        let listener = TcpListener::bind(addr).await.unwrap();
        tokio::spawn(async move {
            loop {
                let (conn, _) = listener.accept().await.unwrap();
                let log_path = log_path.clone();
                tokio::spawn(async move { session(name, &log_path, conn).await });
            }
        });
    }
}

/// Entry point of the child process: `route_exits fake_proxies --exact --ignored`
/// with PROXYFILTER_EXIT_PROXIES set. It serves until the parent kills it.
#[test]
#[ignore = "child process of the route-exit tests"]
fn fake_proxies() {
    let Some(log) = std::env::var_os(PROXY_ENV) else {
        return;
    };
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        socks::serve("A", PROXY_A, log.clone().into()).await;
        socks::serve("B", PROXY_B, log.into()).await;
        println!("ready");
        std::future::pending::<()>().await;
    });
}

struct Proxies {
    child: Child,
    log: PathBuf,
}

impl Proxies {
    fn start(dir: &Path) -> Self {
        let log = dir.join("proxy.log");
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["fake_proxies", "--exact", "--ignored", "--nocapture"])
            .env(PROXY_ENV, &log)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        while !line.contains("ready") {
            line.clear();
            assert_ne!(
                std::io::BufRead::read_line(&mut out, &mut line).unwrap(),
                0,
                "fake proxies exited"
            );
        }
        Self { child, log }
    }

    fn remote_log() -> PathBuf {
        std::env::var_os("PROXYFILTER_REMOTE_LOG")
            .expect("set by route-exits.sh")
            .into()
    }

    fn clear(&self) {
        let _ = std::fs::remove_file(&self.log);
        std::fs::write(Self::remote_log(), "").unwrap();
    }

    fn lines(&self) -> Vec<String> {
        [self.log.clone(), Self::remote_log()]
            .iter()
            .flat_map(|log| {
                std::fs::read_to_string(log)
                    .unwrap_or_default()
                    .lines()
                    .map(String::from)
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}

impl Drop for Proxies {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ---------------------------------------------------------------- policy

fn node(id: &str, addr: &str, udp: bool) -> ProxyNode {
    let addr: SocketAddr = addr.parse().unwrap();
    ProxyNode {
        id: id.into(),
        name: id.into(),
        protocol: ProxyProtocol::Socks5,
        host: addr.ip().to_string(),
        port: addr.port(),
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        supports_udp: udp,
        bind_nic_id: None,
        dns: Vec::new(),
        tags: vec![],
        latency_ms: Some(1),
        healthy: true,
    }
}

fn rule(
    id: &str,
    priority: i32,
    processes: &[&str],
    port: &str,
    action: RuleAction,
) -> RoutingRule {
    RoutingRule {
        id: id.into(),
        name: id.into(),
        enabled: true,
        priority,
        processes: processes.iter().map(|p| p.to_string()).collect(),
        domains: vec![],
        cidrs: vec![],
        ports: if port.is_empty() {
            vec![]
        } else {
            vec![port.into()]
        },
        protocol: TransportProtocol::Any,
        action,
        via_nic: None,
        nic_missing_policy: NicMissingPolicy::Block,
        udp_action: None,
        udp_egress: None,
        match_any_host: false,
        group: None,
        tags: vec![],
        hit_count: 0,
    }
}

/// A rule whose UDP side differs from its TCP side.
fn split(port: &str, action: RuleAction, udp: RuleAction) -> RoutingRule {
    RoutingRule {
        udp_action: Some(udp),
        ..rule(&format!("split-{port}"), 50, &[], port, action)
    }
}

/// A forwards TCP only; B also relays UDP; chain C goes through A then B.
/// No rule mentions the proxies' own process.
fn context() -> Arc<EngineContext> {
    let tables = Tables {
        rules: vec![
            rule("block-python3", 100, &["python3*"], "", RuleAction::Block),
            rule(
                "procb-to-B",
                90,
                &["procb"],
                "7006",
                RuleAction::Proxy("B".into()),
            ),
            RoutingRule {
                domains: vec!["*.blocked.test".into()],
                ..rule("site-block", 60, &[], "", RuleAction::Block)
            },
            rule("7001-to-A", 50, &[], "7001", RuleAction::Proxy("A".into())),
            rule("7002-to-B", 50, &[], "7002", RuleAction::Proxy("B".into())),
            rule("7003-block", 50, &[], "7003", RuleAction::Block),
            rule("7004-chain", 50, &[], "7004", RuleAction::Proxy("C".into())),
            rule(
                "7005-nic",
                50,
                &[],
                "7005",
                RuleAction::DirectNic("veth-b".into()),
            ),
            split(
                "7007",
                RuleAction::Proxy("A".into()),
                RuleAction::Proxy("B".into()),
            ),
            split(
                "7008",
                RuleAction::DirectNic("veth-b".into()),
                RuleAction::Direct,
            ),
            split(
                "7009",
                RuleAction::Direct,
                RuleAction::DirectNic("veth-b".into()),
            ),
            RoutingRule {
                via_nic: Some("veth-b".into()),
                udp_egress: Some(UdpEgress::System),
                ..split(
                    "7010",
                    RuleAction::Proxy("R".into()),
                    RuleAction::Proxy("R".into()),
                )
            },
            RoutingRule {
                udp_egress: Some(UdpEgress::Nic("veth-b".into())),
                ..split(
                    "7011",
                    RuleAction::Proxy("R".into()),
                    RuleAction::Proxy("R".into()),
                )
            },
            split(
                "7012",
                RuleAction::Block,
                RuleAction::AdaptiveGroup {
                    candidates: vec!["A".into(), "B".into()],
                    fallback_direct: false,
                    max_latency_ms: 100,
                },
            ),
        ],
        proxies: vec![
            node("A", PROXY_A, false),
            node("B", PROXY_B, true),
            node("R", PROXY_R, true),
        ],
        groups: vec![],
        chains: vec![ProxyChain {
            id: "C".into(),
            name: "C".into(),
            hops: vec!["A".into(), "B".into()],
            notes: String::new(),
            latency_ms: Some(2),
            healthy: true,
        }],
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
        mixed_listen_addr: MIXED.into(),
        tun_name: "pfexit0".into(),
        tun_mtu: 1500,
        tun_ipv6: false,
        port: None,
        stack: Default::default(),
    })
}

// ---------------------------------------------------------------- apps

const PROBE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/exit_probe.py");

fn python() -> PathBuf {
    let path = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|d| d.join("python3"))
        .find(|p| p.is_file())
        .expect("python3 on PATH");
    std::fs::canonicalize(path).unwrap()
}

/// Copies of the interpreter under the names the rules look for.
fn interpreters(dir: &Path) -> [PathBuf; 2] {
    ["allowedpy", "procb"].map(|name| {
        let copy = dir.join(name);
        if !copy.exists() {
            std::fs::copy(python(), &copy).unwrap();
        }
        copy
    })
}

/// Runs the probe; `None` means it could not get through.
fn probe(app: &Path, kind: &str, port: u16, socks: bool) -> Option<String> {
    let mut cmd = Command::new(app);
    cmd.arg(PROBE).args([kind, SERVER, &port.to_string()]);
    if socks {
        let mixed: SocketAddr = MIXED.parse().unwrap();
        cmd.args([mixed.ip().to_string(), mixed.port().to_string()]);
    }
    let out = cmd.stderr(Stdio::null()).output().unwrap();
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Names the exit from what the server saw and what the proxies logged.
fn exit(peer: Option<String>, log: &[String], kind: &str, port: u16) -> String {
    let Some(peer) = peer else {
        return "blocked".into();
    };
    let target = format!("{SERVER}:{port}");
    let via = |name: &str| {
        log.iter()
            .any(|l| l.starts_with(&format!("{name} {kind} ")) && l.ends_with(&target))
    };
    let a_to_b = log.iter().any(|l| l == &format!("A tcp {PROXY_B}"));
    // R names the address the engine reached it from.
    let remote = |nic: &str| {
        log.iter()
            .any(|l| l == &format!("R {kind} {target} from {nic}"))
    };
    match () {
        _ if remote(MAIN_NIC) => "R".into(),
        _ if remote(SECOND_NIC) => "R@nic-b".into(),
        _ if a_to_b && via("B") => "A>B".into(),
        _ if via("A") => "A".into(),
        _ if via("B") => "B".into(),
        _ if peer == SECOND_NIC => "nic-b".into(),
        _ if peer == MAIN_NIC => "direct".into(),
        _ => format!("unknown (peer {peer}, proxies {log:?})"),
    }
}

/// The whole table for one engine. Returns the rows that did not match.
fn check_exits(mode: EngineMode) -> Vec<String> {
    let dir = std::env::temp_dir().join(format!("pf-exits-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let [allowed, procb] = interpreters(&dir);
    let blocked = python();
    let proxies = Proxies::start(&dir);
    let ctx = context();
    let engine = EngineRegistry::with_defaults()
        .try_create(mode)
        .expect("engine registered");
    engine.start(ctx.clone()).expect("engine start");
    // TUN routes and the redirect hooks settle shortly after start.
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(engine.status(), EngineStatus::Running);
    if mode == EngineMode::DirectNic {
        // DirectNIC borrows a redirect engine; it never adds a virtual adapter.
        let tun = std::process::Command::new("ip")
            .args(["-o", "link", "show", "type", "tun"])
            .output()
            .expect("ip link");
        let tun = String::from_utf8_lossy(&tun.stdout);
        assert!(tun.is_empty(), "DirectNIC created an adapter: {tun}");
    }
    let socks = mode == EngineMode::MixedInbound;

    let cases: [(&str, &Path, &str, u16, &str); 28] = [
        ("default rule", &allowed, "tcp", 7, "direct"),
        ("port 7001 to A", &allowed, "tcp", 7001, "A"),
        ("port 7002 to B", &allowed, "tcp", 7002, "B"),
        ("port 7003 blocked", &allowed, "tcp", 7003, "blocked"),
        ("port 7004 chain", &allowed, "tcp", 7004, "A>B"),
        ("port 7005 second NIC", &allowed, "tcp", 7005, "nic-b"),
        ("procb on 7006 to B", &procb, "tcp", 7006, "B"),
        ("other app on 7006", &allowed, "tcp", 7006, "direct"),
        ("python3 blocked", &blocked, "tcp", 7, "blocked"),
        (
            "site by name",
            &allowed,
            "http:www.blocked.test",
            7,
            "blocked",
        ),
        ("another site", &allowed, "http:www.fine.test", 7, "direct"),
        ("UDP default rule", &allowed, "udp", 7, "direct"),
        ("UDP 7002 to B", &allowed, "udp", 7002, "B"),
        ("UDP 7001, A has no UDP", &allowed, "udp", 7001, "blocked"),
        ("UDP 7003 blocked", &allowed, "udp", 7003, "blocked"),
        ("UDP python3 blocked", &blocked, "udp", 7, "blocked"),
        ("split: TCP to A", &allowed, "tcp", 7007, "A"),
        ("split: UDP to B", &allowed, "udp", 7007, "B"),
        ("split: TCP on NIC b", &allowed, "tcp", 7008, "nic-b"),
        ("split: UDP system route", &allowed, "udp", 7008, "direct"),
        ("split: TCP direct", &allowed, "tcp", 7009, "direct"),
        ("split: UDP on NIC b", &allowed, "udp", 7009, "nic-b"),
        ("R: TCP over NIC b", &allowed, "tcp", 7010, "R@nic-b"),
        ("R: UDP system route", &allowed, "udp", 7010, "R"),
        ("R: TCP system route", &allowed, "tcp", 7011, "R"),
        ("R: UDP over NIC b", &allowed, "udp", 7011, "R@nic-b"),
        ("split: TCP blocked", &allowed, "tcp", 7012, "blocked"),
        ("split: UDP group picks B", &allowed, "udp", 7012, "B"),
    ];
    let mut failed = vec![];
    for (label, app, kind, port, expected) in cases {
        proxies.clear();
        let peer = probe(app, kind, port, socks);
        std::thread::sleep(Duration::from_millis(100));
        let got = exit(peer, &proxies.lines(), kind, port);
        let ok = got == expected;
        println!(
            "{} {mode:?} | {label:<26} | expected {expected:<7} | got {got}",
            if ok { "PASS" } else { "FAIL" }
        );
        if !ok {
            failed.push(format!("{label}: expected {expected}, got {got}"));
        }
    }

    // A proxy core that loops back into the engine shows up as a flood of
    // connections; the whole table opens only a few dozen.
    let total = ctx.telemetry.snapshot(0).total_connections;
    if total > 200 {
        failed.push(format!("{total} connections recorded, a loop"));
    }
    engine.stop().unwrap();
    failed
}

fn run(mode: EngineMode) {
    if enabled() {
        let failed = check_exits(mode);
        assert!(failed.is_empty(), "{mode:?}: {failed:#?}");
    }
}

#[test]
#[ignore = "needs the namespaces of scripts/netns/route-exits.sh"]
fn exits_mixed() {
    run(EngineMode::MixedInbound);
}

#[test]
#[ignore = "creates a TUN device; run through scripts/netns/route-exits.sh"]
fn exits_tun() {
    run(EngineMode::Tun);
}

#[test]
#[ignore = "changes the firewall; run through scripts/netns/route-exits.sh"]
fn exits_nft() {
    run(EngineMode::NftRedirect);
}

#[test]
#[ignore = "attaches cgroup hooks; run through scripts/netns/route-exits.sh"]
fn exits_ebpf() {
    run(EngineMode::EbpfRedirect);
}

#[test]
#[ignore = "creates a TUN device; run through scripts/netns/route-exits.sh"]
fn exits_direct_nic() {
    run(EngineMode::DirectNic);
}
