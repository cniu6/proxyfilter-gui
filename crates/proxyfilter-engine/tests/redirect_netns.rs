//! End-to-end checks of the Linux per-app redirect engines. They change the
//! firewall and policy routes, so they only run inside the throwaway network
//! namespaces of `scripts/netns/redirect-test.sh`, which sets PROXYFILTER_NETNS.
#![cfg(target_os = "linux")]

use arc_swap::ArcSwap;
use proxyfilter_core::{
    AdvancedProtectionConfig, ConnectionRecord, DnsAndLeakConfig, EngineMode, NicMissingPolicy,
    RoutingRule, RuleAction, RuleEngine, TelemetryStore, TransportProtocol,
};
use proxyfilter_engine::{EngineContext, EngineRegistry, EngineStatus, LoopGuard};
use std::net::SocketAddr;
use std::process::Command;
use std::sync::Arc;

const V4: &str = "203.0.113.5:7";
const V6: &str = "[fd99::5]:7";

fn enabled() -> bool {
    let on = std::env::var_os("PROXYFILTER_NETNS").is_some();
    if !on {
        eprintln!("skipped: run through scripts/netns/redirect-test.sh");
    }
    on
}

/// The namespaces have IPv6 only when the kernel was built with it.
fn ipv6() -> bool {
    std::env::var("PROXYFILTER_NETNS_V6").is_ok_and(|v| v == "1")
}

fn block_python() -> RoutingRule {
    RoutingRule {
        id: "py".into(),
        name: "block python".into(),
        enabled: true,
        priority: 1,
        processes: vec!["python3*".into()],
        domains: vec![],
        cidrs: vec![],
        ports: vec![],
        protocol: TransportProtocol::Any,
        action: RuleAction::Block,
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

fn context(default: RuleAction) -> Arc<EngineContext> {
    Arc::new(EngineContext {
        rules: Arc::new(RuleEngine::new(vec![block_python()], vec![], default)),
        telemetry: Arc::new(TelemetryStore::new()),
        loop_guard: Arc::new(LoopGuard::new()),
        dns_cfg: Arc::new(ArcSwap::from_pointee(DnsAndLeakConfig::default())),
        protection: Arc::new(ArcSwap::from_pointee(AdvancedProtectionConfig::default())),
        mixed_listen_addr: "127.0.0.1:0".into(),
        tun_name: String::new(),
        tun_mtu: 1500,
        tun_ipv6: false,
        port: None,
        stack: Default::default(),
    })
}

const BLOCKED: &str = "python3";
const ALLOWED: &str = "allowedpy";

/// A copy of the Python interpreter under a name the block rule does not match.
fn allowed_interpreter() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("pf-redirect-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let copy = dir.join(ALLOWED);
    if !copy.exists() {
        let real = std::fs::canonicalize(which(BLOCKED)).unwrap();
        std::fs::copy(real, &copy).unwrap();
    }
    copy
}

fn which(bin: &str) -> std::path::PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|d| d.join(bin))
        .find(|p| p.is_file())
        .expect("python3 on PATH")
}

/// Run the probe as another process; the engine never redirects its own process.
fn probe(interpreter: &std::path::Path, kind: &str, addr: &str) -> bool {
    let target: SocketAddr = addr.parse().unwrap();
    Command::new(interpreter)
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/redirect_probe.py"
        ))
        .args([kind, &target.ip().to_string(), &target.port().to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn record(
    ctx: &EngineContext,
    mode: EngineMode,
    name: &str,
    protocol: TransportProtocol,
) -> Option<ConnectionRecord> {
    ctx.telemetry
        .snapshot(256)
        .recent_connections
        .into_iter()
        .find(|c| c.engine_used == mode && c.protocol == protocol && c.process_name == name)
}

/// Shared scenario for one engine; `installed` reports whether its OS hooks exist.
fn exercise(mode: EngineMode, installed: fn() -> bool) {
    let allowed = allowed_interpreter();
    let blocked = which(BLOCKED);
    let ctx = context(RuleAction::Direct);
    let engine = EngineRegistry::with_defaults()
        .try_create(mode)
        .expect("engine registered");
    engine.start(ctx.clone()).expect("engine start");
    assert_eq!(engine.status(), EngineStatus::Running);
    assert!(installed());

    // An allowed app is relayed and attributed to its own process.
    assert!(probe(&allowed, "tcp", V4), "v4 TCP through the redirect");
    let rec = record(&ctx, mode, ALLOWED, TransportProtocol::Tcp).expect("TCP flow recorded");
    assert_eq!(rec.dst_port, 7);
    assert_eq!(rec.dst_ip, Some("203.0.113.5".parse().unwrap()));
    assert!(probe(&allowed, "udp", V4), "v4 UDP through the redirect");
    assert!(record(&ctx, mode, ALLOWED, TransportProtocol::Udp).is_some());
    if ipv6() {
        assert!(probe(&allowed, "tcp", V6), "v6 TCP through the redirect");
        assert!(probe(&allowed, "udp", V6), "v6 UDP through the redirect");
    }

    // python3 matches the block rule: cut off for TCP and UDP, the other app is not.
    let blocked_before = ctx.telemetry.snapshot(0).blocked_connections;
    assert!(!probe(&blocked, "tcp", V4), "python3 TCP must be blocked");
    assert!(!probe(&blocked, "udp", V4), "python3 UDP must be blocked");
    assert!(ctx.telemetry.snapshot(0).blocked_connections >= blocked_before + 2);
    assert!(probe(&allowed, "tcp", V4), "the other app still passes");

    // A new policy applies to new connections without restarting.
    let block_all = context(RuleAction::Block);
    engine.replace_context(block_all.clone()).unwrap();
    assert!(!probe(&allowed, "tcp", V4), "default block after replace");
    assert!(block_all.telemetry.snapshot(0).blocked_connections >= 1);

    // Stopping removes every hook; traffic flows directly again.
    engine.stop().unwrap();
    assert_eq!(engine.status(), EngineStatus::Stopped);
    assert!(!installed(), "redirect left behind");
    let before = block_all.telemetry.snapshot(0).total_connections;
    assert!(probe(&allowed, "tcp", V4), "direct after stop");
    assert!(probe(&blocked, "udp", V4), "python3 direct after stop");
    assert_eq!(block_all.telemetry.snapshot(0).total_connections, before);
}

fn nft_installed() -> bool {
    let table = Command::new("nft")
        .args(["list", "table", "inet", "proxyfilter"])
        .output()
        .is_ok_and(|o| o.status.success());
    let rule = Command::new("ip")
        .args(["rule", "show", "pref", "1897"])
        .output()
        .is_ok_and(|o| !o.stdout.is_empty());
    assert_eq!(
        table, rule,
        "table and policy rule must come and go together"
    );
    table
}

#[test]
#[ignore = "changes the firewall; run through scripts/netns/redirect-test.sh"]
fn nft_redirect_end_to_end() {
    if enabled() {
        exercise(EngineMode::NftRedirect, nft_installed);
        // A second run on the same host starts cleanly.
        exercise(EngineMode::NftRedirect, nft_installed);
    }
}

/// With the hooks attached, a connected UDP socket is pointed at a loopback slot.
fn ebpf_installed() -> bool {
    let out = Command::new(which(BLOCKED))
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/redirect_probe.py"
        ))
        .args(["sockname", "203.0.113.5", "7"])
        .output()
        .unwrap();
    let hooked = String::from_utf8_lossy(&out.stdout).trim() == "127.0.0.1";
    if ipv6() {
        let route = Command::new("ip")
            .args([
                "-6",
                "route",
                "show",
                "table",
                "local",
                "fd70:6672:6f78::7f00:0/104",
            ])
            .output()
            .is_ok_and(|o| !o.stdout.is_empty());
        assert_eq!(
            hooked, route,
            "hooks and IPv6 slot route must come and go together"
        );
    }
    hooked
}

fn probe_udp_multi(interpreter: &std::path::Path, port: u16, hosts: &[&str]) -> bool {
    Command::new(interpreter)
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/redirect_probe.py"
        ))
        .args(["udp_multi", &port.to_string()])
        .args(hosts)
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[test]
#[ignore = "attaches cgroup hooks; run through scripts/netns/redirect-test.sh"]
fn ebpf_redirect_end_to_end() {
    if enabled() {
        exercise(EngineMode::EbpfRedirect, ebpf_installed);
        exercise(EngineMode::EbpfRedirect, ebpf_installed);
        if ipv6() {
            let allowed = allowed_interpreter();
            let ctx = context(RuleAction::Direct);
            let engine = EngineRegistry::with_defaults()
                .try_create(EngineMode::EbpfRedirect)
                .expect("engine registered");
            engine.start(ctx).expect("engine start");
            let ok = probe_udp_multi(
                &allowed,
                7,
                &[
                    "fd99::5", "fd99::6", "fd99::7", "fd99::8", "fd99::9", "fd99::10",
                ],
            );
            engine.stop().unwrap();
            assert!(!ebpf_installed(), "redirect left behind");
            assert!(
                ok,
                "one unconnected UDPv6 socket must reach >4 distinct IPv6 destinations"
            );
        }
    }
}
