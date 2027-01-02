//! Exercise real listeners, independent policies and rollback using loopback sockets only.
use super::*;
use proxyfilter_core::{ProxyGroup, ProxyNode, ProxyPort, ProxyProtocol};
use std::{
    io::{Read, Write},
    net::TcpStream,
    thread,
};

fn port(id: &str, addr: SocketAddr) -> ProxyPort {
    ProxyPort {
        id: id.into(),
        name: id.into(),
        listen_addr: addr.to_string(),
        enabled: true,
        ..Default::default()
    }
}

fn isolated(ports: Vec<ProxyPort>) -> (TempDir, Arc<UnifiedCore>) {
    let dir = tempfile::tempdir().unwrap();
    let cfg = AppConfig {
        auto_start_listener: false,
        proxy_ports: ports,
        ..Default::default()
    };
    PersistenceStore::new(dir.path()).save_config(&cfg).unwrap();
    let core = UnifiedCore::initialize(
        dir.path().into(),
        EngineRegistry::with_defaults(),
        BootOptions {
            process: false,
            respect_auto_start: true,
        },
        None,
    )
    .unwrap();
    assert_eq!(core.engine_status(), EngineStatus::Stopped);
    (dir, core)
}

fn request(addr: SocketAddr, target: SocketAddr) -> (TcpStream, String) {
    let mut client = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(
        client,
        "CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n"
    )
    .unwrap();
    let mut bytes = Vec::new();
    while !bytes.ends_with(b"\r\n\r\n") && bytes.len() < 2048 {
        let mut b = [0];
        client.read_exact(&mut b).unwrap();
        bytes.push(b[0]);
    }
    (client, String::from_utf8(bytes).unwrap())
}

#[test]
fn independent_ports_hot_reload_cross_loop_rejection_metering_and_shutdown() {
    let a = reserve();
    let b = reserve();
    let sink = reserve();
    let first = a.local_addr().unwrap();
    let second = b.local_addr().unwrap();
    let target = sink.local_addr().unwrap();
    drop((a, b));
    let (_dir, core) = isolated(vec![port("a", first), port("b", second)]);
    assert!(core.port_stats("a").running && core.port_stats("b").running);
    assert!(request(first, second).1.contains("403"));
    assert!(request(second, first).1.contains("403"));
    let (mut client, reply) = request(first, target);
    assert!(reply.contains("200"));
    let (mut peer, _) = sink.accept().unwrap();
    peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    client.write_all(b"test").unwrap();
    let mut up = [0; 4];
    peer.read_exact(&mut up).unwrap();
    assert_eq!(&up, b"test");
    peer.write_all(b"response").unwrap();
    let mut down = [0; 8];
    client.read_exact(&mut down).unwrap();
    for _ in 0..100 {
        if core.port_stats("a").down_bytes == 8 {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let s = core.port_stats("a");
    assert_eq!((s.up_bytes, s.down_bytes, s.active), (4, 8, 1));
    assert_eq!(core.port_stats("b").up_bytes, 0);
    assert_eq!(core.telemetry.snapshot(5).total_up_bytes, 4);
    let mut cfg = core.config.read().clone();
    cfg.default_action = RuleAction::Block;
    cfg.proxy_ports[1].enabled = false;
    core.apply_config(cfg).unwrap();
    assert!(TcpListener::bind(second).is_ok());
    assert!(request(first, target).1.contains("403"));
    assert_eq!(core.port_stats("a").down_bytes, 8);
    core.stop_engine().unwrap();
    assert!(core.port_stats("a").running);
    core.shutdown().unwrap();
    assert!(TcpListener::bind(first).is_ok());
    assert_eq!(core.port_stats("a").active, 0);
}

#[test]
fn failed_staging_or_save_keeps_both_runtime_and_disk() {
    let a = free_addr();
    let (dir, core) = isolated(vec![port("a", a)]);
    let path = dir.path().join("config.toml");
    let before = fs::read(&path).unwrap();
    let occupied = reserve();
    let proposed = free_addr();
    let mut cfg = core.config.read().clone();
    cfg.proxy_ports[0].listen_addr = proposed.to_string();
    cfg.proxy_ports
        .push(port("b", occupied.local_addr().unwrap()));
    assert!(core.apply_config(cfg.clone()).is_err());
    assert_eq!(fs::read(&path).unwrap(), before);
    assert!(TcpListener::bind(a).is_err());
    assert!(TcpListener::bind(proposed).is_ok());
    fs::create_dir(dir.path().join("config.toml.bak")).unwrap();
    cfg.proxy_ports.pop();
    assert!(core.apply_config(cfg).is_err());
    assert_eq!(fs::read(path).unwrap(), before);
    assert!(TcpListener::bind(a).is_err());
    assert!(TcpListener::bind(proposed).is_ok());
}

#[test]
fn pinned_proxy_group_never_uses_a_direct_socket_on_failure() {
    let upstream = reserve();
    let server = upstream.local_addr().unwrap();
    let target = reserve();
    let addr = free_addr();
    let (_dir, core) = isolated(vec![]);
    let mut cfg = core.config.read().clone();
    cfg.proxies.push(ProxyNode {
        ipsec_psk: None,
        id: "n".into(),
        name: "node".into(),
        protocol: ProxyProtocol::Http,
        host: server.ip().to_string(),
        port: server.port(),
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        tls_fragment: false,
        supports_udp: false,
        bind_nic_id: None,
        dns: Vec::new(),
        tags: vec![],
        latency_ms: None,
        healthy: false,
    });
    cfg.proxy_groups.push(ProxyGroup {
        id: "g".into(),
        name: "group".into(),
        members: vec!["n".into()],
        selected_member: Some("n".into()),
        ..Default::default()
    });
    let mut p = port("p", addr);
    p.follow_rules = false;
    p.proxy_id = Some("g".into());
    cfg.proxy_ports.push(p);
    core.apply_config(cfg.clone()).unwrap();
    let dest = target.local_addr().unwrap();
    let task = thread::spawn(move || request(addr, dest));
    upstream.set_nonblocking(true).unwrap();
    let start = Instant::now();
    let mut hop = loop {
        if let Ok((stream, _)) = upstream.accept() {
            break stream;
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(10));
    };
    hop.set_nonblocking(false).unwrap();
    hop.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let mut buf = [0; 512];
    let n = hop.read(&mut buf).unwrap();
    assert!(String::from_utf8_lossy(&buf[..n]).starts_with(&format!("CONNECT {dest}")));
    hop.write_all(b"HTTP/1.1 403 Forbidden\r\n\r\n").unwrap();
    drop(hop);
    assert!(!task.join().unwrap().1.contains("200"));
    target.set_nonblocking(true).unwrap();
    assert!(target.accept().is_err());
    cfg.proxy_groups.clear();
    assert!(core.apply_config(cfg).is_err());
    assert!(core.port_stats("p").running);
}

#[test]
fn occupied_port_does_not_disable_a_healthy_neighbor_and_can_be_recovered() {
    let occupied = reserve();
    let addr = occupied.local_addr().unwrap();
    let good = free_addr();
    let (_dir, core) = isolated(vec![port("occupied", addr), port("good", good)]);
    assert!(!core.port_stats("occupied").running);
    assert!(core.port_stats("good").running);
    assert!(core.diagnostic().unwrap().contains("PF3089"));
    let mut cfg = core.config.read().clone();
    cfg.proxy_ports[0].enabled = false;
    core.apply_config(cfg.clone()).unwrap();
    assert!(core.diagnostic().is_none());
    drop(occupied);
    cfg.proxy_ports[0].enabled = true;
    core.apply_config(cfg).unwrap();
    assert!(core.port_stats("occupied").running);
}

#[test]
fn explicit_direct_port_overrides_default_block_but_never_ignores_a_missing_nic() {
    let target = reserve();
    let dest = target.local_addr().unwrap();
    let addr = free_addr();
    let mut p = port("p", addr);
    p.follow_rules = false;
    let (_dir, core) = isolated(vec![p]);
    let mut cfg = core.config.read().clone();
    cfg.default_action = RuleAction::Block;
    core.apply_config(cfg.clone()).unwrap();
    assert!(request(addr, dest).1.contains("200"));
    drop(target.accept().unwrap());
    cfg.proxy_ports[0].outbound_nic_id = Some("no-such-test-interface".into());
    core.apply_config(cfg).unwrap();
    assert!(!request(addr, dest).1.contains("200"));
    target.set_nonblocking(true).unwrap();
    assert!(target.accept().is_err());
}

#[test]
fn ipv6_loopback_port_can_serve_ipv6_destinations_without_tun() {
    let Ok(sink) = TcpListener::bind("[::1]:0") else {
        return;
    };
    let addr = TcpListener::bind("[::1]:0").unwrap().local_addr().unwrap();
    let (_dir, core) = isolated(vec![port("v6", addr)]);
    assert!(request(addr, sink.local_addr().unwrap()).1.contains("200"));
    core.shutdown().unwrap();
    assert!(TcpListener::bind(addr).is_ok());
}

#[test]
fn headless_health_tracks_want_running_and_independent_ports() {
    let addr = free_addr();
    let occupied = reserve();
    let dir = tempfile::tempdir().unwrap();
    let cfg = AppConfig {
        active_engine: EngineMode::MixedInbound,
        auto_start_listener: false,
        mixed_listen_addr: occupied.local_addr().unwrap().to_string(),
        proxy_ports: vec![port("p", addr)],
        ..Default::default()
    };
    PersistenceStore::new(dir.path()).save_config(&cfg).unwrap();
    let core = UnifiedCore::initialize(
        dir.path().into(),
        EngineRegistry::with_defaults(),
        BootOptions {
            process: false,
            respect_auto_start: true,
        },
        None,
    )
    .unwrap();
    // Main listener intentionally off (even in MixedInbound) with a live port stays healthy.
    assert!(core.port_stats("p").running);
    assert!(core
        .wait_for_exit(Some(Duration::from_millis(1200)))
        .is_ok());
    // Once the main engine is requested to run, its failure must not be masked by live ports.
    assert!(core.start_engine().is_err());
    assert!(core.wait_for_exit(None).is_err());
}

#[test]
fn edited_reused_port_revalidates_missing_nic_binding() {
    let addr = free_addr();
    let (_dir, core) = isolated(vec![port("p", addr)]);
    let cfg_dir = core.config.read().clone();
    assert!(core.port_stats("p").running);
    let mut cfg = cfg_dir;
    cfg.proxy_ports[0].listen_nic_id = Some("no-such-adapter".into());
    // Changing `listen_nic_id` itself is rejected with PortStopFirst.
    assert!(core.apply_config(cfg).is_err());
    // Verify the reuse path invokes `validate_interface` directly via a staged PortBinding.
    let mut bound = port("b", "192.0.2.1:9900".parse().unwrap());
    bound.listen_nic_id = Some("no-such-adapter".into());
    bound.allowed_clients = vec!["192.0.2.8/30".into()];
    let binding = proxyfilter_engine::mixed::PortBinding::staged(&bound, Arc::default()).unwrap();
    assert!(binding.validate_interface().is_err());
}

#[test]
fn one_port_listens_on_every_address_it_names() {
    let a = reserve();
    let sink = reserve();
    let first = a.local_addr().unwrap();
    let target = sink.local_addr().unwrap();
    drop(a);
    let mut multi = port("multi", first);
    multi.more_listen = vec![proxyfilter_core::PortListen {
        addr: "127.0.0.2".parse().unwrap(),
        nic_id: None,
    }];
    let second = SocketAddr::new("127.0.0.2".parse().unwrap(), first.port());
    // Some hosts (macOS) only have 127.0.0.1.
    if std::net::TcpListener::bind(second).is_err() {
        return;
    }
    let (_dir, core) = isolated(vec![multi]);
    assert!(core.port_stats("multi").running);
    for address in [first, second] {
        assert!(request(address, target).1.contains("200"));
        sink.accept().unwrap();
    }
    let mut changed = core.config_snapshot().1;
    changed.proxy_ports[0].more_listen.clear();
    core.apply_config(changed).unwrap();
    assert!(core.port_stats("multi").running);
    assert!(request(first, target).1.contains("200"));
    assert!(TcpStream::connect_timeout(&second, Duration::from_secs(1)).is_err());
}
