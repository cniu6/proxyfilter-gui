//! Nodes and chains timed through themselves against the test address. The
//! fake proxy answers for the site too, so nothing leaves loopback.
use super::*;
use proxyfilter_core::{
    AppConfig, FlowQuery, ProxyChain, ProxyGroup, ProxyGroupStrategy, ProxyNode, ProxyProtocol,
    TransportProtocol,
};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const URL: &str = "http://latency.invalid/ping";

/// A SOCKS5 server that accepts `handshakes` successive CONNECT requests on one
/// connection (one per chain hop), records their targets, then answers HTTP.
/// With `refuse` set the CONNECT reply reports a failure.
struct FakeProxy {
    addr: SocketAddr,
    targets: Arc<Mutex<Vec<String>>>,
}

fn fake_proxy(handshakes: usize, refuse: bool) -> FakeProxy {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let targets = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&targets);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let seen = Arc::clone(&seen);
            std::thread::spawn(move || {
                let _ = serve(&mut stream, handshakes, refuse, &seen);
            });
        }
    });
    FakeProxy { addr, targets }
}

fn serve(
    stream: &mut std::net::TcpStream,
    handshakes: usize,
    refuse: bool,
    seen: &Mutex<Vec<String>>,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let read = |len: usize, stream: &mut std::net::TcpStream| {
        let mut bytes = vec![0; len];
        stream.read_exact(&mut bytes).map(|()| bytes)
    };
    for _ in 0..handshakes {
        let greeting = read(2, stream)?;
        read(greeting[1] as usize, stream)?;
        stream.write_all(&[5, 0])?;
        let head = read(4, stream)?;
        let host = match head[3] {
            1 => {
                std::net::Ipv4Addr::from(<[u8; 4]>::try_from(read(4, stream)?).unwrap()).to_string()
            }
            3 => {
                let len = read(1, stream)?[0] as usize;
                String::from_utf8_lossy(&read(len, stream)?).into_owned()
            }
            _ => return Ok(()),
        };
        let port = read(2, stream)?;
        let port = u16::from_be_bytes([port[0], port[1]]);
        seen.lock().unwrap().push(format!("{host}:{port}"));
        stream.write_all(&[5, u8::from(refuse), 0, 1, 0, 0, 0, 0, 0, 0])?;
        if refuse {
            return Ok(());
        }
    }
    loop {
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            request.extend(read(1, stream)?);
        }
        stream.write_all(b"HTTP/1.1 204 No Content\r\n\r\n")?;
    }
}

fn node(id: &str, addr: SocketAddr) -> ProxyNode {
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
        supports_udp: false,
        bind_nic_id: None,
        dns: Vec::new(),
        tags: vec![],
        latency_ms: None,
        healthy: false,
    }
}

fn apply(core: &UnifiedCore, edit: impl FnOnce(&mut AppConfig)) {
    let mut cfg = core.config.read().clone();
    cfg.latency_test_url = Some(URL.into());
    edit(&mut cfg);
    core.apply_config(cfg).unwrap();
}

fn probe(core: &UnifiedCore, id: &str) -> String {
    let task = core.launch_probe(id).unwrap();
    core.runtime().block_on(async {
        tokio::time::timeout(Duration::from_secs(20), task)
            .await
            .unwrap()
            .unwrap();
    });
    core.probe_status(id).unwrap()
}

fn route(core: &UnifiedCore) -> RuleAction {
    core.rule_engine
        .preview(&FlowQuery {
            process_name: "local-test",
            process_path: "",
            dst_domain: Some("example.invalid"),
            dst_ip: None,
            dst_port: 443,
            protocol: TransportProtocol::Tcp,
        })
        .action
}

#[test]
fn a_node_is_timed_by_requesting_the_test_address_through_it() {
    let (_dir, core, _) = fixture();
    let proxy = fake_proxy(1, false);
    apply(&core, |cfg| cfg.proxies.push(node("a", proxy.addr)));

    let status = probe(&core, "a");
    assert!(status.starts_with("延迟 "), "{status}");
    // The name is resolved by the proxy, never locally.
    assert_eq!(*proxy.targets.lock().unwrap(), ["latency.invalid:80"]);
    let observed = core.rule_engine.lookup_proxy("a").unwrap();
    assert!(observed.healthy && observed.latency_ms.is_some());
    assert_eq!(core.node_server_ip("a"), Some(proxy.addr.ip()));

    // Another test address makes the old number meaningless.
    apply(&core, |cfg| {
        cfg.latency_test_url = Some("http://other.invalid".into());
    });
    assert!(core.probe_status("a").is_none());
    assert_eq!(core.config.read().proxies[0].latency_ms, None);
}

#[test]
fn a_failed_request_through_a_live_node_never_allows_direct_fallback() {
    let (_dir, core, _) = fixture();
    let proxy = fake_proxy(1, true);
    apply(&core, |cfg| {
        cfg.proxies.push(node("a", proxy.addr));
        cfg.proxy_groups = vec![ProxyGroup {
            id: "g".into(),
            name: "g".into(),
            strategy: ProxyGroupStrategy::Failover,
            members: vec!["a".into()],
            fallback_direct: true,
            ..ProxyGroup::default()
        }];
        cfg.default_action = RuleAction::Proxy("g".into());
    });

    let status = probe(&core, "a");
    assert_eq!(status, "握手失败");
    let observed = core.rule_engine.lookup_proxy("a").unwrap();
    assert!(!observed.healthy);
    assert_eq!(observed.latency_ms, None);
    // A mistyped or unreachable test address must not leak traffic.
    assert_eq!(route(&core), RuleAction::Proxy("a".into()));
}

#[test]
fn a_chain_is_timed_through_every_hop() {
    let (_dir, core, _) = fixture();
    // The fake answers both handshakes: the front hop's and the exit's.
    let front = fake_proxy(2, false);
    apply(&core, |cfg| {
        cfg.proxies.push(node("front", front.addr));
        let mut exit = node("exit", front.addr);
        exit.host = "exit.invalid".into();
        exit.port = 1080;
        cfg.proxies.push(exit);
        cfg.proxy_chains = vec![ProxyChain {
            id: "c".into(),
            name: "c".into(),
            hops: vec!["front".into(), "exit".into()],
            notes: String::new(),
            latency_ms: None,
            healthy: false,
        }];
    });

    let status = probe(&core, "c");
    assert!(status.starts_with("延迟 "), "{status}");
    assert_eq!(
        *front.targets.lock().unwrap(),
        ["exit.invalid:1080", "latency.invalid:80"]
    );
    assert!(core.config.read().proxy_chains[0].healthy);
}

#[test]
fn direct_rule_and_chain_latency_probes_do_not_bump_rule_version() {
    let (_dir, core, _) = fixture();
    let single = fake_proxy(1, false);
    let front = fake_proxy(2, false);
    apply(&core, |cfg| {
        cfg.proxies.push(node("solo", single.addr));
        cfg.proxies.push(node("front", front.addr));
        let mut exit = node("exit", front.addr);
        exit.host = "exit.invalid".into();
        exit.port = 1080;
        cfg.proxies.push(exit);
        cfg.proxy_chains = vec![ProxyChain {
            id: "c".into(),
            name: "c".into(),
            hops: vec!["front".into(), "exit".into()],
            notes: String::new(),
            latency_ms: None,
            healthy: false,
        }];
        cfg.rules.push(proxyfilter_core::RoutingRule {
            id: "direct-node".into(),
            name: "direct-node".into(),
            enabled: true,
            priority: 100,
            processes: vec!["game.exe".into()],
            action: RuleAction::Proxy("solo".into()),
            ..Default::default()
        });
        cfg.default_action = RuleAction::Proxy("c".into());
    });

    let version_before = core.rule_engine.version();
    let node_status = probe(&core, "solo");
    assert!(node_status.starts_with("延迟 "), "{node_status}");
    assert_eq!(core.rule_engine.version(), version_before);
    let observed = core.rule_engine.lookup_proxy("solo").unwrap();
    assert!(observed.healthy && observed.latency_ms.is_some());

    let chain_status = probe(&core, "c");
    assert!(chain_status.starts_with("延迟 "), "{chain_status}");
    assert_eq!(core.rule_engine.version(), version_before);
    assert!(core.config.read().proxy_chains[0].healthy);
    assert!(core.config.read().proxy_chains[0].latency_ms.is_some());
}

#[cfg(feature = "desktop")]
/// Waits for the editor's layered test of `hops` to stop testing.
fn layers(core: &UnifiedCore, hops: &[String]) -> Vec<crate::core::Layer> {
    use crate::core::Layer;
    for _ in 0..500 {
        let layers = core.chain_trial(hops);
        if !layers.iter().any(|l| matches!(l, Layer::Testing)) {
            return layers;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("layers never finished");
}

#[cfg(feature = "desktop")]
#[test]
fn unsaved_hops_are_timed_layer_by_layer_and_show_where_they_stop() {
    use crate::core::Layer;
    let (_dir, core, _) = fixture();
    // The entry answers for one hop, or passes on a second one and then answers.
    let entry_alone = fake_proxy(1, false);
    let through = fake_proxy(2, false);
    let second = fake_proxy(1, false);
    let refusing = fake_proxy(2, true);
    let mut cfg = core.config.read().clone();
    cfg.latency_test_url = Some(URL.into());
    cfg.proxies = vec![
        node("alone", entry_alone.addr),
        node("front", through.addr),
        node("exit", second.addr),
        node("bad", refusing.addr),
    ];
    core.apply_config(cfg).unwrap();

    let hops = vec!["front".to_owned(), "exit".to_owned()];
    assert!(matches!(
        core.chain_trial(&hops)[..],
        [Layer::Untested, Layer::Untested]
    ));
    core.trial_chain(&hops, Some(2)).unwrap();
    let seen = layers(&core, &hops);
    assert!(
        matches!(seen[..], [Layer::Untested, Layer::Passed(_)]),
        "{seen:?}"
    );
    assert_eq!(
        *through.targets.lock().unwrap(),
        [format!("{}", second.addr), "latency.invalid:80".to_owned()]
    );
    // Nothing was saved, and the profile still has no chain.
    assert!(core.config.read().proxy_chains.is_empty());

    // A refusing first hop stops both layers, and the one hop is timed alone.
    let broken = vec!["bad".to_owned(), "exit".to_owned()];
    core.trial_chain(&broken, None).unwrap();
    let seen = layers(&core, &broken);
    assert!(
        matches!(seen[..], [Layer::Failed(_), Layer::Failed(_)]),
        "{seen:?}"
    );
    let single = vec!["alone".to_owned()];
    core.trial_chain(&single, None).unwrap();
    assert!(matches!(layers(&core, &single)[..], [Layer::Passed(_)]));

    // A layer keeps its result while its own hops are unchanged.
    let longer = vec!["alone".to_owned(), "exit".to_owned()];
    assert!(matches!(
        core.chain_trial(&longer)[..],
        [Layer::Passed(_), Layer::Untested]
    ));
}
