//! End-to-end check of the Linux gateway mode: another device's connections are
//! relayed by the rules. It changes the firewall and policy routes, so it only
//! runs in the throwaway namespaces of `scripts/netns/gateway-test.sh`.
#![cfg(target_os = "linux")]

use arc_swap::ArcSwap;
use proxyfilter_core::{
    AdvancedProtectionConfig, ConnectionRecord, DefaultRulePolicy, DnsAndLeakConfig, EngineMode,
    ProxyNode, ProxyProtocol, RoutingRule, RuleAction, RuleEngine, Tables, TelemetryStore,
    TransportProtocol,
};
use proxyfilter_engine::{EngineContext, EngineRegistry, EngineStatus, LoopGuard};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::process::Command;
use std::sync::Arc;

const SERVER: &str = "203.0.113.5:7";
const SERVER6: &str = "[fd99::5]:7";
/// Only the fake proxy answers for this range.
const PROXIED: &str = "198.51.100.9:7";

/// A SOCKS5 proxy that echoes, whatever it is asked to reach.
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
    conn.read_exact(&mut [0u8; 6])?;
    conn.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])?;
    let mut data = [0u8; 64];
    loop {
        let n = conn.read(&mut data)?;
        if n == 0 {
            return Ok(());
        }
        conn.write_all(&data[..n])?;
    }
}

fn rule(id: &str, action: RuleAction) -> RoutingRule {
    RoutingRule {
        id: id.into(),
        name: id.into(),
        enabled: true,
        priority: 1,
        processes: vec![],
        domains: vec![],
        cidrs: vec![],
        ports: vec![],
        protocol: TransportProtocol::Any,
        action,
        via_nic: None,
        nic_missing_policy: Default::default(),
        udp_action: None,
        udp_egress: None,
        match_any_host: false,
        group: None,
        tags: vec![],
        hit_count: 0,
    }
}

fn context(default: RuleAction, proxy_port: u16) -> Arc<EngineContext> {
    let mut by_network = rule("proxied-range", RuleAction::Proxy("p".into()));
    by_network.cidrs = vec!["198.51.100.0/24".into()];
    // A rule can name a device by its address.
    let mut by_device = rule("block-device", RuleAction::Block);
    by_device.processes = vec!["192.168.77.3".into()];
    let tables = Tables {
        rules: vec![by_device, by_network],
        proxies: vec![ProxyNode {
            ipsec_psk: None,
            id: "p".into(),
            name: "p".into(),
            protocol: ProxyProtocol::Socks5,
            host: Ipv4Addr::LOCALHOST.to_string(),
            port: proxy_port,
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            tls_fragment: false,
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
            default,
            DefaultRulePolicy::default(),
        )),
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

/// Echo from the device namespace, optionally from one of its addresses.
fn device(kind: &str, addr: &str, source: Option<&str>) -> bool {
    let namespace = std::env::var("PROXYFILTER_GATEWAY_DEVICE").unwrap();
    let mut command = Command::new("nsenter");
    command.arg(format!("--net={namespace}"));
    probe(command, kind, addr, source)
}

/// The same from the gateway itself.
fn here(kind: &str, addr: &str) -> bool {
    probe(Command::new("env"), kind, addr, None)
}

fn probe(mut command: Command, kind: &str, addr: &str, source: Option<&str>) -> bool {
    let target: SocketAddr = addr.parse().unwrap();
    command
        .arg("python3")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/redirect_probe.py"
        ))
        .args([kind, &target.ip().to_string(), &target.port().to_string()])
        .args(source)
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn record(
    ctx: &EngineContext,
    device: &str,
    protocol: TransportProtocol,
) -> Option<ConnectionRecord> {
    ctx.telemetry
        .snapshot(256)
        .recent_connections
        .into_iter()
        .find(|c| {
            c.engine_used == EngineMode::Gateway
                && c.protocol == protocol
                && c.process_name == device
        })
}

fn installed() -> bool {
    let table = Command::new("nft")
        .args(["list", "table", "inet", "proxyfilter_gw"])
        .output()
        .is_ok_and(|o| o.status.success());
    let rule = Command::new("ip")
        .args(["rule", "show", "pref", "1896"])
        .output()
        .is_ok_and(|o| !o.stdout.is_empty());
    assert_eq!(table, rule, "table and policy rule come and go together");
    table
}

fn exercise(proxy_port: u16) {
    let v6 = std::env::var("PROXYFILTER_NETNS_V6").is_ok_and(|v| v == "1");
    let engine = EngineRegistry::with_defaults()
        .try_create(EngineMode::Gateway)
        .unwrap();
    assert!(!installed());
    assert!(
        !device("tcp", SERVER, None),
        "nothing forwards without the mode"
    );

    let ctx = context(RuleAction::Direct, proxy_port);
    engine.start(Arc::clone(&ctx)).expect("engine start");
    assert_eq!(engine.status(), EngineStatus::Running);
    assert!(installed());

    assert!(device("tcp", SERVER, None), "TCP from the device");
    let rec = record(&ctx, "192.168.77.2", TransportProtocol::Tcp).expect("TCP recorded");
    assert_eq!(
        (rec.dst_ip, rec.dst_port),
        (Some("203.0.113.5".parse().unwrap()), 7)
    );
    assert!(device("udp", SERVER, None), "UDP from the device");
    assert!(record(&ctx, "192.168.77.2", TransportProtocol::Udp).is_some());
    assert!(device("tcp", PROXIED, None), "a proxy rule applies");
    if v6 {
        assert!(device("tcp", SERVER6, None), "IPv6 TCP from the device");
        assert!(device("udp", SERVER6, None), "IPv6 UDP from the device");
    }
    assert!(
        !device("tcp", SERVER, Some("192.168.77.3")),
        "that device is blocked"
    );
    assert!(!device("udp", SERVER, Some("192.168.77.3")));

    // Neither the gateway's own traffic nor traffic for the gateway is taken.
    let total = ctx.telemetry.snapshot(0).total_connections;
    assert!(here("tcp", SERVER), "the gateway itself goes direct");
    assert!(here("udp", SERVER));
    assert!(!device("tcp", "192.168.77.1:9999", None));
    assert_eq!(ctx.telemetry.snapshot(0).total_connections, total);

    let block_all = context(RuleAction::Block, proxy_port);
    engine.replace_context(Arc::clone(&block_all)).unwrap();
    assert!(!device("tcp", SERVER, None), "default block after replace");

    engine.stop().unwrap();
    assert!(!installed(), "rules left behind");
    assert!(
        !device("tcp", SERVER, None),
        "nothing is relayed after stop"
    );
}

/// What a killed instance leaves: rules that point at ports nobody serves.
fn leave_behind() {
    let run = |bin: &str, args: &str| {
        assert!(Command::new(bin)
            .args(args.split_whitespace())
            .status()
            .unwrap()
            .success());
    };
    run("nft", "add table inet proxyfilter_gw");
    run(
        "nft",
        "add chain inet proxyfilter_gw prerouting { type filter hook prerouting priority -150 ; }",
    );
    run(
        "nft",
        "add rule inet proxyfilter_gw prerouting meta nfproto ipv4 meta l4proto tcp tproxy ip to 127.0.0.1:1 meta mark set 0x1896",
    );
    run("ip", "-4 route add local default dev lo table 1896");
    run("ip", "-4 rule add pref 1896 fwmark 0x1896 lookup 1896");
}

#[test]
#[ignore = "changes the firewall; run through scripts/netns/gateway-test.sh"]
fn gateway_end_to_end() {
    if std::env::var_os("PROXYFILTER_GATEWAY_DEVICE").is_none() {
        eprintln!("skipped: run through scripts/netns/gateway-test.sh");
        return;
    }
    let proxy_port = proxy();
    exercise(proxy_port);
    // A second start on the same host, after a run that did not stop cleanly.
    leave_behind();
    exercise_after_leftovers(proxy_port);
}

fn exercise_after_leftovers(proxy_port: u16) {
    let engine = EngineRegistry::with_defaults()
        .try_create(EngineMode::Gateway)
        .unwrap();
    engine
        .start(context(RuleAction::Direct, proxy_port))
        .expect("leftovers are reclaimed");
    assert!(device("tcp", SERVER, None));
    engine.stop().unwrap();
    assert!(!installed());
}
