use super::*;
use crate::i18n::{with_locale, Locale};

fn no_ips(_: &str) -> (Option<Ipv4Addr>, Option<Ipv6Addr>, bool, bool) {
    (None, None, false, false)
}

fn no_server_ips(_: &str) -> (Option<Ipv4Addr>, Option<Ipv6Addr>) {
    (None, None)
}

type EmptyLookups = Lookups<fn(&str) -> Option<String>, fn(&str) -> ExitIps, fn(&str) -> ServerIps>;

fn no_lookups() -> EmptyLookups {
    Lookups {
        probe: |_: &str| None,
        ips: no_ips,
        server_ips: no_server_ips,
    }
}

fn node(id: &str, healthy: bool, latency: Option<u32>) -> ProxyNode {
    ProxyNode {
        ipsec_psk: None,
        id: id.into(),
        name: format!("Node {id}"),
        protocol: ProxyProtocol::Socks5,
        host: "127.0.0.1".into(),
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
        latency_ms: latency,
        healthy,
    }
}

fn usage() -> HashMap<String, u64> {
    HashMap::from([("a".to_owned(), 300), ("b".to_owned(), 40)])
}

fn group(id: &str, strategy: ProxyGroupStrategy, members: &[&str]) -> ProxyGroup {
    ProxyGroup {
        id: id.into(),
        name: format!("Group {id}"),
        strategy,
        members: members.iter().map(|m| (*m).to_owned()).collect(),
        ..Default::default()
    }
}

#[test]
fn groups_come_first_and_the_filter_picks_a_kind() {
    let nodes = [node("a", true, Some(40)), node("b", false, None)];
    let groups = [group("g", ProxyGroupStrategy::AutoFastest, &["a", "b"])];
    let nics = HashMap::new();
    let all = build(
        &nodes,
        &groups,
        ProxyKindFilter::All,
        &nics,
        &usage(),
        no_lookups(),
    );
    assert_eq!(
        all.iter()
            .map(|r| (r.kind, r.id.as_str()))
            .collect::<Vec<_>>(),
        [(Kind::Group, "g"), (Kind::Node, "a"), (Kind::Node, "b")]
    );
    assert_eq!(
        build(
            &nodes,
            &groups,
            ProxyKindFilter::Groups,
            &nics,
            &usage(),
            no_lookups()
        )
        .len(),
        1
    );
    assert_eq!(
        build(
            &nodes,
            &groups,
            ProxyKindFilter::Nodes,
            &nics,
            &usage(),
            no_lookups()
        )
        .len(),
        2
    );
}

#[test]
fn node_health_reads_latency_probe_and_membership() {
    with_locale(Locale::Zh, || {
        let nodes = [
            node("a", true, Some(40)),
            node("b", false, Some(900)),
            node("c", false, None),
        ];
        let groups = [group("g", ProxyGroupStrategy::Manual, &["a"])];
        let rows = build(
            &nodes,
            &groups,
            ProxyKindFilter::Nodes,
            &HashMap::new(),
            &usage(),
            Lookups {
                probe: |id: &str| (id == "c").then(|| "探测中".to_owned()),
                ips: no_ips,
                server_ips: no_server_ips,
            },
        );
        assert_eq!(rows[0].health, Health::Up(Some(40)));
        assert!(rows[0].status.contains("40"));
        assert_eq!(rows[0].group_badges, vec!["Group g"]);
        assert_eq!(rows[1].health, Health::Down);
        assert_eq!(rows[1].status, "不可用");
        assert_eq!(
            (rows[2].health.clone(), rows[2].status.as_str()),
            (Health::Unknown, "探测中")
        );
        assert_eq!(rows[0].target, "127.0.0.1:1080");
        assert_eq!(rows[0].probe_ids, ["a"]);
    });
}

#[test]
fn manual_groups_offer_members_and_sum_member_traffic() {
    let nodes = [node("a", true, Some(40)), node("b", true, Some(60))];
    let mut manual = group("m", ProxyGroupStrategy::Manual, &["a", "b"]);
    manual.selected_member = Some("b".into());
    let auto = group("x", ProxyGroupStrategy::AutoFastest, &["a", "b"]);
    let rows = build(
        &nodes,
        &[manual, auto],
        ProxyKindFilter::Groups,
        &HashMap::new(),
        &usage(),
        no_lookups(),
    );
    assert_eq!(rows[0].choices.len(), 2);
    assert_eq!(rows[0].chosen.as_deref(), Some("b"));
    assert_eq!(rows[0].target, "Node b");
    assert_eq!(rows[0].bytes, 340);
    assert!(rows[1].choices.is_empty() && rows[1].chosen.is_none());
    assert_eq!(rows[1].probe_ids, ["a", "b"]);
}

#[test]
fn an_empty_group_reports_down_even_with_fallback_direct() {
    let mut fallback = group("f", ProxyGroupStrategy::AutoFastest, &[]);
    fallback.fallback_direct = true;
    let none = group("n", ProxyGroupStrategy::AutoFastest, &[]);
    let rows = build(
        &[],
        &[fallback, none],
        ProxyKindFilter::All,
        &HashMap::new(),
        &usage(),
        no_lookups(),
    );
    // Without any compatible/measured candidate, even `fallback_direct = true`
    // fails closed instead of advertising Direct.
    assert_eq!(rows[0].health, Health::Down);
    assert_eq!(rows[1].health, Health::Down);
}

#[test]
fn chains_show_their_path_and_have_their_own_filter() {
    let nodes = [node("a", true, Some(40)), node("b", true, Some(60))];
    let groups = [group("g", ProxyGroupStrategy::Failover, &["b"])];
    let chain = ProxyChain {
        id: "c".into(),
        name: "Two hops".into(),
        hops: vec!["a".into(), "g".into()],
        latency_ms: Some(95),
        healthy: true,
        ..Default::default()
    };
    let chains = [chain];
    let nics = HashMap::new();
    let rows = |filter| {
        build_all(
            &nodes,
            &groups,
            &chains,
            filter,
            &nics,
            &usage(),
            no_lookups(),
        )
    };
    let all = rows(ProxyKindFilter::All);
    assert_eq!(
        all.iter().map(|r| r.kind).collect::<Vec<_>>(),
        [Kind::Group, Kind::Chain, Kind::Node, Kind::Node]
    );
    let only = rows(ProxyKindFilter::Chains);
    assert_eq!(only.len(), 1);
    let row = &only[0];
    assert_eq!(row.target, "Node a → Group g");
    assert_eq!(row.health, Health::Up(Some(95)));
    assert_eq!(row.probe_ids, ["c"]);
    assert!(rows(ProxyKindFilter::Groups)
        .iter()
        .all(|r| r.kind == Kind::Group));

    // A hop with invalid authentication/cipher/TLS settings leaves the chain down before any probe.
    let mut locked = nodes.clone();
    locked[0].password = Some("pass-without-user".into());
    let down = build_all(
        &locked,
        &groups,
        &chains,
        ProxyKindFilter::Chains,
        &nics,
        &usage(),
        no_lookups(),
    );
    assert_eq!(down[0].health, Health::Down);

    // Only the first hop is contacted from this machine, so its server
    // address is the one the chain row shows; the exit is the chain's own.
    let server: Ipv4Addr = "198.51.100.4".parse().unwrap();
    let with_server = build_all(
        &nodes,
        &groups,
        &chains,
        ProxyKindFilter::Chains,
        &nics,
        &usage(),
        Lookups {
            probe: |_: &str| None,
            ips: |id: &str| -> ExitIps {
                assert_eq!(id, "c", "a chain's exit is not a hop's");
                (Some(Ipv4Addr::new(203, 0, 113, 9)), None, false, false)
            },
            server_ips: |id: &str| {
                assert_eq!(id, "a");
                (Some(server), None)
            },
        },
    );
    assert_eq!(with_server[0].server_v4, Some(server));
    assert_eq!(with_server[0].v4, Some(Ipv4Addr::new(203, 0, 113, 9)));
}

#[test]
fn exit_ip_cache_is_display_data_and_never_triggers_a_query() {
    let v4: Ipv4Addr = "203.0.113.7".parse().unwrap();
    let v6: Ipv6Addr = "2001:db8::7".parse().unwrap();
    let rows = build(
        &[node("a", true, Some(30))],
        &[group("g", ProxyGroupStrategy::Manual, &["a"])],
        ProxyKindFilter::All,
        &HashMap::new(),
        &usage(),
        Lookups {
            probe: |_: &str| None,
            ips: |id: &str| {
                assert!(id == "a", "building rows must not query other nodes");
                (Some(v4), Some(v6), false, false)
            },
            server_ips: no_server_ips,
        },
    );
    assert_eq!(rows[0].v4, Some(v4));
    assert_eq!(rows[0].v6, Some(v6));
    assert_eq!(rows[1].v4, Some(v4));
    assert_eq!(rows[1].v6, Some(v6));
    assert!(!rows[0].ip_running && !rows[0].ip_failed);
}

#[test]
fn ipv6_node_targets_get_one_pair_of_brackets() {
    let mut bare = node("a", true, None);
    bare.host = "::1".into();
    let mut bracketed = node("b", true, None);
    bracketed.host = "[2001:db8::1]".into();
    let nics = HashMap::new();
    let rows = build(
        &[bare, bracketed],
        &[],
        ProxyKindFilter::Nodes,
        &nics,
        &usage(),
        no_lookups(),
    );
    let targets: Vec<_> = rows.iter().map(|r| r.target.as_str()).collect();
    assert_eq!(targets, ["[::1]:1080", "[2001:db8::1]:1080"]);
}

#[test]
fn tls_fragment_flag_shows_only_for_plaintext_tcp_nodes() {
    let default_node = node("a", true, None);
    let mut socks = node("b", true, None);
    socks.tls_fragment = true;
    let mut http = node("c", true, None);
    http.protocol = ProxyProtocol::Http;
    http.tls_fragment = true;
    let mut https = node("d", true, None);
    https.protocol = ProxyProtocol::Https;
    https.tls_fragment = true;
    let nics = HashMap::new();
    let rows = build(
        &[default_node, socks, http, https],
        &[],
        ProxyKindFilter::Nodes,
        &nics,
        &usage(),
        no_lookups(),
    );
    let flags: Vec<_> = rows
        .iter()
        .map(|r| (r.id.as_str(), r.tls_fragment))
        .collect();
    assert_eq!(
        flags,
        [("a", false), ("b", true), ("c", true), ("d", false)]
    );
}
