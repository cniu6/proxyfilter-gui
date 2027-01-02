use super::*;
use crate::model::{
    normalize_group, parse_tags, valid_group, valid_tags, ProxyGroupStrategy, ProxyProtocol,
    RuleAction, TransportProtocol,
};
use std::sync::atomic::{AtomicUsize, Ordering};

fn gen() -> impl Fn(&str) -> String {
    let seq = AtomicUsize::new(100);
    move |prefix: &str| format!("{prefix}-{}", seq.fetch_add(1, Ordering::Relaxed))
}

fn sample_node(id: &str, name: &str) -> ProxyNode {
    ProxyNode {
        ipsec_psk: None,
        id: id.into(),
        name: name.into(),
        protocol: ProxyProtocol::Socks5,
        host: "192.0.2.1".into(),
        port: 1080,
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        tls_fragment: false,
        supports_udp: true,
        bind_nic_id: None,
        dns: Vec::new(),
        tags: vec!["lan".into(), "fast".into()],
        latency_ms: Some(42),
        healthy: true,
    }
}

fn sample_rule(id: &str, name: &str, group: Option<&str>, tags: &[&str]) -> RoutingRule {
    RoutingRule {
        id: id.into(),
        name: name.into(),
        enabled: true,
        priority: 100,
        processes: vec!["app.exe".into()],
        domains: vec![".example.com".into()],
        cidrs: vec![],
        ports: vec!["443".into()],
        protocol: TransportProtocol::Any,
        action: RuleAction::Direct,
        via_nic: None,
        nic_missing_policy: Default::default(),
        udp_action: None,
        udp_egress: None,
        match_any_host: false,
        group: group.map(str::to_owned),
        tags: tags.iter().map(|s| (*s).to_owned()).collect(),
        hit_count: 99,
    }
}

#[test]
fn group_and_tag_helpers_normalize_and_enforce_bounds() {
    assert_eq!(normalize_group("  AI  "), Some("AI".into()));
    assert_eq!(normalize_group("   "), None);
    assert_eq!(
        parse_tags(" Work; work, 办公；低延迟， "),
        vec!["Work", "办公", "低延迟"]
    );
    assert!(valid_group("AI"));
    assert!(!valid_group(" AI"));
    assert!(!valid_group("bad\nname"));
    assert!(valid_tags(&["a".into(), "b".into()]));
    assert!(!valid_tags(&["a".into(), "A".into()]));
    assert!(!valid_tags(&vec!["x".into(); 17]));
}

#[test]
fn rules_batch_roundtrips_toml_and_json_and_strips_hits() {
    let rules = vec![
        sample_rule("r1", "Rule 1", Some("Work"), &["corp", "tls"]),
        sample_rule("r2", "Rule 2", Some("Work"), &["tls"]),
    ];
    let toml_text = export_rules_batch(&rules).unwrap();
    let parsed_toml = parse_rules_batch(&toml_text).unwrap();
    assert_eq!(parsed_toml.len(), 2);
    assert_eq!(parsed_toml[0].group.as_deref(), Some("Work"));
    assert_eq!(parsed_toml[0].tags, vec!["corp", "tls"]);
    assert_eq!(parsed_toml[0].hit_count, 0);

    let summary = summarize_rules_batch(&parsed_toml);
    assert_eq!(
        summary,
        RulesBatchSummary {
            rules: 2,
            groups: 1,
            tags: 2,
        }
    );

    let json_array = serde_json::to_string(&rules).unwrap();
    let parsed_json = parse_rules_batch(&json_array).unwrap();
    assert_eq!(parsed_json.len(), 2);
    assert_eq!(parsed_json[1].group.as_deref(), Some("Work"));

    let mut cfg = AppConfig::default();
    cfg.rules.push(sample_rule("r1", "Existing", None, &[]));
    let added = apply_rules_batch(&mut cfg, parsed_toml, BatchImportMode::Append, gen()).unwrap();
    assert_eq!(added, 2);
    assert_eq!(cfg.rules.len(), 3);
    assert_ne!(cfg.rules[1].id, "r1");
    assert_eq!(cfg.rules[1].id, "rule-100");
}

#[test]
fn proxies_batch_remaps_colliding_ids_preserving_group_and_chain_links() {
    let node = sample_node("n1", "HK");
    let group = ProxyGroup {
        id: "g1".into(),
        name: "Auto".into(),
        strategy: ProxyGroupStrategy::Manual,
        members: vec!["n1".into()],
        selected_member: Some("n1".into()),
        ..Default::default()
    };
    let chain = ProxyChain {
        id: "c1".into(),
        name: "Relay".into(),
        hops: vec!["n1".into(), "g1".into()],
        notes: String::new(),
        latency_ms: Some(15),
        healthy: true,
    };
    let text = export_proxies_batch(std::slice::from_ref(&node), &[group], &[chain]).unwrap();
    let parsed = parse_proxies_batch(&text).unwrap();
    assert_eq!(parsed.proxies[0].tags, vec!["lan", "fast"]);
    assert!(parsed.proxies[0].latency_ms.is_none());
    assert!(!parsed.proxies[0].healthy);
    assert!(!parsed.proxy_chains[0].healthy);

    let mut cfg = AppConfig::default();
    cfg.proxies.push(node);
    let count = apply_proxies_batch(&mut cfg, parsed, BatchImportMode::Append, gen()).unwrap();
    assert_eq!(count, 3);
    let new_node_id = &cfg.proxies[1].id;
    assert_ne!(new_node_id, "n1");
    assert_eq!(cfg.proxy_groups[0].members, vec![new_node_id.clone()]);
    assert_eq!(
        cfg.proxy_groups[0].selected_member.as_deref(),
        Some(new_node_id.as_str())
    );
    assert_eq!(cfg.proxy_chains[0].hops[0], *new_node_id);
    assert_eq!(cfg.proxy_chains[0].hops[1], cfg.proxy_groups[0].id);
}

#[test]
fn batch_rejects_empty_unknown_fields_and_dangling_replace() {
    assert!(parse_rules_batch("   ").is_err());
    assert!(parse_rules_batch("bogus_field = 123").is_err());
    assert!(parse_proxies_batch("{}").is_err());
    assert!(parse_proxies_batch(r#"{"unknown": []}"#).is_err());

    let mut cfg = AppConfig::default();
    cfg.proxies.push(sample_node("n1", "HK"));
    cfg.default_action = RuleAction::Proxy("n1".into());
    let replacement = ProxiesBatch {
        proxies: vec![sample_node("n2", "JP")],
        ..Default::default()
    };
    assert!(apply_proxies_batch(&mut cfg, replacement, BatchImportMode::Replace, gen()).is_err());
}

#[test]
fn rules_batch_replace_preserves_order_and_rejects_invalid_without_mutation() {
    let mut cfg = AppConfig::default();
    cfg.rules
        .push(sample_rule("old", "Old", Some("Legacy"), &["keep"]));
    let snapshot = serde_json::to_value(&cfg.rules).unwrap();

    let bad = vec![sample_rule("b1", "BadGroup", Some(" leading"), &[])];
    assert!(apply_rules_batch(&mut cfg, bad, BatchImportMode::Replace, gen()).is_err());
    assert_eq!(serde_json::to_value(&cfg.rules).unwrap(), snapshot);

    let next = vec![
        sample_rule("r1", "First", Some("AI"), &["fast"]),
        sample_rule("r2", "Second", Some("AI"), &["tls"]),
    ];
    let count = apply_rules_batch(&mut cfg, next, BatchImportMode::Replace, gen()).unwrap();
    assert_eq!(count, 2);
    assert_eq!(
        cfg.rules
            .iter()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>(),
        vec!["First", "Second"]
    );
}

#[test]
fn proxies_batch_replace_validates_refs_and_toml_roundtrips_tags() {
    let n1 = sample_node("n1", "HK");
    let g1 = ProxyGroup {
        id: "g1".into(),
        name: "Auto".into(),
        strategy: ProxyGroupStrategy::Manual,
        members: vec!["n1".into()],
        selected_member: Some("n1".into()),
        ..Default::default()
    };
    let toml_text =
        export_proxies_batch(std::slice::from_ref(&n1), std::slice::from_ref(&g1), &[]).unwrap();
    let parsed = parse_proxies_batch(&toml_text).unwrap();
    assert_eq!(parsed.proxies[0].tags, vec!["lan", "fast"]);
    assert_eq!(parsed.proxy_groups[0].members, vec!["n1"]);

    let mut cfg = AppConfig::default();
    cfg.proxies.push(n1);
    let bad_group = ProxyGroup {
        id: "g-bad".into(),
        name: "Broken".into(),
        members: vec!["missing-node".into()],
        ..Default::default()
    };
    let before = serde_json::to_value(&cfg.proxies).unwrap();
    assert!(apply_proxies_batch(
        &mut cfg,
        ProxiesBatch {
            proxies: vec![sample_node("n2", "JP")],
            proxy_groups: vec![bad_group],
            ..Default::default()
        },
        BatchImportMode::Replace,
        gen(),
    )
    .is_err());
    assert_eq!(serde_json::to_value(&cfg.proxies).unwrap(), before);

    let count = apply_proxies_batch(&mut cfg, parsed, BatchImportMode::Replace, gen()).unwrap();
    assert_eq!(count, 2);
    assert_eq!(cfg.proxies[0].name, "HK");
    assert_eq!(cfg.proxy_groups[0].name, "Auto");
}

#[test]
fn batch_parsers_reject_corrupt_toml_duplicate_ids_and_bad_group_tags() {
    assert!(parse_rules_batch("[[rules]\nbroken = [").is_err());
    assert!(parse_proxies_batch("[[proxies]\nbroken = [").is_err());

    let dup_rules = vec![
        sample_rule("dup", "One", None, &[]),
        sample_rule("dup", "Two", None, &[]),
    ];
    let dup_text = export_rules_batch(&dup_rules).unwrap();
    let parsed_dup = parse_rules_batch(&dup_text).unwrap();
    let mut cfg = AppConfig::default();
    assert!(apply_rules_batch(&mut cfg, parsed_dup, BatchImportMode::Append, gen()).is_err());
    assert!(cfg.rules.is_empty());

    let bad_group_json =
        serde_json::to_string(&[sample_rule("g", "Bad", Some("a\nb"), &[])]).unwrap();
    let parsed_bad_group = parse_rules_batch(&bad_group_json).unwrap();
    assert!(apply_rules_batch(&mut cfg, parsed_bad_group, BatchImportMode::Append, gen()).is_err());
    assert!(cfg.rules.is_empty());

    let bad_tags_json =
        serde_json::to_string(&[sample_rule("t", "Bad", None, &["dup", "DUP"])]).unwrap();
    let parsed_bad_tags = parse_rules_batch(&bad_tags_json).unwrap();
    assert!(apply_rules_batch(&mut cfg, parsed_bad_tags, BatchImportMode::Append, gen()).is_err());
    assert!(cfg.rules.is_empty());
}

#[test]
fn batch_parsers_reject_unknown_inner_fields() {
    let bad_rule_json = r#"[{"id":"r1","name":"Bad","enabled":true,"priority":1,"action":"Direct","udp_acton":"Block"}]"#;
    assert!(parse_rules_batch(bad_rule_json).is_err());

    let bad_rule_obj = r#"{"rules":[{"id":"r1","name":"Bad","enabled":true,"priority":1,"action":"Direct","unknown_flag":true}]}"#;
    assert!(parse_rules_batch(bad_rule_obj).is_err());

    let bad_rule_toml = r#"
[[rules]]
id = "r1"
name = "Bad"
enabled = true
priority = 1
action = "Direct"
match_any_hosts = true
"#;
    assert!(parse_rules_batch(bad_rule_toml).is_err());

    let bad_proxy_json = r#"[{"id":"n1","name":"Bad","protocol":"https","host":"127.0.0.1","port":443,"tls_skip_verfy":true}]"#;
    assert!(parse_proxies_batch(bad_proxy_json).is_err());

    let bad_proxy_toml = r#"
[[proxies]]
id = "n1"
name = "Bad"
protocol = "https"
host = "127.0.0.1"
port = 443
tls_skip_verfy = true
"#;
    assert!(parse_proxies_batch(bad_proxy_toml).is_err());
}

#[test]
fn replace_clears_elevated_default_priority_and_append_remaps_multiple_defaults() {
    let mut cfg = AppConfig {
        default_rule_priority: Some(20),
        ..Default::default()
    };
    let imported = vec![sample_rule("r1", "Low", None, &[])];
    apply_rules_batch(&mut cfg, imported, BatchImportMode::Replace, gen()).unwrap();
    assert_eq!(cfg.default_rule_priority, None);

    let defaults = vec![
        sample_rule(DEFAULT_RULE_ID, "D1", None, &[]),
        sample_rule(DEFAULT_RULE_ID, "D2", None, &[]),
    ];
    assert_eq!(
        apply_rules_batch(&mut cfg, defaults, BatchImportMode::Append, gen()).unwrap(),
        2
    );
    assert_eq!(cfg.rules.len(), 3);
    assert!(cfg.rules.iter().all(|r| r.id != DEFAULT_RULE_ID));
}

/// What "copy selected" writes must paste back as the same rules, whatever
/// their exit is: Ctrl+V on the rules page relies on it.
#[test]
fn copied_rules_paste_back_unchanged_beside_the_originals() {
    let node = sample_node("n1", "HK");
    let mut apps = sample_rule("r1", "Weixin", None, &[]);
    apps.processes = vec!["Weixin.exe".into(), "crashpad_handler.exe".into()];
    apps.domains = vec![];
    apps.ports = vec![];
    let mut proxied = sample_rule("r2", "浏览器", Some("常用"), &["办公"]);
    proxied.action = RuleAction::Proxy("n1".into());
    proxied.udp_action = Some(RuleAction::Block);
    proxied.enabled = false;

    let mut cfg = AppConfig::default();
    cfg.proxies.push(node);
    cfg.rules = vec![apps, proxied];
    let text = export_rules_batch(&cfg.rules).unwrap();

    let pasted = parse_rules_batch(&text).unwrap();
    let added = apply_rules_batch(&mut cfg, pasted, BatchImportMode::Append, gen()).unwrap();
    assert_eq!(added, 2);
    let body = |rule: &RoutingRule| {
        let mut rule = rule.clone();
        rule.id.clear();
        rule.priority = 0;
        rule.hit_count = 0;
        serde_json::to_value(&rule).unwrap()
    };
    assert_eq!(body(&cfg.rules[2]), body(&cfg.rules[0]));
    assert_eq!(body(&cfg.rules[3]), body(&cfg.rules[1]));
    assert!(cfg.rules[2].id != "r1" && cfg.rules[3].id != "r2");
}
