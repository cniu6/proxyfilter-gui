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
fn adapter_must_own_the_requested_address_and_ipv6_ports_keep_their_brackets() {
    let cfg = AppConfig::default();
    let mut p = port("192.168.1.20:7890");
    p.listen_nic_id = Some("nic-1".into());
    p.allowed_clients = vec!["192.168.1.22".into()];
    assert_eq!(
        validate(&p, &cfg, &[nic()], None),
        Err(Invalid::NicNoAddress)
    );
    assert_eq!(endpoint("2001:db8::9", 7890).unwrap(), "[2001:db8::9]:7890");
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
