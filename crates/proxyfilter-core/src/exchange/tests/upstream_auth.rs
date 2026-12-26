//! Credentials, cipher and TLS fields through Clash YAML and Proxifier PPX.
use super::*;
use crate::ShadowsocksCipher;

fn with_auth(cfg: &mut AppConfig) {
    cfg.proxies[0].protocol = ProxyProtocol::Http;
    cfg.proxies[0].username = Some("alice".into());
    cfg.proxies[0].password = Some("p&ss *w0rd! #1: \"q\" 'x'".into());
    cfg.proxies[1].protocol = ProxyProtocol::Socks4a;
    cfg.proxies[1].username = Some("ident".into());
}

#[test]
fn clash_and_ppx_round_trip_usernames_and_passwords_exactly() {
    for format in [YAML, PPX] {
        let mut cfg = profile();
        with_auth(&mut cfg);
        let text = export_config_string(&cfg, format).unwrap();
        let back = import_config_from_str(&text, format).unwrap();
        assert_eq!(back.proxies[0].username, cfg.proxies[0].username);
        assert_eq!(back.proxies[0].password, cfg.proxies[0].password);
        assert_eq!(back.proxies[0].protocol, ProxyProtocol::Http);
        assert_eq!(back.proxies[1].protocol, ProxyProtocol::Socks4a);
        assert_eq!(back.proxies[1].username.as_deref(), Some("ident"));
        assert_eq!(back.proxies[1].password, None);
    }
}

#[test]
fn clash_maps_ss_cipher_tls_and_skip_verify_both_ways() {
    let mut cfg = profile();
    cfg.proxies[0].protocol = ProxyProtocol::Shadowsocks;
    cfg.proxies[0].cipher = Some(ShadowsocksCipher::Chacha20IetfPoly1305);
    cfg.proxies[0].password = Some("123456".into());
    cfg.proxies[0].supports_udp = true;
    cfg.proxies[1].protocol = ProxyProtocol::Https;
    cfg.proxies[1].tls_skip_verify = true;
    cfg.proxies[1].username = Some("u".into());
    cfg.proxies[1].password = Some("p".into());
    let text = export_config_string(&cfg, YAML).unwrap();
    assert!(text.contains("type: ss") && text.contains("cipher: chacha20-ietf-poly1305"));
    assert!(text.contains("tls: true") && text.contains("skip-cert-verify: true"));
    let back = import_config_from_str(&text, YAML).unwrap();
    assert_eq!(back.proxies[0].protocol, ProxyProtocol::Shadowsocks);
    assert_eq!(back.proxies[0].cipher, cfg.proxies[0].cipher);
    assert_eq!(back.proxies[0].password.as_deref(), Some("123456"));
    assert!(back.proxies[0].supports_udp);
    assert_eq!(back.proxies[1].protocol, ProxyProtocol::Https);
    assert!(back.proxies[1].tls_skip_verify);
    // Native formats keep every field too.
    for format in [ExportFormat::Toml, ExportFormat::Json] {
        let text = export_config_string(&cfg, format).unwrap();
        let back = import_config_from_str(&text, format).unwrap();
        assert_eq!(back.proxies[0].cipher, cfg.proxies[0].cipher);
        assert_eq!(back.proxies[1].protocol, ProxyProtocol::Https);
        assert!(back.proxies[1].tls_skip_verify);
        assert_eq!(back.proxies[1].password.as_deref(), Some("p"));
    }
}

#[test]
fn inconsistent_or_unsupported_upstream_options_are_rejected_without_echoing_secrets() {
    for text in [
        // unknown or legacy stream cipher
        "proxies: [{name: A, type: ss, server: a, port: 1, cipher: rc4-md5, password: secret-x}]",
        // ss needs a password
        "proxies: [{name: A, type: ss, server: a, port: 1, cipher: aes-128-gcm}]",
        // cipher on a non-ss node, SOCKS4 password, password without user
        "proxies: [{name: A, type: http, server: a, port: 1, cipher: aes-128-gcm}]",
        "proxies: [{name: A, type: socks4, server: a, port: 1, username: u, password: secret-x}]",
        "proxies: [{name: A, type: http, server: a, port: 1, password: secret-x}]",
        // skip-cert-verify without tls, tls on SOCKS5
        "proxies: [{name: A, type: http, server: a, port: 1, skip-cert-verify: true}]",
        "proxies: [{name: A, type: socks5, server: a, port: 1, tls: true, username: u, password: secret-x}]",
        // HTTP Basic user ids cannot contain ':'
        "proxies: [{name: A, type: http, server: a, port: 1, username: 'a:b', password: secret-x}]",
    ] {
        let raw = format!("{text}\nrules: ['MATCH,A']");
        let error = import_config_from_str(&raw, YAML).unwrap_err();
        assert!(!format!("{error:#} {error:?}").contains("secret-x"), "{text}");
    }
}

#[test]
fn yaml_indicators_are_rejected_unless_quoted_inside_a_scalar() {
    let proxy = |pass: &str| {
        format!(
            "proxies: [{{name: A, type: socks5, server: a, port: 1, username: u, password: {pass}}}]\nrules: ['MATCH,A']"
        )
    };
    assert!(import_config_from_str(&proxy("'a&b*c!d'"), YAML).is_ok());
    assert!(import_config_from_str(&proxy("\"a&b*c!d\""), YAML).is_ok());
    for bad in ["&x plain", "*x", "!!str x", "it's &x", "'ok' &x"] {
        assert!(import_config_from_str(&proxy(bad), YAML).is_err(), "{bad}");
    }
    assert!(import_config_from_str("proxies: &p []\nrules: ['MATCH,DIRECT']", YAML).is_err());
}

#[test]
fn clash_round_trips_unquoted_passwords_with_indicators_and_blocks_adjacent_flow_aliases() {
    let mut cfg = profile();
    cfg.proxies[0].protocol = ProxyProtocol::Http;
    cfg.proxies[0].username = Some("alice".into());
    // No spaces, ':' or '#', so YAML 1.2 serializes this as an unquoted plain scalar.
    cfg.proxies[0].password = Some("MyPass!123&45*6".into());
    let exported = export_config_string(&cfg, YAML).unwrap();
    let imported = import_config_from_str(&exported, YAML).unwrap();
    assert_eq!(
        imported.proxies[0].password.as_deref(),
        Some("MyPass!123&45*6")
    );

    // Adjacent flow colons and unquoted mid-scalar quotes must still never smuggle anchors/aliases.
    for hostile in [
        "{\"mode\":\"rule\",\"rules\":*x}",
        "{\"mode\":\"rule\",\"rules\":&x [\"MATCH,DIRECT\"]}",
        "mode: rule\nproxies:\n  - name: p\n    type: http\n    server: a.com\n    port: 80\n    password: foo:\"bar\nrules: &a\n  - *a\n",
    ] {
        assert!(
            import_config_from_str(hostile, YAML).is_err(),
            "hostile YAML must be rejected: {hostile}"
        );
    }
}

#[test]
fn ppx_authentication_is_strict_and_disabled_blocks_carry_nothing() {
    let doc = |auth: &str| {
        format!(
            r#"<ProxifierProfile><ProxyList><Proxy id="1" type="SOCKS5"><Address>a.test</Address><Port>1080</Port>{auth}</Proxy></ProxyList><RuleList><Rule enabled="true"><Action type="Proxy">1</Action></Rule></RuleList></ProxifierProfile>"#
        )
    };
    let ok = import_config_from_str(
        &doc("<Authentication enabled=\"true\"><Username>bob</Username><Password> pw </Password></Authentication>"),
        PPX,
    )
    .unwrap();
    assert_eq!(ok.proxies[0].username.as_deref(), Some("bob"));
    assert_eq!(ok.proxies[0].password.as_deref(), Some(" pw "));
    let off = import_config_from_str(
        &doc("<Authentication enabled=\"false\"><Username>bob</Username><Password>x</Password></Authentication>"),
        PPX,
    )
    .unwrap();
    assert!(!off.proxies[0].has_credentials());
    for bad in [
        "<Authentication><Username>u</Username></Authentication>",
        "<Authentication enabled=\"true\"><Token>x</Token></Authentication>",
        "<Authentication enabled=\"true\"><Password>only</Password></Authentication>",
        "<Authentication enabled=\"true\"><Username></Username></Authentication>",
    ] {
        // The proxy is skipped and listed; no rule may point at it.
        let (cfg, notes) =
            import_routing_with_notes(&AppConfig::default(), &doc(bad), PPX).unwrap();
        assert!(cfg.proxies.is_empty(), "{bad}");
        assert!(cfg.rules.is_empty(), "{bad}");
        assert!(
            notes
                .iter()
                .any(|n| matches!(n, ImportNote::ProxySkipped { proxy: 1, .. })),
            "{bad}"
        );
    }
}
