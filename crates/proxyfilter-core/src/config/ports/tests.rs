use super::*;
use crate::{config::decode_toml, EngineMode, PersistenceStore};

fn port(addr: &str) -> ProxyPort {
    ProxyPort {
        id: "p1".into(),
        name: "Local".into(),
        listen_addr: addr.to_owned(),
        ..Default::default()
    }
}

#[test]
fn legacy_import_never_enables_more_listeners_or_capture() {
    for header in ["", "schema_version=1\n", "schema_version=4\n"] {
        let raw = format!("{header}active_engine='MixedInbound'\nmixed_listen_addr='[::1]:8888'\n");
        let cfg = decode_toml(&raw).unwrap();
        assert_eq!(cfg.active_engine, EngineMode::MixedInbound);
        assert!(cfg.proxy_ports.is_empty() && !cfg.tun_ipv6);
        assert_eq!(cfg.mixed_listen_addr, "[::1]:8888");
    }
    assert!(decode_toml("tun_ipv6=true").is_err());
    assert!(crate::config::decode_json(r#"{"tun_ipv6":true}"#).is_err());
    assert!(decode_toml("[[proxy_ports]]\nid='new'\nname='new'\nlisten_addr='[::1]:9889'\nfollow_rules=true\nenabled=true").is_err());
    assert!(decode_toml("schema_version=4\ntun_ipv6=true").is_err());
    assert!(decode_toml("schema_version=7").is_err());
}

#[test]
fn lan_bind_requires_specific_nic_and_narrow_same_family_clients() {
    for addr in [
        "0.0.0.0:8888",
        "[::]:1234",
        "[::ffff:127.0.0.1]:5",
        "127.0.0.1:0",
        "239.0.0.1:8000",
        "[fe80::1%2]:8080",
    ] {
        assert!(port(addr).binding().is_err());
    }
    let mut lan = port("192.0.2.10:8080");
    assert!(lan.binding().is_err());
    lan.listen_nic_id = Some("ethernet".into());
    for invalid in [
        "",
        "192.0.2.1/24",
        "::/0",
        "0.0.0.0/0",
        "10.0.0.0/8",
        "2001:db8::/64",
        "127.0.0.1",
    ] {
        lan.allowed_clients = vec![invalid.into()];
        assert!(lan.binding().is_err(), "{invalid}");
    }
    lan.allowed_clients = vec!["192.0.2.0/24".into(), "198.51.100.9".into()];
    assert!(lan.binding().is_ok());
    lan.listen_addr = "[2001:db8::1]:8080".into();
    lan.allowed_clients = vec!["2001:db8::/64".into()];
    assert!(lan.binding().is_ok());
}

#[test]
fn invalid_or_conflicting_ports_and_routes_are_rejected_before_save() {
    let p = port("127.0.0.1:8765");
    let mut cfg = AppConfig {
        proxy_ports: vec![p.clone()],
        ..Default::default()
    };
    assert!(cfg.validate().is_ok());
    cfg.active_engine = EngineMode::MixedInbound;
    assert!(cfg.validate().is_err());
    cfg.active_engine = EngineMode::Tun;
    cfg.proxy_ports.push(ProxyPort {
        id: "p2".into(),
        ..p.clone()
    });
    assert!(cfg.validate().is_err());
    cfg.proxy_ports[1] = port("[::1]:8765");
    assert!(cfg.validate().is_err());
    cfg.proxy_ports.pop();
    cfg.proxy_ports[0].proxy_id = Some("missing".into());
    cfg.proxy_ports[0].follow_rules = false;
    assert!(cfg.validate().is_err());
    cfg.proxy_ports = vec![p; MAX_PROXY_PORTS + 1];
    assert!(cfg.validate().is_err());
}

#[test]
fn restored_file_does_not_authorize_new_network_effects() {
    let dir = tempfile::tempdir().unwrap();
    let store = PersistenceStore::new(dir.path());
    let cfg = AppConfig {
        proxy_ports: vec![ProxyPort {
            enabled: true,
            ..port("[::1]:1234")
        }],
        tun_ipv6: true,
        ..Default::default()
    };
    store.save_config(&cfg).unwrap();
    store.save_config(&cfg).unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "bad = [").unwrap();
    let (restored, warning) = store.load_config_with_warning().unwrap();
    assert!(warning.is_some() && !restored.tun_ipv6 && !restored.proxy_ports[0].enabled);
    assert_eq!(std::fs::read_to_string(path).unwrap(), "bad = [");
}

#[test]
fn a_port_on_the_mixed_engine_address_names_the_clash() {
    let mut cfg = crate::AppConfig {
        active_engine: EngineMode::MixedInbound,
        mixed_listen_addr: "127.0.0.1:17890".into(),
        proxy_ports: vec![port("127.0.0.1:17890")],
        ..Default::default()
    };
    let primary = cfg.listener().unwrap();
    let err = cfg.validate_ports(primary).unwrap_err();
    assert_eq!(err.downcast_ref::<Issue>(), Some(&Issue::PortMixed));
    // Any other engine leaves that address to the port.
    cfg.active_engine = EngineMode::Tun;
    assert!(cfg.validate_ports(primary).is_ok());
}

#[test]
fn secondary_port_rejects_bracketed_loopback_proxy_self_loop() {
    for host in ["[127.0.0.1]", "[::1]"] {
        let listen = if host.contains(':') {
            "[::1]:17891"
        } else {
            "127.0.0.1:17891"
        };
        let mut cfg = AppConfig {
            active_engine: EngineMode::Tun,
            proxy_ports: vec![port(listen)],
            proxies: vec![crate::ProxyNode {
                id: "n1".into(),
                name: "Loop".into(),
                host: host.into(),
                port: 17891,
                protocol: crate::ProxyProtocol::Socks5,
                username: None,
                password: None,
                cipher: None,
                tls_skip_verify: false,
                supports_udp: false,
                bind_nic_id: None,
                dns: Vec::new(),
                tags: vec![],
                latency_ms: None,
                healthy: false,
            }],
            ..Default::default()
        };
        let primary = cfg.listener().unwrap();
        let err = cfg.validate_ports(primary).unwrap_err();
        assert_eq!(
            err.downcast_ref::<Issue>(),
            Some(&Issue::ProxyLoop),
            "{host}"
        );
        cfg.proxies[0].port = 17892;
        assert!(cfg.validate_ports(primary).is_ok(), "{host}");
    }
}
