use super::*;
use ExportFormat::{ClashYaml as YAML, ProxifierPpx as PPX};

fn profile() -> AppConfig {
    let mut cfg = AppConfig::default();
    for (id, name, port) in [("p1", "Alpha", 1080), ("p2", "B: \"Edge\" #2", 1081)] {
        cfg.proxies.push(node(
            id.to_string(),
            name.to_string(),
            "127.0.0.1".into(),
            port,
            ProxyProtocol::Socks5,
            false,
        ));
    }
    let mut low = rule("local", 4, RuleAction::Block);
    low.processes = vec!["browser.exe".into()];
    let mut high = rule("local", 1, RuleAction::Proxy("p2".into()));
    high.domains = vec!["exact.test".into(), ".example.org".into()];
    cfg.rules = vec![low, high];
    cfg.default_action = RuleAction::Proxy("p1".into());
    cfg
}

#[test]
fn external_round_trips_preserve_proxy_references_priority_and_default_action() {
    for format in [PPX, YAML] {
        let text = export_config_string(&profile(), format).unwrap();
        assert!(!text.contains("tun:"));
        let imported = import_config_from_str(&text, format).unwrap();
        assert_eq!(imported.proxies[1].name, "B: \"Edge\" #2");
        assert_eq!(
            imported.rules[0].action,
            RuleAction::Proxy(imported.proxies[1].id.clone())
        );
        assert_eq!(imported.rules[0].domains[0], "exact.test");
        assert_eq!(imported.rules.last().unwrap().action, RuleAction::Block);
        assert_eq!(
            imported.default_action,
            RuleAction::Proxy(imported.proxies[0].id.clone())
        );
        assert!(imported
            .rules
            .iter()
            .any(|r| r.domains.contains(&".example.org".into())));
        let base = AppConfig {
            mixed_listen_addr: "[::1]:23456".into(),
            ..Default::default()
        };
        assert_eq!(
            import_routing_into(&base, &text, format)
                .unwrap()
                .mixed_listen_addr,
            base.mixed_listen_addr
        );
    }
}
