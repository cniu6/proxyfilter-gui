use super::*;

#[test]
fn foreign_node_reordering_never_reassigns_history_or_changes_routes() {
    for format in [YAML, PPX] {
        let first = profile();
        let initial = export_config_string(&first, format).unwrap();
        let mut reversed = profile();
        reversed.proxies.reverse();
        let second = export_config_string(&reversed, format).unwrap();
        let cfg = import_config_from_str(&initial, format).unwrap();
        let standalone = import_config_from_str(&second, format).unwrap();
        let again = import_routing_into(&cfg, &second, format).unwrap();
        let totals = std::collections::HashMap::from([
            (cfg.proxies[0].id.clone(), 10),
            (cfg.proxies[1].id.clone(), 20),
        ]);
        for imported in [&again, &standalone] {
            assert_eq!(totals[&imported.proxies[0].id], 20);
            assert_eq!(totals[&imported.proxies[1].id], 10);
            assert_eq!(
                imported.default_action,
                RuleAction::Proxy(cfg.proxies[0].id.clone())
            );
            assert_eq!(
                imported.rules[0].action,
                RuleAction::Proxy(cfg.proxies[1].id.clone())
            );
        }
        let from_existing = import_routing_into(&first, &second, format).unwrap();
        assert_eq!(from_existing.proxies[0].id, "p2");
        assert_eq!(from_existing.proxies[1].id, "p1");
        assert_eq!(from_existing.default_action, RuleAction::Proxy("p1".into()));
    }
}

#[test]
fn replaced_endpoints_cannot_claim_old_or_already_occupied_ids() {
    for format in [YAML, PPX] {
        let mut changed = profile();
        changed.proxies[0].port = 9988;
        let raw = export_config_string(&changed, format).unwrap();
        let first = import_config_from_str(&raw, format).unwrap();
        let mut old = profile();
        // This profile already used the would-be generated ID for a different endpoint.
        old.proxies[0].id = first.proxies[0].id.clone();
        old.default_action = RuleAction::Proxy(old.proxies[0].id.clone());
        let new = import_routing_into(&old, &raw, format).unwrap();
        assert_ne!(new.proxies[0].id, old.proxies[0].id);
        assert_eq!(new.proxies[1].id, old.proxies[1].id);
        assert_eq!(
            new.default_action,
            RuleAction::Proxy(new.proxies[0].id.clone())
        );
        let again = import_routing_into(&new, &raw, format).unwrap();
        assert_eq!(again.proxies[0].id, new.proxies[0].id);
    }
}

#[test]
fn unlabelled_ppx_nodes_keep_history_after_renumbering() {
    let raw = r#"<ProxifierProfile><ProxyList>
        <Proxy id="1" type="SOCKS5"><Address>a.test</Address><Port>1080</Port></Proxy>
        <Proxy id="2" type="SOCKS5"><Address>b.test</Address><Port>1080</Port></Proxy>
        </ProxyList><RuleList><Rule enabled="true"><Action type="Proxy">1</Action></Rule></RuleList></ProxifierProfile>"#;
    let first = import_config_from_str(raw, PPX).unwrap();
    let swapped = raw
        .replace("id=\"2\"", "id=\"11\"")
        .replace("id=\"1\"", "id=\"2\"")
        .replace(">1</Action>", ">2</Action>");
    let second = import_routing_into(&first, &swapped, PPX).unwrap();
    assert_eq!(first.proxies[0].id, second.proxies[0].id);
    assert_eq!(first.proxies[1].id, second.proxies[1].id);
    assert_eq!(first.default_action, second.default_action);
    // Proxifier allows the same server twice; both ids route to one node.
    let (same, notes) =
        import_routing_with_notes(&AppConfig::default(), &raw.replace("b.test", "a.test"), PPX)
            .unwrap();
    assert_eq!(same.proxies.len(), 1);
    assert!(notes.contains(&ImportNote::ProxyMerged { proxy: 2, into: 1 }));
}
