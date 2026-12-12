use super::*;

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
