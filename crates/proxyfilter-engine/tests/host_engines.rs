//! The Windows and macOS engines on a real machine: real drivers, real apps
//! (copies of this test under other names) and two fake SOCKS5 proxies that
//! answer with the target they were asked for.
//!
//! They install drivers, routes and firewall filters on the host itself, so
//! they run only on a throwaway CI machine that sets PROXYFILTER_HOST_ENGINES.
#![cfg(any(windows, target_os = "macos"))]

use arc_swap::ArcSwap;
use proxyfilter_core::{
    AdvancedProtectionConfig, DnsAndLeakConfig, EngineMode, NicMissingPolicy, ProxyNode,
    ProxyProtocol, RoutingRule, RuleAction, RuleEngine, TelemetryStore, TransportProtocol,
};
use proxyfilter_engine::{EngineContext, EngineRegistry, EngineStatus, LoopGuard};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

const PROXY_A: &str = "127.0.0.1:18001";
const PROXY_B: &str = "127.0.0.1:18002";
/// Documentation address: nothing answers there except through a proxy.
const NOWHERE: &str = "192.0.2.5";
/// A public HTTP server, for what leaves directly.
const PUBLIC: &str = "1.1.1.1:80";
const PROBE_ENV: &str = "PROXYFILTER_HOST_PROBE";
/// A client's first two QUIC packets, 1200 bytes each, for the site quic.test.
const QUIC_INITIAL: &[u8] = include_bytes!("data/quic_initial.bin");

fn enabled() -> bool {
    let on = std::env::var_os("PROXYFILTER_HOST_ENGINES").is_some();
    if !on {
        eprintln!("skipped: only on a CI machine that sets PROXYFILTER_HOST_ENGINES");
    }
    on
}

// ---------------------------------------------------------------- fake proxies

/// `address:port` as sent in a SOCKS5 request or UDP header, and its length.
fn target(bytes: &[u8]) -> (String, usize) {
    let (host, used) = match bytes[0] {
        1 => (
            format!("{}.{}.{}.{}", bytes[1], bytes[2], bytes[3], bytes[4]),
            5,
        ),
        3 => {
            let end = 2 + bytes[1] as usize;
            (String::from_utf8_lossy(&bytes[2..end]).into_owned(), end)
        }
        other => panic!("address type {other}"),
    };
    let port = u16::from_be_bytes([bytes[used], bytes[used + 1]]);
    (format!("{host}:{port}"), used + 2)
}

fn session(name: &str, mut conn: TcpStream) -> std::io::Result<()> {
    let mut hello = [0u8; 2];
    conn.read_exact(&mut hello)?;
    conn.read_exact(&mut vec![0u8; hello[1] as usize])?;
    conn.write_all(&[5, 0])?;
    let mut request = [0u8; 600];
    let got = conn.read(&mut request)?;
    let (wanted, _) = target(&request[3..got]);
    if request[1] == 3 {
        let relay = UdpSocket::bind("127.0.0.1:0")?;
        relay.set_read_timeout(Some(Duration::from_secs(20)))?;
        let port = relay.local_addr()?.port().to_be_bytes();
        conn.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, port[0], port[1]])?;
        let mut buf = [0u8; 2048];
        while let Ok((got, from)) = relay.recv_from(&mut buf) {
            let (wanted, header) = target(&buf[3..got]);
            let mut answer = buf[..3 + header].to_vec();
            answer.extend_from_slice(format!("{name} {wanted}").as_bytes());
            relay.send_to(&answer, from)?;
        }
        return Ok(());
    }
    conn.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])?;
    conn.write_all(format!("{name} {wanted}\n").as_bytes())?;
    // Drain the request, or closing would reset the answer away.
    let _ = conn.shutdown(std::net::Shutdown::Write);
    let _ = std::io::copy(&mut conn, &mut std::io::sink());
    Ok(())
}

fn serve(name: &'static str, addr: &str) {
    let listener = TcpListener::bind(addr).unwrap();
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let _ = conn.set_read_timeout(Some(Duration::from_secs(20)));
                session(name, conn)
            });
        }
    });
}

// ---------------------------------------------------------------- apps

/// Entry point of the probe processes; does nothing in a normal test run.
#[test]
fn probe_process() {
    let Ok(job) = std::env::var(PROBE_ENV) else {
        return;
    };
    if job == "proxies" {
        serve("A", PROXY_A);
        serve("B", PROXY_B);
        println!("ready");
        std::thread::sleep(Duration::from_secs(600));
        return;
    }
    if job == "wait" {
        std::thread::sleep(Duration::from_secs(3));
        println!("answer=seen");
        return;
    }
    let mut parts = job.split('|');
    let (kind, dst) = (parts.next().unwrap(), parts.next().unwrap());
    let answer = match kind {
        "udp" | "quic" => ask_udp(dst, kind == "quic"),
        _ => ask_tcp(dst, parts.next().unwrap_or("nowhere.test")),
    };
    match answer {
        Ok(text) => println!("answer={}", text.lines().next().unwrap_or_default()),
        Err(error) => println!("answer=blocked ({:?})", error.kind()),
    }
}

fn ask_tcp(dst: &str, host: &str) -> std::io::Result<String> {
    let wait = Duration::from_secs(6);
    let mut conn = TcpStream::connect_timeout(&dst.parse().unwrap(), wait)?;
    conn.set_read_timeout(Some(wait))?;
    write!(
        conn,
        "HEAD / HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
    )?;
    let mut buf = [0u8; 256];
    match conn.read(&mut buf)? {
        0 => Err(std::io::ErrorKind::UnexpectedEof.into()),
        got => Ok(String::from_utf8_lossy(&buf[..got]).into_owned()),
    }
}

fn ask_udp(dst: &str, quic: bool) -> std::io::Result<String> {
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    socket.set_read_timeout(Some(Duration::from_secs(3)))?;
    let mut buf = [0u8; 2048];
    for _ in 0..2 {
        let packets = if quic { QUIC_INITIAL } else { b"ping" };
        for packet in packets.chunks(1200) {
            socket.send_to(packet, dst)?;
        }
        if let Ok((got, _)) = socket.recv_from(&mut buf) {
            return Ok(String::from_utf8_lossy(&buf[..got]).into_owned());
        }
    }
    Err(std::io::ErrorKind::TimedOut.into())
}

/// The fake proxies in a process of their own: no rule names it, so the
/// engines must notice by themselves that it is a proxy core.
struct Proxies(Child);

impl Proxies {
    fn start(apps: &Apps) -> Self {
        let mut child = probe(&apps.path("pfcore"), "proxies").spawn().unwrap();
        let out = child.stdout.take().unwrap();
        assert!(BufReader::new(out)
            .lines()
            .any(|line| line.unwrap().contains("ready")));
        Self(child)
    }
}

impl Drop for Proxies {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Apps(tempfile::TempDir);

impl Apps {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        // The probes run as an ordinary user and must be able to start from here.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let open = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(dir.path(), open).unwrap();
        }
        Self(dir)
    }

    /// Where [`Self::path`] puts a program, without putting it there.
    fn place(&self, name: &str) -> PathBuf {
        self.0
            .path()
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
    }

    /// This test executable under the name of another program.
    fn path(&self, name: &str) -> PathBuf {
        let path = self.place(name);
        if !path.exists() {
            std::fs::copy(std::env::current_exe().unwrap(), &path).unwrap();
        }
        path
    }
}

fn probe(app: &Path, job: &str) -> Command {
    let mut command = Command::new(app);
    command
        .args(["probe_process", "--exact", "--nocapture"])
        .env(PROBE_ENV, job)
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // pf leaves root's own connections alone, as the engine page says.
    #[cfg(unix)]
    if let Some(uid) = std::env::var("SUDO_UID")
        .ok()
        .and_then(|id| id.parse().ok())
    {
        use std::os::unix::process::CommandExt;
        command.uid(uid);
    }
    command
}

/// One line telling where the request went: "A target", "B target", "direct"
/// or "blocked".
fn ask(app: &Path, job: &str) -> String {
    let out = probe(app, job).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let answer = text
        .split_once("answer=")
        .map_or("no answer", |(_, rest)| rest.lines().next().unwrap_or(""));
    match answer.trim() {
        a if a.starts_with("HTTP/") => "direct".into(),
        a if a.starts_with("blocked") => "blocked".into(),
        a => a.into(),
    }
}

// ---------------------------------------------------------------- policy

fn node(id: &str, addr: &str) -> ProxyNode {
    let addr: SocketAddr = addr.parse().unwrap();
    ProxyNode {
        ipsec_psk: None,
        id: id.into(),
        name: id.into(),
        protocol: ProxyProtocol::Socks5,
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
        latency_ms: Some(1),
        healthy: true,
    }
}

fn rule(id: &str, app: &str, site: &str, port: &str, action: RuleAction) -> RoutingRule {
    let list = |text: &str| -> Vec<String> {
        if text.is_empty() {
            vec![]
        } else {
            vec![text.into()]
        }
    };
    RoutingRule {
        id: id.into(),
        name: id.into(),
        enabled: true,
        priority: 1,
        processes: list(app),
        domains: list(site),
        cidrs: vec![],
        ports: list(port),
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

fn context(rules: Vec<RoutingRule>, default: RuleAction) -> Arc<EngineContext> {
    let proxies = vec![node("A", PROXY_A), node("B", PROXY_B)];
    Arc::new(EngineContext {
        rules: Arc::new(RuleEngine::new(rules, proxies, default)),
        telemetry: Arc::new(TelemetryStore::new()),
        loop_guard: Arc::new(LoopGuard::new()),
        dns_cfg: Arc::new(ArcSwap::from_pointee(DnsAndLeakConfig::default())),
        protection: Arc::new(ArcSwap::from_pointee(AdvancedProtectionConfig::default())),
        mixed_listen_addr: "127.0.0.1:0".into(),
        tun_name: "pf-ci".into(),
        tun_mtu: 1500,
        tun_ipv6: false,
        port: None,
        stack: Default::default(),
    })
}

type Case = (&'static str, &'static str, String, String);

/// Starts the engine, asks every question and returns the wrong answers.
fn wrong_answers(mode: EngineMode, ctx: Arc<EngineContext>, cases: &[Case]) -> Vec<String> {
    wrong_answers_of(&Apps::new(), mode, ctx, cases)
}

fn wrong_answers_of(
    apps: &Apps,
    mode: EngineMode,
    ctx: Arc<EngineContext>,
    cases: &[Case],
) -> Vec<String> {
    let _proxies = Proxies::start(apps);
    let engine = EngineRegistry::with_defaults()
        .try_create(mode)
        .expect("engine registered");
    if let Err(error) = engine.start(ctx) {
        panic!("{mode:?} does not start: {error:#}");
    }
    assert_eq!(engine.status(), EngineStatus::Running);
    std::thread::sleep(Duration::from_secs(2));
    let mut wrong = vec![];
    for (label, app, job, expected) in cases {
        let got = ask(&apps.path(app), job);
        let ok = got == *expected;
        let verdict = if ok { "PASS" } else { "FAIL" };
        println!("{verdict} {mode:?} | {label} | expected {expected} | got {got}");
        if !ok {
            wrong.push(format!("{label}: expected {expected}, got {got}"));
        }
    }
    engine.stop().unwrap();
    // The machine is as it was: the app that was blocked gets through again.
    let after = ask(&apps.path("pfother"), &format!("http|{PUBLIC}"));
    if after != "direct" {
        wrong.push(format!("after stop: {after}"));
    }
    wrong
}

fn case(label: &'static str, app: &'static str, job: String, expected: impl Into<String>) -> Case {
    (label, app, job, expected.into())
}

/// Engines that carry the traffic: apps, ports, names, TCP and UDP.
fn check_routing(mode: EngineMode) {
    if !enabled() {
        return;
    }
    let to = |id: &str| RuleAction::Proxy(id.into());
    let ctx = context(
        vec![
            rule("app", "pfother*", "", "", RuleAction::Block),
            rule("site", "", "named.test", "", to("B")),
            rule("quic", "", "quic.test", "", to("B")),
            rule("site-block", "", "blocked.test", "", RuleAction::Block),
            rule("7001", "", "", "7001", to("A")),
            rule("7002", "", "", "7002", to("B")),
            rule("7003", "", "", "7003", RuleAction::Block),
        ],
        RuleAction::Direct,
    );
    let at = |port: u16| format!("{NOWHERE}:{port}");
    let mut cases = vec![
        case("default rule", "pfapp", format!("http|{PUBLIC}"), "direct"),
        case(
            "blocked app",
            "pfother",
            format!("http|{PUBLIC}"),
            "blocked",
        ),
        case(
            "port to A",
            "pfapp",
            format!("http|{}", at(7001)),
            format!("A {}", at(7001)),
        ),
        case(
            "port to B",
            "pfapp",
            format!("http|{}", at(7002)),
            format!("B {}", at(7002)),
        ),
        case(
            "blocked port",
            "pfapp",
            format!("http|{}", at(7003)),
            "blocked",
        ),
        case(
            "site to B",
            "pfapp",
            format!("http|{}|named.test", at(80)),
            "B named.test:80",
        ),
        case(
            "blocked site",
            "pfapp",
            format!("http|{PUBLIC}|blocked.test"),
            "blocked",
        ),
        case(
            "UDP to B",
            "pfapp",
            format!("udp|{}", at(7002)),
            format!("B {}", at(7002)),
        ),
        case(
            "blocked UDP",
            "pfapp",
            format!("udp|{}", at(7003)),
            "blocked",
        ),
        case(
            "QUIC site to B",
            "pfapp",
            format!("quic|{}", at(443)),
            "B quic.test:443",
        ),
    ];
    if mode == EngineMode::PfRedirect {
        // pf redirects TCP only.
        cases.retain(|(_, _, job, _)| job.starts_with("http"));
    }
    let wrong = wrong_answers(mode, ctx, &cases);
    assert!(wrong.is_empty(), "{mode:?}: {wrong:#?}");
}

#[test]
#[ignore = "changes this machine's routes"]
fn tun() {
    check_routing(EngineMode::Tun);
}

/// Another program's tunnel (Clash and friends) holds 198.18.0.1 on its own
/// adapter. Ours must still carry every connection beside it.
#[cfg(windows)]
#[test]
#[ignore = "changes this machine's network"]
fn tun_beside_another_tunnel_on_the_usual_address() {
    if !enabled() {
        return;
    }
    let _taken = TakenAddress::add();
    check_routing(EngineMode::Tun);
}

/// 198.18.0.1 on the loopback adapter until dropped.
#[cfg(windows)]
struct TakenAddress;

#[cfg(windows)]
impl TakenAddress {
    fn netsh(args: &[&str]) -> bool {
        Command::new("netsh")
            .args(["interface", "ipv4"])
            .args(args)
            .status()
            .is_ok_and(|status| status.success())
    }

    fn add() -> Self {
        assert!(Self::netsh(&[
            "add",
            "address",
            "name=Loopback Pseudo-Interface 1",
            "address=198.18.0.1",
            "mask=255.255.255.252",
            "store=active",
        ]));
        Self
    }
}

#[cfg(windows)]
impl Drop for TakenAddress {
    fn drop(&mut self) {
        Self::netsh(&[
            "delete",
            "address",
            "name=Loopback Pseudo-Interface 1",
            "address=198.18.0.1",
        ]);
    }
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "changes this machine's packet filter"]
fn pf() {
    check_routing(EngineMode::PfRedirect);
}

#[cfg(windows)]
#[test]
#[ignore = "installs the WinDivert driver"]
fn windivert() {
    check_routing(EngineMode::WinDivert);
}

/// On a machine without the driver, the engine runs the installer the packages
/// carry, routes through it, and removing it takes out what it installed.
#[cfg(windows)]
#[test]
#[ignore = "installs the WinpkFilter driver"]
fn ndis() {
    if !enabled() {
        return;
    }
    check_routing(EngineMode::NdisFilter);
    assert!(proxyfilter_engine::remove_bundled_driver().unwrap());
    // Nothing of ours is left to remove.
    assert!(!proxyfilter_engine::remove_bundled_driver().unwrap());
}

/// The firewall mode only permits and blocks; rules naming nothing but a
/// program must work, for a program already running or started later.
#[cfg(windows)]
#[test]
#[ignore = "adds firewall filters to this machine"]
fn wfp_blocks_a_program_by_name() {
    if !enabled() {
        return;
    }
    let ctx = context(
        vec![rule("app", "pfother.exe", "", "", RuleAction::Block)],
        RuleAction::Direct,
    );
    let wrong = wrong_answers(
        EngineMode::WfpFirewall,
        ctx,
        &[
            case("other app", "pfapp", format!("http|{PUBLIC}"), "direct"),
            // The first start of a program is seen within a second or so.
            case("first start", "pfother", "wait".into(), "seen"),
            case(
                "blocked app",
                "pfother",
                format!("http|{PUBLIC}"),
                "blocked",
            ),
        ],
    );
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A rule with a full path also holds for a program that is installed only
/// after the engine has started.
#[cfg(windows)]
#[test]
#[ignore = "adds firewall filters to this machine"]
fn wfp_blocks_a_program_installed_later() {
    if !enabled() {
        return;
    }
    let apps = Apps::new();
    let path = apps.place("pflater");
    assert!(!path.exists());
    let ctx = context(
        vec![rule(
            "app",
            path.to_str().unwrap(),
            "",
            "",
            RuleAction::Block,
        )],
        RuleAction::Direct,
    );
    let wrong = wrong_answers_of(
        &apps,
        EngineMode::WfpFirewall,
        ctx,
        &[
            case("other app", "pfapp", format!("http|{PUBLIC}"), "direct"),
            case("just installed", "pflater", "wait".into(), "seen"),
            case(
                "blocked app",
                "pflater",
                format!("http|{PUBLIC}"),
                "blocked",
            ),
        ],
    );
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Default "Block" with one program allowed.
#[cfg(windows)]
#[test]
#[ignore = "adds firewall filters to this machine"]
fn wfp_default_block_lets_an_allowed_program_out() {
    if !enabled() {
        return;
    }
    let ctx = context(
        vec![rule("app", "pfapp.exe", "", "", RuleAction::Direct)],
        RuleAction::Block,
    );
    let wrong = wrong_answers(
        EngineMode::WfpFirewall,
        ctx,
        &[
            case("first start", "pfapp", "wait".into(), "seen"),
            case("allowed app", "pfapp", format!("http|{PUBLIC}"), "direct"),
            case(
                "everything else",
                "pfthird",
                format!("http|{PUBLIC}"),
                "blocked",
            ),
        ],
    );
    assert!(wrong.is_empty(), "{wrong:#?}");
}
