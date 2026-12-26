//! Rules the foreign formats cannot represent must fail loudly, while the
//! native formats round-trip every extended field byte-for-byte semantically.
use super::*;
use ExportFormat::{ClashYaml as YAML, Json, ProxifierPpx as PPX, Toml};

fn extended() -> AppConfig {
    let mut cfg = profile();
    let rule = &mut cfg.rules[1];
    rule.cidrs = vec!["10.0.0.0/8".into(), "192.168.*.*".into()];
    rule.match_any_host = true;
    rule.udp_action = Some(RuleAction::Block);
    rule.via_nic = Some("wan2".into());
    cfg
}

#[test]
fn foreign_exports_reject_each_unrepresentable_rule_feature() {
    for format in [PPX, YAML] {
        for mutate in [
            (|r: &mut RoutingRule| r.via_nic = Some("wan2".into())) as fn(&mut RoutingRule),
            |r| r.udp_action = Some(RuleAction::Block),
            |r| {
                r.cidrs = vec!["10.0.0.0/8".into()];
                r.match_any_host = true;
            },
            |r| r.cidrs = vec!["127.0.0.1".into()],
            |r| r.cidrs = vec!["10.0.0.1-10.0.0.9".into()],
            |r| r.cidrs = vec!["192.168.*.*".into()],
        ] {
            let mut cfg = profile();
            mutate(&mut cfg.rules[1]);
            let error = export_config_string(&cfg, format).unwrap_err();
            let text = format!("{error:#}");
            assert!(text.contains("外部格式无法表示"), "{format:?}: {text}");
            // Adapter ids and address text must not leak into the diagnostic.
            assert!(!text.contains("wan2"), "{text}");
            assert!(!text.contains("127.0.0.1"), "{text}");
            assert!(!text.contains("10.0.0.1-10.0.0.9"), "{text}");
        }
    }
    // Strict CIDRs and plain domains still export (one host field per rule,
    // matching the pre-existing foreign-format subset).
    let mut cfg = profile();
    cfg.rules[1].domains = vec![];
    cfg.rules[1].cidrs = vec!["10.0.0.0/8".into()];
    assert!(export_config_string(&cfg, PPX).is_ok());
    assert!(export_config_string(&cfg, YAML).is_ok());
}

#[test]
fn imported_foreign_rules_keep_extended_fields_at_defaults() {
    for format in [PPX, YAML] {
        let text = export_config_string(&profile(), format).unwrap();
        let imported = import_config_from_str(&text, format).unwrap();
        for rule in &imported.rules {
            assert!(rule.via_nic.is_none());
            assert!(rule.udp_action.is_none());
            assert!(!rule.match_any_host);
        }
    }
}

#[test]
fn native_formats_round_trip_extended_rule_fields() {
    let cfg = extended();
    for format in [Toml, Json] {
        let text = export_config_string(&cfg, format).unwrap();
        assert!(text.contains("via_nic"), "{format:?}");
        assert!(text.contains("udp_action"), "{format:?}");
        assert!(text.contains("match_any_host"), "{format:?}");
        let imported = import_config_from_str(&text, format).unwrap();
        let rule = &imported.rules[1];
        assert_eq!(rule.via_nic.as_deref(), Some("wan2"));
        assert_eq!(rule.udp_action, Some(RuleAction::Block));
        assert!(rule.match_any_host);
        assert_eq!(rule.cidrs, ["10.0.0.0/8", "192.168.*.*"]);
    }
}

#[test]
fn profiles_without_new_fields_serialize_identically_to_before() {
    for format in [Toml, Json] {
        let text = export_config_string(&profile(), format).unwrap();
        for key in ["via_nic", "udp_action", "match_any_host"] {
            assert!(!text.contains(key), "{format:?} leaked {key}");
        }
    }
    // A minimal v1 profile without optional fields parses with defaults and
    // round-trips without gaining the omitted keys.
    let minimal = r#"schema_version = 1
[[rules]]
id = "old"
name = "Old"
enabled = true
priority = 1
processes = []
domains = []
cidrs = []
ports = []
protocol = "Any"
action = "Block"
"#;
    let cfg = import_config_from_str(minimal, Toml).unwrap();
    let rule = &cfg.rules[0];
    assert!(rule.via_nic.is_none() && rule.udp_action.is_none() && !rule.match_any_host);
    let text = export_config_string(&cfg, Toml).unwrap();
    assert!(
        !text.contains("via_nic")
            && !text.contains("udp_action")
            && !text.contains("match_any_host")
    );
    let again = import_config_from_str(&text, Toml).unwrap();
    assert_eq!(
        serde_json::to_value(&cfg.rules).unwrap(),
        serde_json::to_value(&again.rules).unwrap()
    );
}

#[test]
fn native_formats_carry_proxy_chains_and_foreign_formats_refuse_them() {
    let mut cfg = profile();
    cfg.proxy_chains.push(crate::ProxyChain {
        id: "chain-1".into(),
        name: "Alpha then Edge".into(),
        hops: vec!["p1".into(), "p2".into()],
        latency_ms: Some(80),
        healthy: true,
        ..Default::default()
    });
    cfg.rules[1].action = RuleAction::Proxy("chain-1".into());
    for format in [Toml, Json] {
        let text = export_config_string(&cfg, format).unwrap();
        let back = import_config_from_str(&text, format).unwrap();
        assert_eq!(back.proxy_chains.len(), 1, "{format:?}");
        assert_eq!(back.proxy_chains[0].hops, ["p1", "p2"]);
        // Probe results are session state and never travel with a file.
        assert_eq!(back.proxy_chains[0].latency_ms, None);
        assert!(!back.proxy_chains[0].healthy);
        assert_eq!(back.rules[1].action, RuleAction::Proxy("chain-1".into()));
    }
    for format in [PPX, YAML] {
        let text = format!("{:#}", export_config_string(&cfg, format).unwrap_err());
        assert!(text.contains("外部格式无法表示"), "{format:?}: {text}");
    }
    // A file without chains keeps writing no chain table at all.
    let plain = export_config_string(&profile(), Toml).unwrap();
    assert!(!plain.contains("proxy_chains"));
}

#[test]
fn foreign_import_resets_default_rule_policy_and_export_rejects_custom_default_policy() {
    let mut base = profile();
    base.default_rule_enabled = false;
    base.default_rule_priority = Some(500);

    let clash = "mode: rule\nrules:\n  - DOMAIN,example.com,DIRECT\n  - MATCH,REJECT\n";
    let imported = import_routing_into(&base, clash, YAML).unwrap();
    assert!(imported.default_rule_enabled);
    assert_eq!(imported.default_rule_priority, None);
    assert_eq!(imported.default_action, RuleAction::Block);

    let ppx = export_config_string(&profile(), PPX).unwrap();
    let imported_ppx = import_routing_into(&base, &ppx, PPX).unwrap();
    assert!(imported_ppx.default_rule_enabled);
    assert_eq!(imported_ppx.default_rule_priority, None);

    // Foreign formats cannot represent a disabled or re-prioritized default rule.
    for format in [PPX, YAML] {
        let mut disabled_default = profile();
        disabled_default.default_rule_enabled = false;
        assert!(export_config_string(&disabled_default, format).is_err());

        let mut elevated_default = profile();
        elevated_default.default_rule_priority = Some(50);
        assert!(export_config_string(&elevated_default, format).is_err());
    }
}

#[test]
fn foreign_export_rejects_per_node_dns_and_normalizes_fqdn_root_dots() {
    for format in [PPX, YAML] {
        let mut with_node_dns = profile();
        with_node_dns.proxies[0].dns = vec!["8.8.8.8".into()];
        let err = export_config_string(&with_node_dns, format).unwrap_err();
        assert_eq!(
            err.downcast_ref::<crate::issue::Issue>(),
            Some(&crate::issue::Issue::ExtendedExport)
        );
    }

    let mut fqdn_clash = profile();
    fqdn_clash.rules[1].domains = vec![
        "exact.test.".into(),
        ".example.org.".into(),
        "*keyword*.".into(),
    ];
    let yaml = export_config_string(&fqdn_clash, YAML).unwrap();
    assert!(yaml.contains("DOMAIN,exact.test,"));
    assert!(yaml.contains("DOMAIN-SUFFIX,example.org,"));
    assert!(yaml.contains("DOMAIN-KEYWORD,keyword,"));
    let back_yaml = import_config_from_str(&yaml, YAML).unwrap();
    assert!(back_yaml.rules.iter().any(|r| r.domains == ["exact.test"]));
    assert!(back_yaml
        .rules
        .iter()
        .any(|r| r.domains == [".example.org"]));
    assert!(back_yaml.rules.iter().any(|r| r.domains == ["*keyword*"]));

    let mut fqdn_ppx = profile();
    fqdn_ppx.rules[1].domains = vec!["exact.test.".into(), ".example.org.".into()];
    let ppx = export_config_string(&fqdn_ppx, PPX).unwrap();
    assert!(ppx.contains("<Targets>exact.test; example.org; *.example.org</Targets>"));
}
