use super::*;
use crate::model::NicMissingPolicy;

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
fn ambiguous_numeric_ppx_targets_skip_the_rule_instead_of_widening_it() {
    let raw = r#"<ProxifierProfile><ProxyList><Proxy id="1" type="SOCKS5"><Address>a.test</Address><Port>1080</Port></Proxy></ProxyList><RuleList>
        <Rule enabled="true"><Name>R</Name><Applications>app.exe</Applications><Targets>target</Targets><Ports>443</Ports><Action type="Proxy">1</Action></Rule>
        <Rule enabled="true"><Action type="Direct"/></Rule></RuleList></ProxifierProfile>"#;
    for target in [
        "192.0.2.1-15",
        "192.0.2.300",
        "192.0.2",
        "0xc0000205",
        "0xc0.0.2.5",
        "3221225989",
        "192.0.2.5.",
    ] {
        let (cfg, notes) =
            import_routing_with_notes(&AppConfig::default(), &raw.replace("target", target), PPX)
                .unwrap();
        // Never imported as a domain and never as a rule without targets.
        assert!(cfg.rules.is_empty(), "{target}");
        assert!(notes.contains(&ImportNote::RuleWouldWiden {
            rule: 1,
            name: "R".into()
        }));
        assert!(notes.contains(&ImportNote::EntrySkipped {
            rule: 1,
            name: "R".into(),
            entry: target.into()
        }));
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
    // Ranges and wildcards are native address entries.
    for (target, stored) in [
        ("192.0.2.1-192.0.2.15", "192.0.2.1-192.0.2.15"),
        ("10.2.102.*", "10.2.102.*"),
        ("192.168.*.*", "192.168.*.*"),
    ] {
        let cfg = import_config_from_str(&raw.replace("target", target), PPX).unwrap();
        assert_eq!(cfg.rules[0].cidrs, [stored]);
        assert!(cfg.rules[0].domains.is_empty());
    }
}

#[test]
fn broken_ppx_parts_fail_the_file_or_are_listed_never_rerouted() {
    let text = export_config_string(&profile(), PPX).unwrap();
    // Structure errors still reject the whole file.
    for (before, after) in [
        ("id=\"101\"", "id=\"100\""),
        (
            "<ProxyList>",
            "<ProxyList><Password>private-value</Password>",
        ),
        ("<RuleList>", "<Unknown/><RuleList>"),
        ("<RuleList>", "<RuleList/><RuleList>"),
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
    // A broken rule is skipped and listed; the others keep their exact routes.
    for (before, after) in [
        (">101</Action>", ">99</Action>"),
        (">101</Action>", "></Action>"),
        ("type=\"Proxy\"", "type=\"Chain\""),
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
    ] {
        let invalid = text.replacen(before, after, 1);
        assert_ne!(text, invalid);
        let (cfg, notes) = import_routing_with_notes(&AppConfig::default(), &invalid, PPX).unwrap();
        assert!(
            notes
                .iter()
                .any(|n| matches!(n, ImportNote::RuleSkipped { .. })),
            "{after}"
        );
        assert_eq!(cfg.rules.len(), 1, "{after}");
        // The surviving rule and the default still point where the file says.
        assert_eq!(
            cfg.default_action,
            RuleAction::Proxy(cfg.proxies[0].id.clone())
        );
        for r in &cfg.rules {
            assert!(
                matches!(&r.action, RuleAction::Block)
                    || r.action == RuleAction::Proxy(cfg.proxies[1].id.clone())
            );
        }
    }
    // An unreadable proxy is listed, and every rule that uses it is skipped.
    for (before, after) in [
        ("SOCKS5", "HTTPS+TLS"),
        ("<Port>1080</Port>", "<Port>bad</Port>"),
    ] {
        let invalid = text.replacen(before, after, 1);
        let (cfg, notes) = import_routing_with_notes(&AppConfig::default(), &invalid, PPX).unwrap();
        assert!(notes
            .iter()
            .any(|n| matches!(n, ImportNote::ProxySkipped { .. })));
        assert!(cfg
            .rules
            .iter()
            .all(|r| !matches!(&r.action, RuleAction::Proxy(id) if !cfg.proxies.iter().any(|p| &p.id == id))));
    }
}

#[test]
fn proxifier_layout_imports_rule_by_rule_with_a_report() {
    let raw = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<ProxifierProfile version="102" platform="Windows" product_id="0" product_minver="400">
  <Options><Resolve><AutoModeDetection enabled="true"/></Resolve><Udp mode="mode_bypass"/></Options>
  <ProxyList>
    <Proxy id="100" type="SOCKS5"><Options>48</Options><Port>10808</Port><Address>127.0.0.1</Address></Proxy>
    <Proxy id="101" type="SOCKS5"><Options>48</Options><Port>10808</Port><Address>127.0.0.1</Address></Proxy>
  </ProxyList>
  <ChainList/>
  <RuleList>
    <Rule enabled="true"><Action type="Direct"/><Targets>localhost; 127.0.0.1; %ComputerName%; ::1</Targets><Name>Localhost</Name></Rule>
    <Rule enabled="true" interfaceId="{91CC51EB-D4B1-41F5-A758-3A8D9CC232C6}" skipIfInterfaceDown="false"><Action type="Direct"/><Applications>qq.exe;"lm studio.exe";</Applications><Name>Wired</Name></Rule>
    <Rule enabled="true"><Action type="Proxy">101</Action><Targets>*.openai.com;10.2.102.*</Targets><Name>Sites</Name></Rule>
    <Rule enabled="false"><Action type="Block"/><Name>------------</Name></Rule>
    <Rule enabled="true"><Action type="Proxy">100</Action><Targets>accounts.google.com.*;*.google.co.*</Targets><Name>Odd</Name></Rule>
    <Rule enabled="true" interfaceId="{FFF4C3DC-7FD4-4931-AAEB-83B8107F9054}" skipIfInterfaceDown="false"><Action type="Direct"/><Name>Fallback WIFI</Name></Rule>
    <Rule enabled="true"><Action type="Direct"/><Targets>after.test</Targets><Name>After</Name></Rule>
    <Rule enabled="true"><Action type="Direct"/><Name>Default</Name></Rule>
  </RuleList>
</ProxifierProfile>"#;
    let (cfg, notes) = import_routing_with_notes(&AppConfig::default(), raw, PPX).unwrap();
    assert_eq!(cfg.proxies.len(), 1, "identical proxies are merged");
    let names: Vec<&str> = cfg.rules.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        names,
        ["Localhost", "Wired", "Sites", "------------", "After"]
    );
    let local = &cfg.rules[0];
    assert!(local.match_any_host);
    assert_eq!(local.domains, ["localhost"]);
    assert_eq!(local.cidrs, ["127.0.0.1/32", "::1/128"]);
    let wired = &cfg.rules[1];
    assert_eq!(wired.processes, ["qq.exe", "lm studio.exe"]);
    assert_eq!(
        wired.action,
        RuleAction::DirectNic("{91CC51EB-D4B1-41F5-A758-3A8D9CC232C6}".into())
    );
    assert_eq!(wired.nic_missing_policy, NicMissingPolicy::Block);
    let sites = &cfg.rules[2];
    assert_eq!(sites.action, RuleAction::Proxy(cfg.proxies[0].id.clone()));
    assert_eq!(sites.domains, [".openai.com"]);
    assert_eq!(sites.cidrs, ["10.2.102.*"]);
    assert!(!cfg.rules[3].enabled);
    assert!(!cfg.rules[4].enabled, "unreachable after the catch-all");
    assert_eq!(
        cfg.default_action,
        RuleAction::DirectNic("{FFF4C3DC-7FD4-4931-AAEB-83B8107F9054}".into())
    );
    for expected in [
        ImportNote::GlobalOptionsSkipped,
        ImportNote::ProxyOptionsIgnored { proxy: 100 },
        ImportNote::ProxyMerged {
            proxy: 101,
            into: 100,
        },
        ImportNote::EntrySkipped {
            rule: 1,
            name: "Localhost".into(),
            entry: "%ComputerName%".into(),
        },
        ImportNote::SuffixAddsApex {
            rule: 3,
            name: "Sites".into(),
            domain: "openai.com".into(),
        },
        ImportNote::RuleWouldWiden {
            rule: 5,
            name: "Odd".into(),
        },
        ImportNote::CatchAllAsDefault {
            rule: 6,
            name: "Fallback WIFI".into(),
        },
        ImportNote::AfterCatchAll {
            rule: 7,
            name: "After".into(),
        },
        ImportNote::AfterCatchAll {
            rule: 8,
            name: "Default".into(),
        },
    ] {
        assert!(notes.contains(&expected), "{expected:?} in {notes:?}");
    }
}

#[test]
fn ppx_review_regressions_keep_per_rule_import_and_reject_skipped_duplicates() {
    // 1. A skipped proxy still claims its numeric ID, so reusing it fails with PpxDuplicate.
    let dup = r#"<ProxifierProfile version="102">
  <ProxyList>
    <Proxy id="100" type="SOCKS5"><Address>127.0.0.1</Address><Port>bad</Port></Proxy>
    <Proxy id="100" type="SOCKS5"><Address>127.0.0.1</Address><Port>1080</Port></Proxy>
  </ProxyList>
  <RuleList><Rule enabled="true"><Action type="Direct"/></Rule></RuleList>
</ProxifierProfile>"#;
    let err = import_routing_with_notes(&AppConfig::default(), dup, ExportFormat::ProxifierPpx)
        .unwrap_err();
    assert_eq!(err.downcast_ref::<Issue>(), Some(&Issue::PpxDuplicate));

    // 2. Trailing path separators skip only the bad application entry, IPv6 a-b ranges
    //    are preserved, catch-all Proxy rules report dropped interfaceId/skipIfInterfaceDown,
    //    and aggregate prefixes above MAX_RULE_NETS skip excess entries instead of failing.
    let mut excess = String::new();
    for i in 0..9 {
        excess.push_str(&format!("10.{i}.0.1-10.{i}.1.240;"));
    }
    let xml = format!(
        r#"<ProxifierProfile version="102">
  <ProxyList>
    <Proxy id="10" type="SOCKS5"><Address>127.0.0.1</Address><Port>1080</Port></Proxy>
  </ProxyList>
  <RuleList>
    <Rule enabled="true"><Name>Apps</Name><Applications>C:\Bad\;good.exe</Applications><Action type="Direct"/></Rule>
    <Rule enabled="true"><Name>V6Range</Name><Targets>2001:db8::1-2001:db8::ff</Targets><Action type="Proxy">10</Action></Rule>
    <Rule enabled="true"><Name>BigNets</Name><Targets>{excess}</Targets><Action type="Direct"/></Rule>
    <Rule enabled="true" interfaceId="{{11111111-1111-1111-1111-111111111111}}" skipIfInterfaceDown="true"><Name>Default</Name><Action type="Proxy">10</Action></Rule>
  </RuleList>
</ProxifierProfile>"#
    );
    let (cfg, notes) =
        import_routing_with_notes(&AppConfig::default(), &xml, ExportFormat::ProxifierPpx).unwrap();
    assert_eq!(cfg.rules.len(), 3);
    assert_eq!(cfg.rules[0].processes, vec!["good.exe"]);
    assert_eq!(cfg.rules[1].cidrs, vec!["2001:db8::1-2001:db8::ff"]);
    assert!(notes.contains(&ImportNote::EntrySkipped {
        rule: 1,
        name: "Apps".into(),
        entry: "C:\\Bad\\".into(),
    }));
    assert!(notes.contains(&ImportNote::EntrySkipped {
        rule: 4,
        name: "Default".into(),
        entry: "interfaceId={11111111-1111-1111-1111-111111111111}".into(),
    }));
    assert!(notes.contains(&ImportNote::EntrySkipped {
        rule: 4,
        name: "Default".into(),
        entry: "skipIfInterfaceDown=true".into(),
    }));
    assert!(!notes.iter().any(|n| matches!(
        n,
        ImportNote::AdapterBound { rule: 4, .. } | ImportNote::AdapterFallback { rule: 4, .. }
    )));
}

#[test]
fn ppx_deduplicates_bracketed_and_bare_ipv6_servers() {
    let xml = r#"<ProxifierProfile version="102">
  <ProxyList>
    <Proxy id="1" type="SOCKS5"><Address>::1</Address><Port>1080</Port><Label>Loop</Label></Proxy>
    <Proxy id="2" type="SOCKS5"><Address>[::1]</Address><Port>1080</Port><Label>Loop</Label></Proxy>
  </ProxyList>
  <RuleList>
    <Rule enabled="true"><Name>R</Name><Applications>app.exe</Applications><Action type="Proxy">2</Action></Rule>
    <Rule enabled="true"><Action type="Direct"/></Rule>
  </RuleList>
</ProxifierProfile>"#;
    let (cfg, notes) =
        import_routing_with_notes(&AppConfig::default(), xml, ExportFormat::ProxifierPpx).unwrap();
    assert_eq!(cfg.proxies.len(), 1);
    assert_eq!(cfg.proxies[0].host, "::1");
    assert!(notes.contains(&ImportNote::ProxyMerged { proxy: 2, into: 1 }));
    assert_eq!(
        cfg.rules[0].action,
        RuleAction::Proxy(cfg.proxies[0].id.clone())
    );
}

#[test]
fn ppx_skips_zero_port_or_invalid_host_proxies_instead_of_aborting_file() {
    let xml = r#"<ProxifierProfile version="102">
  <ProxyList>
    <Proxy id="1" type="SOCKS5"><Address>0.0.0.0</Address><Port>1080</Port></Proxy>
    <Proxy id="2" type="SOCKS5"><Address>a.test</Address><Port>0</Port></Proxy>
    <Proxy id="3" type="SOCKS5"><Address>good.test</Address><Port>1080</Port></Proxy>
  </ProxyList>
  <RuleList>
    <Rule enabled="true"><Name>BadRef1</Name><Applications>a.exe</Applications><Action type="Proxy">1</Action></Rule>
    <Rule enabled="true"><Name>BadRef2</Name><Applications>b.exe</Applications><Action type="Proxy">2</Action></Rule>
    <Rule enabled="true"><Name>GoodRef</Name><Applications>c.exe</Applications><Action type="Proxy">3</Action></Rule>
    <Rule enabled="true"><Action type="Direct"/></Rule>
  </RuleList>
</ProxifierProfile>"#;
    let (cfg, notes) =
        import_routing_with_notes(&AppConfig::default(), xml, ExportFormat::ProxifierPpx).unwrap();
    assert_eq!(cfg.proxies.len(), 1);
    assert_eq!(cfg.proxies[0].host, "good.test");
    assert_eq!(cfg.rules.len(), 1);
    assert_eq!(cfg.rules[0].name, "GoodRef");
    assert!(notes
        .iter()
        .any(|n| matches!(n, ImportNote::ProxySkipped { proxy: 1, .. })));
    assert!(notes
        .iter()
        .any(|n| matches!(n, ImportNote::ProxySkipped { proxy: 2, .. })));
}
