use super::*;

#[test]
fn parses_ipv4_ipv6_and_rejects_hosts_and_wildcards() {
    assert_eq!(
        parse_listen("127.0.0.1:17891"),
        Some(("127.0.0.1".parse().unwrap(), 17891))
    );
    assert_eq!(
        parse_listen("[::1]:17891"),
        Some(("::1".parse().unwrap(), 17891))
    );
    assert!(parse_listen("0.0.0.0:17891").is_some());
    assert!(parse_listen("localhost:17891").is_none());
    assert!(parse_listen("127.0.0.1:0").is_none());
    assert!(parse_listen("[::1]17891").is_none());
}

fn port(addr: &str) -> ProxyPort {
    ProxyPort {
        id: "p1".into(),
        name: "Test".into(),
        enabled: false,
        listen_addr: addr.into(),
        listen_nic_id: None,
        more_listen: Vec::new(),
        allowed_clients: vec![],
        follow_rules: true,
        proxy_id: None,
        outbound_nic_id: None,
        auth: None,
        protocol: Default::default(),
    }
}

fn nic() -> NetworkInterfaceInfo {
    NetworkInterfaceInfo {
        id: "nic-1".into(),
        luid: 1,
        if_index: 1,
        name: "Ethernet".into(),
        friendly_name: "Ethernet".into(),
        ipv4: vec!["192.168.1.10/24".into()],
        ipv6: vec![],
        gateway: None,
        mac: None,
        speed_mbps: 1000,
        is_up: true,
        is_physical: true,
    }
}

#[test]
fn loopback_rejects_nic_and_clients() {
    let cfg = AppConfig::default();
    let mut p = port("127.0.0.1:17891");
    assert!(validate(&p, &cfg, &[], None).is_ok());
    p.listen_nic_id = Some("nic-1".into());
    assert_eq!(validate(&p, &cfg, &[], None), Err(Invalid::LoopbackNic));
    p.listen_nic_id = None;
    p.allowed_clients = vec!["192.0.2.1".into()];
    assert_eq!(validate(&p, &cfg, &[], None), Err(Invalid::LoopbackClients));
}

#[test]
fn nonloopback_requires_nic_and_clients_with_bounded_prefix() {
    let cfg = AppConfig::default();
    let nics = vec![nic()];
    let mut p = port("192.168.1.10:17891");
    assert_eq!(
        validate(&p, &cfg, &nics, None),
        Err(Invalid::NonLoopbackNic)
    );
    p.listen_nic_id = Some("nic-1".into());
    assert_eq!(
        validate(&p, &cfg, &nics, None),
        Err(Invalid::NonLoopbackClients)
    );
    p.allowed_clients = vec!["192.0.2.1/8".into()];
    assert_eq!(validate(&p, &cfg, &nics, None), Err(Invalid::ClientsPrefix));
    p.allowed_clients = vec!["2001:db8::1".into()];
    assert_eq!(validate(&p, &cfg, &nics, None), Err(Invalid::ClientsFamily));
    p.allowed_clients = vec!["192.0.0.0/16".into()];
    let normalized = validate(&p, &cfg, &nics, None).unwrap();
    assert_eq!(normalized, vec!["192.0.0.0/16"]);
    p.allowed_clients = vec!["192.0.2.1/16".into()];
    assert_eq!(validate(&p, &cfg, &nics, None), Err(Invalid::ClientsPrefix));
}

#[test]
fn fixed_proxy_needs_a_known_id_and_follow_rules_forbids_one() {
    let cfg = AppConfig::default();
    let mut p = port("127.0.0.1:17891");
    p.follow_rules = false;
    // No fixed proxy is an explicit direct port, including with a pinned NIC.
    assert!(validate(&p, &cfg, &[], None).is_ok());
    p.outbound_nic_id = Some("nic-1".into());
    assert!(validate(&p, &cfg, &[nic()], None).is_ok());
    p.proxy_id = Some("missing".into());
    assert_eq!(validate(&p, &cfg, &[], None), Err(Invalid::ProxyMissing));
    p.follow_rules = true;
    assert_eq!(validate(&p, &cfg, &[], None), Err(Invalid::ProxyConflict));
}

#[test]
fn duplicate_address_is_rejected_unless_editing_the_same_id() {
    let mut cfg = AppConfig::default();
    cfg.proxy_ports.push(port("127.0.0.1:17891"));
    let p = port("127.0.0.1:17891");
    assert_eq!(validate(&p, &cfg, &[], None), Err(Invalid::DupAddr));
    assert!(validate(&p, &cfg, &[], Some("p1")).is_ok());
}

#[test]
fn client_tokens_are_normalized_and_deduplicated() {
    let cfg = AppConfig::default();
    let nics = vec![nic()];
    let mut p = port("192.168.1.10:17891");
    p.listen_nic_id = Some("nic-1".into());
    p.allowed_clients = vec![
        "192.0.2.1".into(),
        " 192.0.2.1 ".into(),
        "192.0.0.0/16".into(),
    ];
    let normalized = validate(&p, &cfg, &nics, None).unwrap();
    assert_eq!(normalized, vec!["192.0.2.1", "192.0.0.0/16"]);
}

#[test]
fn adapter_must_own_the_requested_address() {
    let cfg = AppConfig::default();
    let mut p = port("192.168.1.20:7890");
    p.listen_nic_id = Some("nic-1".into());
    p.allowed_clients = vec!["192.168.1.22".into()];
    assert_eq!(
        validate(&p, &cfg, &[nic()], None),
        Err(Invalid::NicNoAddress)
    );
}

#[test]
fn wildcard_multicast_and_link_local_clients_are_rejected() {
    let cfg = AppConfig::default();
    let nics = vec![nic()];
    let mut p = port("192.168.1.10:17891");
    p.listen_nic_id = Some("nic-1".into());
    for token in ["0.0.0.0", "224.0.0.1", "169.254.1.1", "not-an-ip"] {
        p.allowed_clients = vec![token.into()];
        assert_eq!(
            validate(&p, &cfg, &nics, None),
            Err(Invalid::Wildcard),
            "token {token}"
        );
    }
}

#[test]
fn several_addresses_are_checked_together() {
    let mut p = port("127.0.0.1:8080");
    p.more_listen = vec![proxyfilter_core::PortListen {
        addr: "192.168.1.10".parse().unwrap(),
        nic_id: Some("nic-1".into()),
    }];
    let check = |p: &ProxyPort| validate(p, &AppConfig::default(), &[nic()], None);
    assert_eq!(check(&p), Err(Invalid::NonLoopbackClients));
    p.allowed_clients = vec!["192.168.1.9".into()];
    assert_eq!(check(&p), Ok(vec!["192.168.1.9".to_owned()]));
    p.more_listen[0].nic_id = None;
    assert_eq!(check(&p), Err(Invalid::NonLoopbackNic));
}

#[test]
fn port_names_reject_leading_or_trailing_whitespace() {
    let cfg = AppConfig::default();
    for bad in [" Test", "Test ", " Test ", "\tTest"] {
        let mut p = port("127.0.0.1:17891");
        p.name = bad.into();
        assert_eq!(validate(&p, &cfg, &[], None), Err(Invalid::Name), "{bad:?}");
    }
    let mut ok = port("127.0.0.1:17891");
    ok.name = "My Port".into();
    assert!(validate(&ok, &cfg, &[], None).is_ok());
}

#[test]
fn active_mixed_main_port_collision_is_reported_as_port_mixed() {
    let mut cfg = AppConfig {
        active_engine: proxyfilter_core::EngineMode::MixedInbound,
        mixed_listen_addr: "localhost:8765".into(),
        ..AppConfig::default()
    };
    let direct = port("127.0.0.1:8765");
    assert_eq!(validate(&direct, &cfg, &[], None), Err(Invalid::PortMixed));

    let mut via_more = port("192.168.1.10:8765");
    via_more.listen_nic_id = Some("nic-1".into());
    via_more.allowed_clients = vec!["192.168.1.9".into()];
    via_more.more_listen = vec![proxyfilter_core::PortListen {
        addr: "127.0.0.1".parse().unwrap(),
        nic_id: None,
    }];
    assert_eq!(
        validate(&via_more, &cfg, &[nic()], None),
        Err(Invalid::PortMixed)
    );

    // When another engine is primary, an independent port may serve the main address.
    cfg.active_engine = proxyfilter_core::EngineMode::Tun;
    assert!(validate(&direct, &cfg, &[], None).is_ok());
}
