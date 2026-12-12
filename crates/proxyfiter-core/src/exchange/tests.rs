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
fn ppx_matches_real_ids_preserves_escaped_text_and_combined_filters() {
    let text = r#"<ProxifierProfile version="102">
    <ProxyList>
        <Proxy type="SOCKS5" id="200"><Address>a.test</Address><Port>1080</Port></Proxy>
        <Proxy type="HTTPS" id="17"><Address>127.0.0.1</Address><Port>8000</Port><Label>B &amp; &lt;C&gt;</Label></Proxy>
    </ProxyList>
    <RuleList>
        <Rule enabled="false"><Name>Editor &amp; Tools</Name><Applications>edit.exe; view*.exe</Applications>
            <Targets>192.0.2.8; 2001:db8::1</Targets><Ports>443; 7000-7003</Ports><Action type="Proxy">17</Action></Rule>
        <Rule enabled="true"><Name>Default</Name><Action type="Block"/></Rule>
    </RuleList></ProxifierProfile>"#;
    let cfg = import_config_from_str(text, PPX).unwrap();
    assert_eq!(cfg.proxies[1].name, "B & <C>");
    assert_eq!(cfg.proxies[1].protocol, ProxyProtocol::Http);
    assert_eq!(cfg.rules[0].name, "Editor & Tools");
    assert!(!cfg.rules[0].enabled);
    assert_eq!(cfg.rules[0].processes, ["edit.exe", "view*.exe"]);
    assert_eq!(cfg.rules[0].cidrs, ["192.0.2.8/32", "2001:db8::1/128"]);
    assert_eq!(cfg.rules[0].ports, ["443", "7000-7003"]);
    assert_eq!(
        cfg.rules[0].action,
        RuleAction::Proxy(cfg.proxies[1].id.clone())
    );
    assert_eq!(cfg.default_action, RuleAction::Block);
    let out = export_config_string(&cfg, PPX).unwrap();
    assert!(out.contains("B &amp; &lt;C&gt;"));
    assert!(import_config_from_str(&out, PPX).is_ok());
}

#[test]
fn ambiguous_numeric_ppx_targets_cannot_fall_through_to_direct() {
    let raw = r#"<ProxifierProfile><ProxyList><Proxy id="1" type="SOCKS5"><Address>a.test</Address><Port>1080</Port></Proxy></ProxyList><RuleList>
        <Rule enabled="true"><Applications>app.exe</Applications><Targets>target</Targets><Ports>443</Ports><Action type="Proxy">1</Action></Rule>
        <Rule enabled="true"><Action type="Direct"/></Rule></RuleList></ProxifierProfile>"#;
    for target in [
        "192.0.2.1-192.0.2.15",
        "192.0.2.1-15",
        "192.0.2.300",
        "192.0.2",
        "0xc0000205",
        "0xc0.0.2.5",
        "3221225989",
        "192.0.2.5.",
    ] {
        assert!(
            import_config_from_str(&raw.replace("target", target), PPX).is_err(),
            "{target}"
        );
        let mut cfg = profile();
        cfg.rules[1].domains = vec![target.to_owned()];
        assert!(export_config_string(&cfg, PPX).is_err(), "{target}");
    }
    let valid = import_config_from_str(&raw.replace("target", "192.0.2.5"), PPX).unwrap();
    assert_eq!(valid.rules[0].cidrs, ["192.0.2.5/32"]);
    assert_eq!(
        valid.rules[0].action,
        RuleAction::Proxy(valid.proxies[0].id.clone())
    );
}

#[test]
fn malformed_or_ambiguous_ppx_never_routes_direct_or_to_first_proxy() {
    let text = export_config_string(&profile(), PPX).unwrap();
    for (before, after) in [
        ("id=\"101\"", "id=\"100\""),
        (">101</Action>", ">99</Action>"),
        (">101</Action>", "></Action>"),
        ("type=\"Proxy\"", "type=\"Chain\""),
        ("SOCKS5", "HTTPS+TLS"),
        ("<Port>1080</Port>", "<Port>bad</Port>"),
        (
            "<ProxyList>",
            "<ProxyList><Password>private-value</Password>",
        ),
        ("<RuleList>", "<Unknown/><RuleList>"),
        ("<RuleList>", "<RuleList/><RuleList>"),
        (
            "<Applications>browser.exe</Applications>",
            "<Applications/>",
        ),
        (
            "<Applications>browser.exe</Applications>",
            "<Applications>foo.exe</Applications><Applications>bar.exe</Applications>",
        ),
        (
            "<Applications>browser.exe</Applications>",
            "<Applications>foo<!--hidden-->bar</Applications>",
        ),
        (
            "<Applications>browser.exe</Applications>",
            "<Applications>foo; !bar</Applications>",
        ),
        (
            "<Applications>browser.exe</Applications>",
            "<Targets>*.domain.test</Targets>",
        ),
        (
            "<Applications>browser.exe</Applications>",
            "<Targets>host.test; 192.0.2.0/24</Targets>",
        ),
        ("<Name>Default</Name>", "<Ports>443</Ports>"),
        (
            "<ProxifierProfile ",
            "<!DOCTYPE ProxifierProfile [<!ENTITY a 'x'>]><ProxifierProfile ",
        ),
    ] {
        let invalid = text.replacen(before, after, 1);
        assert_ne!(text, invalid);
        let err = import_config_from_str(&invalid, PPX).unwrap_err();
        assert!(!format!("{err:#}").contains("private-value"));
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
        "proxies: [{name: A, type: http, server: a, port: 1, tls: true}]\nrules: ['MATCH,A']",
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
        for protocol in [
            ProxyProtocol::Socks4a,
            ProxyProtocol::Shadowsocks,
            ProxyProtocol::Https,
        ] {
            let mut bad = profile();
            bad.proxies[0].protocol = protocol;
            assert!(export_config_string(&bad, format).is_err());
        }
        let mut bad = profile();
        bad.proxies[0].bind_nic_id = Some("interface".into());
        assert!(export_config_string(&bad, format).is_err());
    }
}

#[test]
fn failed_exports_preserve_existing_file_and_do_not_leave_plaintext() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = profile();
    let path = export_config_to_dir(&cfg, dir.path(), ExportFormat::Toml).unwrap();
    let original = std::fs::read(&path).unwrap();
    cfg.proxies[0].password = Some("private-value".into());
    assert!(export_config_to_dir(&cfg, dir.path(), ExportFormat::Toml).is_err());
    assert_eq!(std::fs::read(path).unwrap(), original);
    assert_eq!(dir.path().read_dir().unwrap().count(), 1);
}

#[test]
fn clash_rejects_multiplicative_target_expansion_before_rendering() {
    let mut cfg = profile();
    cfg.proxies[1].name = "x".repeat(8192);
    cfg.rules[1].domains = vec!["d.test".into(); 1025];
    let error = export_config_string(&cfg, YAML).unwrap_err();
    assert!(error.to_string().contains("展开"));
}
