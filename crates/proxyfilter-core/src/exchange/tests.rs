mod ext;
mod identity;
mod ppx;
mod upstream_auth;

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

#[test]
fn clash_parses_real_yaml_and_preserves_kind_and_order() {
    let yaml = r#"mode: rule
proxies:
  - {name: A, type: http, server: "::1", port: 8079}
  - name: B
    type: socks5
    server: 127.0.0.1
    port: 1080
    udp: true
rules:
  - DOMAIN,example.net,B
  - DOMAIN-SUFFIX,example.net,REJECT
  - DOMAIN-KEYWORD,sample,REJECT
  - IP-CIDR,192.0.2.0/24,DIRECT,no-resolve
  - IP-CIDR6,2001:db8::/32,REJECT,no-resolve
  - DST-PORT,443,A
  - PROCESS-NAME,tool.exe,REJECT
  - NETWORK,UDP,B
  - MATCH,REJECT
"#;
    let cfg = import_config_from_str(yaml, YAML).unwrap();
    assert_eq!(cfg.default_action, RuleAction::Block);
    assert!(cfg.proxies[1].supports_udp);
    assert_eq!(cfg.rules[0].domains, ["example.net"]);
    assert_eq!(cfg.rules[1].domains, [".example.net"]);
    assert_eq!(cfg.rules[2].domains, ["*sample*"]);
    assert_eq!(cfg.rules[3].cidrs, ["192.0.2.0/24"]);
    assert_eq!(cfg.rules[4].cidrs, ["2001:db8::/32"]);
    assert_eq!(cfg.rules[5].ports, ["443"]);
    assert_eq!(cfg.rules[6].processes, ["tool.exe"]);
    assert_eq!(cfg.rules[7].protocol, TransportProtocol::Udp);
    assert_eq!(
        cfg.rules[0].action,
        RuleAction::Proxy(cfg.proxies[1].id.clone())
    );
    let out = export_config_string(&cfg, YAML).unwrap();
    assert!(out.contains("DOMAIN,example.net,B"));
    assert!(out.contains("MATCH,REJECT"));
    assert_eq!(import_config_from_str(&out, YAML).unwrap().rules.len(), 8);
}

#[test]
fn clash_rejects_unknown_targets_options_and_implicit_fallbacks() {
    for text in [
        "rules: []", "rules: ['DOMAIN,x.test,DIRECT']", "rules: ['MATCH,missing']",
        "rules: ['MATCH,DIRECT','MATCH,REJECT']", "rules: ['MATCH,DIRECT,extra']",
        "rules: ['DOMAIN,.suffix,DIRECT','MATCH,REJECT']",
        "rules: ['PROCESS-NAME,*.exe,DIRECT','MATCH,REJECT']",
        "rules: ['RULE-SET,private,DIRECT','MATCH,REJECT']",
        "rules: ['IP-CIDR,192.0.2.0/24,DIRECT','MATCH,REJECT']",
        "rules: ['IP-CIDR6,192.0.2.0/24,DIRECT,no-resolve','MATCH,REJECT']",
        "rules: ['DST-PORT,0,DIRECT','MATCH,REJECT']",
        "mode: global\nrules: ['MATCH,DIRECT']", "allow-lan: true\nrules: ['MATCH,DIRECT']",
        "proxy-groups: []\nrules: ['MATCH,DIRECT']", "rules: ['MATCH,DIRECT']\nrules: ['MATCH,REJECT']",
        "rules: ['MATCH,DIRECT']\n---\nrules: ['MATCH,REJECT']",
        "proxies: [{name: A, type: socks5, server: a, port: 1, password: private-value}]\nrules: ['MATCH,A']",
        "proxies: [{name: A, type: socks5, server: a, port: 1, tls: true}]\nrules: ['MATCH,A']",
        "proxies: [{name: A, type: ss, server: a, port: 1}]\nrules: ['MATCH,A']",
        "proxies: [{name: DIRECT, type: http, server: a, port: 1}]\nrules: ['MATCH,DIRECT']",
        "proxies: [{name: A, type: http, server: a, port: 1},{name: A,type: http,server: b,port: 2}]\nrules: ['MATCH,A']",
    ] {
        let error=import_config_from_str(text,YAML).unwrap_err();
        assert!(!format!("{error:#}").contains("private-value"));
    }
}

#[test]
fn no_lossy_export_of_cross_field_rules_routes_or_unsupported_proxies() {
    let mut cfg = profile();
    cfg.rules[0].ports = vec!["443".into()];
    assert!(export_config_string(&cfg, YAML).is_err());
    assert!(export_config_string(&cfg, PPX).is_ok());
    cfg.rules[0].protocol = TransportProtocol::Tcp;
    assert!(export_config_string(&cfg, PPX).is_err());
    for format in [YAML, PPX] {
        for action in [
            RuleAction::DirectNic("nic".into()),
            RuleAction::Proxy("missing".into()),
            RuleAction::AdaptiveGroup {
                candidates: vec!["p1".into()],
                fallback_direct: false,
                max_latency_ms: 100,
            },
        ] {
            assert!(export_config_string(
                &AppConfig {
                    default_action: action,
                    ..profile()
                },
                format
            )
            .is_err());
        }
        // A Shadowsocks node without a cipher and key is invalid in any format.
        let mut bad = profile();
        bad.proxies[0].protocol = ProxyProtocol::Shadowsocks;
        assert!(export_config_string(&bad, format).is_err());
        // Proxifier has no TLS-to-proxy transport; Clash does.
        let mut tls = profile();
        tls.proxies[0].protocol = ProxyProtocol::Https;
        assert_eq!(export_config_string(&tls, format).is_ok(), format == YAML);
        let mut bad = profile();
        bad.proxies[0].bind_nic_id = Some("interface".into());
        assert!(export_config_string(&bad, format).is_err());
    }
}

#[test]
fn clash_rejects_multiplicative_target_expansion_before_rendering() {
    let mut cfg = profile();
    cfg.proxies[1].name = "x".repeat(8192);
    cfg.rules[1].domains = vec!["d.test".into(); 1025];
    let error = export_config_string(&cfg, YAML).unwrap_err();
    assert!(error.to_string().contains("展开"));
}

#[test]
fn independent_nic_path_is_machine_local_across_export_and_import() {
    let mut local = AppConfig {
        independent_nic_path: true,
        ..AppConfig::default()
    };
    let exported = export_config_string(&local, ExportFormat::Json).unwrap();
    assert!(!exported.contains("independent_nic_path"));

    let imported_into_on = import_routing_into(&local, &exported, ExportFormat::Json).unwrap();
    assert!(imported_into_on.independent_nic_path);

    let mut hostile: serde_json::Value = serde_json::from_str(&exported).unwrap();
    hostile
        .as_object_mut()
        .unwrap()
        .insert("independent_nic_path".into(), serde_json::Value::Bool(true));
    local.independent_nic_path = false;
    let imported_into_off =
        import_routing_into(&local, &hostile.to_string(), ExportFormat::Json).unwrap();
    assert!(!imported_into_off.independent_nic_path);
}

#[test]
fn clash_rejects_block_scalar_quote_bypass_for_anchors() {
    let yaml = r#"mode: rule
proxies:
  - name: p
    type: http
    server: example.com
    port: 80
    password: |
      "
rules: &a
  - *a
"#;
    assert!(import_config_from_str(yaml, YAML).is_err());
}

#[test]
fn imported_bracketed_ipv6_servers_arrive_bare() {
    let yaml = "proxies: [{name: A, type: socks5, server: \"[2001:db8::1]\", port: 1080}]\nrules: ['MATCH,A']";
    let cfg = import_config_from_str(yaml, YAML).unwrap();
    assert_eq!(cfg.proxies[0].host, "2001:db8::1");
}
