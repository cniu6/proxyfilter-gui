use super::*;
use crate::issue::Issue;

fn node(protocol: ProxyProtocol) -> ProxyNode {
    ProxyNode {
        ipsec_psk: None,
        id: "n".into(),
        name: "n".into(),
        protocol,
        host: "proxy.example".into(),
        port: 1080,
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        tls_fragment: false,
        supports_udp: false,
        bind_nic_id: None,
        dns: Vec::new(),
        tags: vec![],
        latency_ms: None,
        healthy: false,
    }
}

#[test]
fn every_protocol_is_a_tcp_tunnel_and_socks5_and_ss_relay_udp() {
    for p in [
        ProxyProtocol::Socks5,
        ProxyProtocol::Socks4a,
        ProxyProtocol::Http,
        ProxyProtocol::Https,
        ProxyProtocol::Shadowsocks,
    ] {
        assert!(p.supports_mixed_tcp(), "{p}");
        assert_eq!(
            p.supports_mixed_udp(),
            matches!(p, ProxyProtocol::Socks5 | ProxyProtocol::Shadowsocks)
        );
        assert!(!p.to_string().is_empty());
    }
    assert!(ProxyProtocol::Https.uses_tls());
    assert!(!ProxyProtocol::Http.uses_tls());
}

#[test]
fn auth_rules_follow_what_each_protocol_can_carry() {
    let mut n = node(ProxyProtocol::Socks5);
    assert_eq!(n.auth_issue(), None);
    n.username = Some("u".into());
    assert_eq!(n.auth_issue(), None, "user without password is allowed");
    n.password = Some("p".into());
    assert_eq!(n.auth_issue(), None);
    n.username = None;
    assert_eq!(n.auth_issue(), Some(Issue::Credentials));
    n.username = Some("x".repeat(256));
    assert_eq!(n.auth_issue(), Some(Issue::Credentials));
    n.username = Some("tab\there".into());
    assert_eq!(n.auth_issue(), Some(Issue::Credentials));
    n.username = Some(String::new());
    assert_eq!(n.auth_issue(), Some(Issue::Credentials));

    let mut s4 = node(ProxyProtocol::Socks4a);
    s4.username = Some("ident".into());
    assert_eq!(s4.auth_issue(), None);
    s4.password = Some("p".into());
    assert_eq!(s4.auth_issue(), Some(Issue::Credentials));

    for protocol in [ProxyProtocol::Http, ProxyProtocol::Https] {
        let mut h = node(protocol);
        h.username = Some("a:b".into());
        h.password = Some("p".into());
        assert_eq!(h.auth_issue(), Some(Issue::Credentials));
        h.username = Some("ab".into());
        assert_eq!(h.auth_issue(), None);
    }
}

#[test]
fn shadowsocks_needs_cipher_and_key_but_never_a_user_and_others_never_a_cipher() {
    let mut ss = node(ProxyProtocol::Shadowsocks);
    assert_eq!(ss.auth_issue(), Some(Issue::ProxyCipher));
    ss.password = Some("key".into());
    assert_eq!(ss.auth_issue(), Some(Issue::ProxyCipher));
    ss.cipher = Some(ShadowsocksCipher::Aes128Gcm);
    assert_eq!(ss.auth_issue(), None);
    ss.username = Some("u".into());
    assert_eq!(ss.auth_issue(), Some(Issue::ProxyCipher));
    let mut socks = node(ProxyProtocol::Socks5);
    socks.cipher = Some(ShadowsocksCipher::Aes128Gcm);
    assert_eq!(socks.auth_issue(), Some(Issue::ProxyCipher));
}

#[test]
fn tls_verification_can_only_be_relaxed_on_https_nodes() {
    let mut n = node(ProxyProtocol::Http);
    n.tls_skip_verify = true;
    assert_eq!(n.auth_issue(), Some(Issue::ProxyTls));
    n.protocol = ProxyProtocol::Https;
    assert_eq!(n.auth_issue(), None);
}

#[test]
fn tls_fragment_is_only_allowed_on_plaintext_tcp_proxies() {
    for proto in [
        ProxyProtocol::Socks5,
        ProxyProtocol::Socks4a,
        ProxyProtocol::Http,
    ] {
        let mut n = node(proto);
        n.tls_fragment = true;
        assert_eq!(n.auth_issue(), None, "{proto}");
        let json = serde_json::to_string(&n).unwrap();
        assert!(json.contains("\"tls_fragment\":true"), "{proto}");
        let back: ProxyNode = serde_json::from_str(&json).unwrap();
        assert!(back.tls_fragment, "{proto}");
        let toml_text = toml::to_string(&n).unwrap();
        assert!(toml_text.contains("tls_fragment = true"), "{proto}");
        let back_toml: ProxyNode = toml::from_str(&toml_text).unwrap();
        assert!(back_toml.tls_fragment, "{proto}");
    }

    let mut https = node(ProxyProtocol::Https);
    https.tls_fragment = true;
    assert_eq!(https.auth_issue(), Some(Issue::ProxyTls));

    let mut ss = node(ProxyProtocol::Shadowsocks);
    ss.cipher = Some(ShadowsocksCipher::Aes128Gcm);
    ss.password = Some("key".into());
    ss.tls_fragment = true;
    assert_eq!(ss.auth_issue(), Some(Issue::ProxyTls));

    for vpn in [ProxyProtocol::L2tp, ProxyProtocol::Pptp] {
        let mut n = node(vpn);
        n.username = Some("user".into());
        n.password = Some("pass".into());
        n.tls_fragment = true;
        assert_eq!(n.auth_issue(), Some(Issue::ProxyTls), "{vpn}");
    }

    let plain = node(ProxyProtocol::Socks5);
    assert!(!serde_json::to_string(&plain)
        .unwrap()
        .contains("tls_fragment"));
    assert!(!toml::to_string(&plain).unwrap().contains("tls_fragment"));
}

#[test]
fn old_configs_without_the_new_fields_load_with_safe_defaults() {
    let old = r#"{"id":"a","name":"A","protocol":"Socks5","host":"h","port":1,
        "username":null,"password":null,"supports_udp":false,"bind_nic_id":null}"#;
    let n: ProxyNode = serde_json::from_str(old).unwrap();
    assert_eq!(n.cipher, None);
    assert!(!n.tls_skip_verify);
    assert!(!n.tls_fragment);
    let text = serde_json::to_string(&n).unwrap();
    assert!(
        !text.contains("cipher")
            && !text.contains("tls_skip_verify")
            && !text.contains("tls_fragment")
    );
    let mut ss = node(ProxyProtocol::Shadowsocks);
    ss.cipher = Some(ShadowsocksCipher::Chacha20IetfPoly1305);
    assert!(serde_json::to_string(&ss)
        .unwrap()
        .contains("\"chacha20-ietf-poly1305\""));
}

#[test]
fn debug_never_prints_credentials_or_addresses() {
    let mut n = node(ProxyProtocol::Https);
    n.username = Some("secret-user".into());
    n.password = Some("secret-pass".into());
    let text = format!("{n:?} {:?}", crate::UpstreamRoute::direct(n.clone()));
    assert!(!text.contains("secret") && !text.contains("proxy.example"));
}

#[test]
fn cipher_names_round_trip_and_legacy_stream_ciphers_are_unknown() {
    for c in ShadowsocksCipher::ALL {
        assert_eq!(ShadowsocksCipher::from_name(c.name()), Some(c));
    }
    assert_eq!(ShadowsocksCipher::from_name("rc4-md5"), None);
    assert_eq!(ShadowsocksCipher::from_name("aes-256-cfb"), None);
    assert_eq!(ShadowsocksCipher::Aes128Gcm.key_len(), 16);
    assert_eq!(ShadowsocksCipher::Chacha20IetfPoly1305.key_len(), 32);
}
