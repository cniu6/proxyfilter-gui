use super::items::{
    host_suggestions, parse_host_port_hint, port_suggestions, split_highlight, SavedNodeHint,
    SuggestionGroup,
};
use crate::i18n::{with_locale, Locale};
use proxyfilter_core::{ProxyNode, ProxyProtocol};

fn sample_node(id: &str, name: &str, host: &str, port: u16, proto: ProxyProtocol) -> ProxyNode {
    ProxyNode {
        ipsec_psk: None,
        id: id.into(),
        name: name.into(),
        protocol: proto,
        host: host.into(),
        port,
        username: Some("secret-user".into()),
        password: Some("super-secret-pass".into()),
        cipher: None,
        tls_skip_verify: false,
        tls_fragment: false,
        supports_udp: true,
        bind_nic_id: None,
        dns: Vec::new(),
        tags: vec!["专线".into()],
        latency_ms: None,
        healthy: true,
    }
}

#[test]
fn parse_host_port_hint_handles_schemes_ipv6_and_rejects_credentials() {
    assert_eq!(
        parse_host_port_hint("127.0.0.1:7890"),
        Some(("127.0.0.1".into(), 7890, None))
    );
    assert_eq!(
        parse_host_port_hint("[::1]:10808"),
        Some(("::1".into(), 10808, None))
    );
    assert_eq!(
        parse_host_port_hint("socks5://127.0.0.1:7890"),
        Some(("127.0.0.1".into(), 7890, Some(ProxyProtocol::Socks5)))
    );
    assert_eq!(
        parse_host_port_hint("http://proxy.example.com:8080/"),
        Some(("proxy.example.com".into(), 8080, Some(ProxyProtocol::Http)))
    );
    assert_eq!(parse_host_port_hint("user:pass@127.0.0.1:7890"), None);
    assert_eq!(parse_host_port_hint("::1"), None);
    assert_eq!(parse_host_port_hint("127.0.0.1:0"), None);
    assert_eq!(parse_host_port_hint("127.0.0.1:65536"), None);
}

#[test]
fn host_suggestions_rank_dedupe_and_complete_domains_safely() {
    let nodes = SavedNodeHint::from_proxies(&[
        sample_node("n1", "香港节点", "127.0.0.1", 7890, ProxyProtocol::Socks5),
        sample_node(
            "n2",
            "日本节点",
            "jp.example.net",
            443,
            ProxyProtocol::Https,
        ),
    ]);
    with_locale(Locale::Zh, || {
        // Empty query keeps existing nodes + common hosts without duplicating 127.0.0.1.
        let empty = host_suggestions("", false, &nodes, None);
        assert_eq!(empty.iter().filter(|s| s.value == "127.0.0.1").count(), 1);
        assert_eq!(empty[0].group, SuggestionGroup::ExistingNode);

        // Search by Chinese name, tag, and port.
        let by_name = host_suggestions("香港", true, &nodes, None);
        assert!(by_name.iter().any(|s| s.value == "127.0.0.1"));
        let by_tag = host_suggestions("专线", true, &nodes, None);
        assert_eq!(by_tag.len(), 2);
        let by_port = host_suggestions("443", true, &nodes, None);
        assert!(by_port.iter().any(|s| s.value == "jp.example.net"));
        let by_prefix = host_suggestions("127", true, &nodes, None);
        assert_eq!(by_prefix[0].value, "127.0.0.1");

        // Exact self-match hides when typing, falls back when focusing.
        assert!(host_suggestions("jp.example.net", true, &nodes, None).is_empty());
        let focused = host_suggestions("jp.example.net", false, &nodes, None);
        assert!(focused.len() > 1);

        // Unmatched custom host hides while typing, falls back on focus.
        assert!(host_suggestions("custom.invalid", true, &nodes, None).is_empty());
        assert!(!host_suggestions("custom.invalid", false, &nodes, None).is_empty());

        // Trailing-dot completion skips IPv4 prefixes.
        let dom = host_suggestions("myproxy.", true, &nodes, None);
        assert!(dom.iter().any(|s| s.value == "myproxy.com"));
        assert!(dom.iter().any(|s| s.value == "myproxy.local"));
        let ip = host_suggestions("192.168.", true, &nodes, None);
        assert!(!ip.iter().any(|s| s.value.ends_with(".com")));

        // Editing the current node suppresses self-only duplicate while typing.
        assert!(host_suggestions("jp.example.net", true, &nodes, Some("n2")).is_empty());
    });
}

#[test]
fn port_suggestions_include_requested_ports_and_adapt_to_protocol_and_host() {
    let nodes = SavedNodeHint::from_proxies(&[
        sample_node("n1", "A", "other.example", 9999, ProxyProtocol::Socks5),
        sample_node("n2", "B", "hk.example", 12020, ProxyProtocol::Http),
    ]);
    with_locale(Locale::Zh, || {
        let base = port_suggestions("", false, Some(ProxyProtocol::Socks5), None, &[]);
        let values: Vec<&str> = base.iter().map(|s| s.value.as_str()).collect();
        for required in ["7890", "10808", "80", "443", "8080", "8000"] {
            assert!(values.contains(&required), "missing port {required}");
        }

        let https = port_suggestions("", false, Some(ProxyProtocol::Https), None, &[]);
        assert_eq!(https[0].value, "443");

        let ss = port_suggestions("", false, Some(ProxyProtocol::Shadowsocks), None, &[]);
        assert_eq!(ss[0].value, "8388");

        // Same-host existing node ranks ahead of other existing nodes.
        let for_host = port_suggestions(
            "",
            false,
            Some(ProxyProtocol::Socks5),
            Some("hk.example"),
            &nodes,
        );
        assert_eq!(for_host[0].value, "12020");
        assert_eq!(for_host[1].value, "9999");

        // Prefix filtering.
        let p78: Vec<String> = port_suggestions("78", true, None, None, &[])
            .into_iter()
            .map(|s| s.value)
            .collect();
        assert_eq!(p78, vec!["7890", "7891", "7897"]);

        let p8: Vec<String> = port_suggestions("8", true, None, None, &[])
            .into_iter()
            .map(|s| s.value)
            .collect();
        assert!(p8.starts_with(&["8080".to_owned(), "8000".to_owned()]));
        assert!(p8.contains(&"80".to_owned()));

        // Focus on an existing custom value shows fallback recommendations; typing exact hides.
        let focused = port_suggestions("12020", false, None, None, &[]);
        assert!(focused.len() > 1);
        assert!(port_suggestions("7890", true, None, None, &[]).is_empty());
    });
}

#[test]
fn split_highlight_handles_ascii_case_empty_and_unicode_safely() {
    assert_eq!(split_highlight("127.0.0.1", ""), ("", "", "127.0.0.1"));
    assert_eq!(split_highlight("LocalHost", "host"), ("Local", "Host", ""));
    assert_eq!(split_highlight("香港节点", "节点"), ("香港", "节点", ""));
    assert_eq!(
        split_highlight("İstanbul", "istanbul"),
        ("", "", "İstanbul")
    );
}

#[test]
fn saved_node_hint_omits_credentials() {
    let hints = SavedNodeHint::from_proxies(&[sample_node(
        "n1",
        "Node",
        "127.0.0.1",
        7890,
        ProxyProtocol::Socks5,
    )]);
    let debug = format!("{hints:?}");
    assert!(!debug.contains("secret-user"));
    assert!(!debug.contains("super-secret-pass"));
}

#[test]
fn listen_suggestions_respect_lan_used_addrs_and_ip_colon_prefix() {
    use super::net::{listen_suggestions, LocalNicAddr};
    use proxyfilter_core::NetworkInterfaceInfo;

    let nics = LocalNicAddr::from_nics(&[NetworkInterfaceInfo {
        id: "eth0".into(),
        luid: 1,
        if_index: 2,
        name: "Ethernet".into(),
        friendly_name: "Ethernet".into(),
        ipv4: vec!["192.168.1.10/24".into(), "169.254.1.2/16".into()],
        ipv6: vec!["fe80::1/64".into()],
        gateway: None,
        mac: None,
        speed_mbps: 1000,
        is_up: true,
        is_physical: true,
    }]);
    assert_eq!(nics.len(), 1);
    assert_eq!(nics[0].ip.to_string(), "192.168.1.10");

    let used = vec!["127.0.0.1:8765".to_owned()];
    with_locale(Locale::Zh, || {
        // Loopback-only excludes LAN NICs and occupied addresses.
        let main = listen_suggestions("", false, false, None, &used, &nics);
        assert!(main.iter().all(|s| !s.value.contains("192.168.1.10")));
        assert!(main.iter().all(|s| s.value != "127.0.0.1:8765"));
        assert!(main.iter().any(|s| s.value == "127.0.0.1:7890"));

        // LAN mode offers active NIC address with paired nic id and suggested_next first.
        let lan = listen_suggestions("", false, true, Some("127.0.0.1:8766"), &used, &nics);
        assert_eq!(lan[0].value, "127.0.0.1:8766");
        assert_eq!(lan[0].group, SuggestionGroup::QuickFill);
        let nic_item = lan
            .iter()
            .find(|s| s.paired_nic_id.as_deref() == Some("eth0"))
            .expect("LAN NIC suggestion");
        assert!(nic_item.value.starts_with("192.168.1.10:"));

        // Typing IP: completes ports for that IP (and rejects non-loopback when !allow_lan).
        let by_ip = listen_suggestions("127.0.0.1:78", true, false, None, &used, &nics);
        assert_eq!(by_ip[0].value, "127.0.0.1:7890");
        let v6 = listen_suggestions("[::1]:", true, false, None, &[], &nics);
        assert!(v6.iter().any(|s| s.value == "[::1]:8765"));
        let lan_blocked = listen_suggestions("192.168.1.10:", true, false, None, &[], &nics);
        assert!(lan_blocked.is_empty());
        let lan_ok = listen_suggestions("192.168.1.10:80", true, true, None, &[], &nics);
        assert!(lan_ok.iter().any(|s| s.value == "192.168.1.10:8080"));
    });
}

#[test]
fn dns_pool_and_port_suggestions_handle_modes_append_and_limits() {
    use super::net::{dns_port_suggestions, dns_suggestions, fakeip_pool_suggestions, DnsKind};

    let global = vec!["9.9.9.9".to_owned(), "https://1.1.1.1/dns-query".to_owned()];
    with_locale(Locale::Zh, || {
        // PlainOnly never offers DoH URLs.
        let plain = dns_suggestions("", false, DnsKind::PlainOnly, &global, None);
        assert!(plain.iter().all(|s| !s.value.starts_with("https://")));
        assert!(plain.iter().any(|s| s.value == "1.1.1.1"));
        assert!(plain.iter().any(|s| s.value == "223.5.5.5"));

        // DohOnly with prefer_ip puts IP-based DoH first.
        let doh = dns_suggestions("", false, DnsKind::DohOnly { prefer_ip: true }, &[], None);
        assert_eq!(doh[0].value, "https://1.1.1.1/dns-query");
        assert!(doh.iter().all(|s| s.value.starts_with("https://")));

        // Mixed puts global DNS first, HTTP node prefers DoH among common entries.
        let mixed = dns_suggestions(
            "",
            false,
            DnsKind::Mixed { prefer_doh: true },
            &global,
            Some(4),
        );
        assert_eq!(mixed[0].group, SuggestionGroup::ExistingNode);
        assert_eq!(mixed[0].value, "9.9.9.9");
        let first_common = mixed
            .iter()
            .find(|s| s.group == SuggestionGroup::Common)
            .expect("common DNS entry");
        assert!(first_common.value.starts_with("https://"));

        // Comma-list append mode preserves committed items, deduplicates, and sets display.
        let appended = dns_suggestions("1.1.1.1, 8", true, DnsKind::PlainOnly, &[], Some(4));
        assert_eq!(appended[0].value, "1.1.1.1, 8.8.8.8");
        assert_eq!(appended[0].display.as_deref(), Some("8.8.8.8"));
        assert_eq!(appended[0].highlight_query.as_deref(), Some("8"));
        assert!(appended
            .iter()
            .all(|s| s.display.as_deref() != Some("1.1.1.1")));

        // Respects max_items when already full.
        let full = dns_suggestions(
            "1.1.1.1, 8.8.8.8, 223.5.5.5, 9.9.9.9",
            false,
            DnsKind::PlainOnly,
            &[],
            Some(4),
        );
        assert!(full.is_empty());

        // Focus on valid existing entry appends without duplicating.
        let focus_valid = dns_suggestions("1.1.1.1", false, DnsKind::PlainOnly, &[], Some(4));
        assert!(focus_valid[0].value.starts_with("1.1.1.1, "));
        assert!(focus_valid
            .iter()
            .all(|s| s.display.as_deref() != Some("1.1.1.1")));

        // Built-in DNS port and FakeIP pool suggestions.
        let ports = dns_port_suggestions("", false);
        assert_eq!(ports[0].value, "5300");
        assert!(ports.iter().any(|s| s.value == "53"));
        let pools = fakeip_pool_suggestions("", false);
        assert_eq!(pools[0].value, "198.18.0.0/15");
        assert!(pools.iter().any(|s| s.value == "100.64.0.0/10"));
    });
}
