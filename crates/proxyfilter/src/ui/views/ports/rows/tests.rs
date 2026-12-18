#[test]
fn moving_a_selection_keeps_order_and_respects_the_drop_target() {
    let selected = ["a".to_string(), "c".to_string()].into_iter().collect();
    let mut ids = vec![
        "a".to_string(),
        "b".to_string(),
        "c".to_string(),
        "d".to_string(),
    ];
    assert!(!super::order::move_block(&mut ids, &selected, "a", "c"));
    assert!(super::order::move_block(&mut ids, &selected, "a", "d"));
    assert_eq!(ids, ["b", "d", "a", "c"]);
    assert!(super::order::move_block(&mut ids, &selected, "c", "b"));
    assert_eq!(ids, ["a", "c", "b", "d"]);
    assert!(super::order::move_block(&mut ids, &selected, "d", "a"));
    assert_eq!(ids, ["d", "a", "c", "b"]);
}

use super::{move_id, route_label};
use proxyfilter_core::{NetworkInterfaceInfo, ProxyPort};

fn port(id: &str) -> ProxyPort {
    ProxyPort {
        id: id.into(),
        name: "Test".into(),
        listen_addr: "127.0.0.1:17891".into(),
        ..ProxyPort::default()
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
fn move_id_preserves_every_entry() {
    let mut ids = vec!["a".to_owned(), "b".to_owned(), "c".to_owned()];
    assert!(move_id(&mut ids, "a", "c"));
    assert_eq!(ids, ["b", "c", "a"]);
    assert!(!move_id(&mut ids, "a", "nope"));
    assert_eq!(ids.len(), 3);
    assert!(!move_id(&mut ids, "a", "a"));
    assert_eq!(ids, ["b", "c", "a"]);
}

#[test]
fn route_label_resolves_nic_name_and_never_exposes_credentials() {
    let mut p = port("p");
    let nics = vec![nic()];
    let cfg = proxyfilter_core::AppConfig {
        proxy_groups: vec![proxyfilter_core::ProxyGroup {
            id: "node-1".into(),
            name: "Group".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    // Follow rules: no credentials, no interface id.
    assert!(!route_label(&p, &nics, &cfg).contains("secret"));
    assert!(!route_label(&p, &nics, &cfg).contains("nic-1"));
    // Resolve the saved ID to its human-readable display name.
    p.follow_rules = false;
    p.proxy_id = Some("node-1".into());
    assert!(route_label(&p, &nics, &cfg).contains("Group"));
    // Outbound NIC resolves to friendly name.
    p.outbound_nic_id = Some("nic-1".into());
    let label = route_label(&p, &nics, &cfg);
    assert!(label.contains("Ethernet"));
    assert!(!label.contains("nic-1"));
}

#[test]
fn route_label_does_not_leak_an_unknown_nic_id() {
    let mut p = port("p");
    p.outbound_nic_id = Some("missing-id".into());
    let label = route_label(&p, &[], &Default::default());
    assert!(!label.contains("missing-id"));
}
