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
        id: id.into(),
        name: name.into(),
        protocol: ProxyProtocol::Socks5,
        host: "192.0.2.1".into(),
        port: 1080,
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        supports_udp: true,
        bind_nic_id: None,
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
