use crate::core::health::auto_members;
use proxyfilter_core::{AppConfig, ProxyGroup, ProxyGroupStrategy, ProxyNode, ProxyProtocol};
use std::collections::HashSet;

fn node(id: &str) -> ProxyNode {
    ProxyNode {
        id: id.into(),
        name: id.into(),
        protocol: ProxyProtocol::Socks5,
        host: "192.0.2.1".into(),
        port: 1080,
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        supports_udp: false,
        bind_nic_id: None,
        tags: vec![],
        latency_ms: None,
        healthy: false,
    }
}

fn group(id: &str, strategy: ProxyGroupStrategy, members: &[&str]) -> ProxyGroup {
    ProxyGroup {
        id: id.into(),
        name: id.into(),
        strategy,
        members: members.iter().map(|s| (*s).into()).collect(),
        ..Default::default()
    }
}

#[test]
fn only_members_of_health_driven_groups_are_rechecked() {
    let cfg = AppConfig {
        proxies: ["a", "b", "c", "d", "e"].map(node).to_vec(),
        proxy_groups: vec![
            group("manual", ProxyGroupStrategy::Manual, &["a"]),
            group(
                "fail",
                ProxyGroupStrategy::Failover,
                &["b", "inner", "ghost"],
            ),
            group("inner", ProxyGroupStrategy::Manual, &["c", "fail"]),
            group("fast", ProxyGroupStrategy::AutoFastest, &["d"]),
        ],
        ..AppConfig::default()
    };
    let expected: HashSet<String> = ["b", "c", "d"].map(String::from).into();
    assert_eq!(auto_members(&cfg), expected);
}
