use super::*;
use crate::issue::{Issue, Position};
use crate::model::{ProxyGroupStrategy, ProxyProtocol};

fn query(proto: TransportProtocol) -> FlowQuery<'static> {
    FlowQuery {
        process_name: "app",
        process_path: "",
        dst_domain: Some("example.com"),
        dst_ip: None,
        dst_port: 443,
        protocol: proto,
    }
}

fn node(id: &str, protocol: ProxyProtocol, port: u16) -> ProxyNode {
    ProxyNode {
        ipsec_psk: None,
        id: id.into(),
        name: id.into(),
        protocol,
        host: "127.0.0.1".into(),
        port,
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        tls_fragment: false,
        supports_udp: true,
        bind_nic_id: None,
        dns: Vec::new(),
        tags: vec![],
        latency_ms: Some(10),
        healthy: true,
    }
}

fn chain(id: &str, hops: &[&str]) -> ProxyChain {
    ProxyChain {
        id: id.into(),
        name: id.into(),
        hops: hops.iter().map(|h| (*h).into()).collect(),
        ..Default::default()
    }
}

fn group(id: &str, members: &[&str]) -> ProxyGroup {
    ProxyGroup {
        id: id.into(),
        name: id.into(),
        strategy: ProxyGroupStrategy::Manual,
        members: members.iter().map(|m| (*m).into()).collect(),
        ..Default::default()
    }
}

fn nodes() -> Vec<ProxyNode> {
    vec![
        node("a", ProxyProtocol::Http, 1001),
        node("b", ProxyProtocol::Socks5, 1002),
        node("c", ProxyProtocol::Socks5, 1003),
    ]
}

fn issue(err: anyhow::Error) -> (Issue, Option<Position>) {
    (
        *err.downcast_ref::<Issue>().expect("typed issue"),
        err.downcast_ref::<Position>().copied(),
    )
}

fn validate(groups: &[ProxyGroup], chains: &[ProxyChain]) -> anyhow::Result<()> {
    validate_routing_with_chains(&[], &nodes(), groups, chains, &RuleAction::Direct)
}

#[test]
fn chain_validation_rejects_bad_shapes_with_stable_issues() {
    assert!(validate(&[], &[chain("ch", &["a", "b"])]).is_ok());
    let at = Some(Position::Chain(1));
    let cases = [
        (chain("a", &["b", "c"]), Issue::ChainId),
        (chain("ch", &["a"]), Issue::ChainLength),
        (
            chain("ch", &["a", "b", "c", "a", "b", "c", "a", "b", "c"]),
            Issue::ChainLength,
        ),
        (chain("ch", &["a", "missing"]), Issue::ChainHop),
        (chain("ch", &["a", "a"]), Issue::ChainDuplicateHop),
    ];
    for (bad, expected) in cases {
        assert_eq!(issue(validate(&[], &[bad]).unwrap_err()), (expected, at));
    }
    let mut unnamed = chain("ch", &["a", "b"]);
    unnamed.name = " ".into();
    assert_eq!(
        issue(validate(&[], &[unnamed]).unwrap_err()),
        (Issue::ChainName, at)
    );
    // A chain may not be a hop of another chain.
    let err = validate(&[], &[chain("x", &["a", "b"]), chain("y", &["x", "c"])]).unwrap_err();
    assert_eq!(issue(err), (Issue::ChainHop, Some(Position::Chain(2))));
}

#[test]
fn groups_may_hold_chains_but_chain_hops_may_not_reach_chains() {
    let ok = validate(&[group("g", &["ch", "a"])], &[chain("ch", &["b", "c"])]);
    assert!(ok.is_ok(), "group member chain: {ok:?}");
    let err = validate(&[group("g", &["ch"])], &[chain("ch", &["g", "c"])]).unwrap_err();
    assert_eq!(
        issue(err),
        (Issue::ChainNestedGroup, Some(Position::Chain(1)))
    );
    let err = validate(
        &[group("outer", &["inner"]), group("inner", &["ch2"])],
        &[chain("ch", &["outer", "a"]), chain("ch2", &["b", "c"])],
    )
    .unwrap_err();
    assert_eq!(
        issue(err),
        (Issue::ChainNestedGroup, Some(Position::Chain(1)))
    );
}

fn engine(groups: Vec<ProxyGroup>, chains: Vec<ProxyChain>, nodes: Vec<ProxyNode>) -> RuleEngine {
    RuleEngine::new_with_chains(
        Tables {
            rules: Vec::new(),
            proxies: nodes,
            groups,
            chains,
        },
        RuleAction::Proxy("ch".into()),
        DefaultRulePolicy::default(),
    )
}

#[test]
fn chain_target_resolves_ordered_route() {
    let mut entry = node("a", ProxyProtocol::Http, 1001);
    entry.bind_nic_id = Some("eth9".into());
    let engine = engine(
        vec![group("g", &["b"])],
        vec![chain("ch", &["a", "g", "c"])],
        vec![
            entry,
            node("b", ProxyProtocol::Socks5, 1002),
            node("c", ProxyProtocol::Socks5, 1003),
        ],
    );
    let tcp = engine.evaluate(&query(TransportProtocol::Tcp));
    assert_eq!(tcp.action, RuleAction::Proxy("ch".into()));
    assert_eq!(tcp.via_nic.as_deref(), Some("eth9"));
    let snap = engine.snapshot();
    let route = snap.lookup_route("ch").expect("route");
    let ids: Vec<_> = route.via.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(ids, ["a", "b"]);
    assert_eq!(route.exit.id, "c");
    assert_eq!(route.entry().id, "a");
    assert_eq!(
        route.onward().map(|n| n.id.as_str()).collect::<Vec<_>>(),
        ["b", "c"]
    );
    assert!(route.is_chain());
    let single = snap.lookup_route("a").unwrap();
    assert!(!single.is_chain());
    // A single node has no onward hop: dialers must not tunnel it to itself.
    assert_eq!(single.onward().count(), 0);
    assert_eq!(single.entry().id, "a");
    // The HTTP entry relays no UDP: blocked rather than leaking past it.
    let udp = engine.evaluate(&query(TransportProtocol::Udp));
    assert_eq!(udp.action, RuleAction::Block);
}

#[test]
fn udp_takes_a_chain_when_every_hop_relays_it() {
    let mut no_udp = node("tcp", ProxyProtocol::Socks5, 1004);
    no_udp.supports_udp = false;
    let mut entry = node("a", ProxyProtocol::Socks5, 1001);
    entry.bind_nic_id = Some("eth9".into());
    let engine = engine(
        vec![group("g", &["tcp", "b"])],
        vec![chain("ch", &["a", "g", "c"])],
        vec![
            entry,
            node("b", ProxyProtocol::Socks5, 1002),
            node("c", ProxyProtocol::Socks5, 1003),
            no_udp,
        ],
    );
    let udp = engine.evaluate(&query(TransportProtocol::Udp));
    assert_eq!(udp.action, RuleAction::Proxy("ch".into()));
    assert_eq!(udp.via_nic.as_deref(), Some("eth9"));
    let snap = engine.snapshot();
    // For datagrams the group hop takes the member that relays them.
    let route = snap
        .lookup_route_for("ch", TransportProtocol::Udp)
        .expect("route");
    let ids: Vec<_> = route.via.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(ids, ["a", "b"]);
    assert!(route.carries_udp());
    let tcp = snap.lookup_route("ch").expect("route");
    assert_eq!(tcp.via[1].id, "tcp");
    assert!(!tcp.carries_udp());
}

#[test]
fn pinned_target_names_the_node_or_chain_a_group_picks() {
    let engine = engine(
        vec![group("g", &["ch"]), group("h", &["b"])],
        vec![chain("ch", &["a", "b"])],
        nodes(),
    );
    let snap = engine.snapshot();
    for (id, picked) in [("g", "ch"), ("h", "b"), ("ch", "ch"), ("c", "c")] {
        assert_eq!(
            snap.pinned_target(id, TransportProtocol::Tcp, false).0,
            RuleAction::Proxy(picked.into()),
            "{id}"
        );
    }
    assert_eq!(
        snap.pinned_target("missing", TransportProtocol::Tcp, false)
            .0,
        RuleAction::Block
    );
}

#[test]
fn unusable_hop_blocks_chain_and_groups_skip_it() {
    let mut creds = node("b", ProxyProtocol::Socks5, 1002);
    creds.password = Some("u".into());
    let mut fallback = group("g", &["ch", "c"]);
    fallback.strategy = ProxyGroupStrategy::Failover;
    let tables = Tables {
        rules: Vec::new(),
        proxies: vec![
            node("a", ProxyProtocol::Http, 1001),
            creds,
            node("c", ProxyProtocol::Socks5, 1003),
        ],
        groups: vec![fallback],
        chains: vec![chain("ch", &["a", "b"])],
    };
    // A password without a user name fails validation on save; the snapshot itself just refuses the hop.
    let snap = CompiledRuleSnapshot::compile_with_chains(
        1,
        tables.clone(),
        RuleAction::Proxy("ch".into()),
        DefaultRulePolicy::default(),
    );
    assert_eq!(
        snap.preview(&query(TransportProtocol::Tcp)).action,
        RuleAction::Block
    );
    assert!(snap.lookup_route("ch").is_none());
    let snap = CompiledRuleSnapshot::compile_with_chains(
        1,
        tables,
        RuleAction::Proxy("g".into()),
        DefaultRulePolicy::default(),
    );
    assert_eq!(
        snap.preview(&query(TransportProtocol::Tcp)).action,
        RuleAction::Proxy("c".into())
    );
}

#[test]
fn group_hop_with_direct_fallback_does_not_shorten_chain() {
    let mut empty = group("g", &["c"]);
    empty.fallback_direct = true;
    let mut down = node("c", ProxyProtocol::Socks5, 1003);
    down.password = Some("u".into());
    let engine = engine(
        vec![empty],
        vec![chain("ch", &["a", "g"])],
        vec![node("a", ProxyProtocol::Http, 1001), down],
    );
    assert_eq!(
        engine.preview(&query(TransportProtocol::Tcp)).action,
        RuleAction::Block
    );
}

#[test]
fn healthy_chain_wins_failover_and_preview_names_it() {
    let mut ch = chain("ch", &["a", "b"]);
    ch.healthy = true;
    ch.latency_ms = Some(40);
    let mut down = node("c", ProxyProtocol::Socks5, 1003);
    down.healthy = false;
    let mut g = group("g", &["c", "ch"]);
    g.strategy = ProxyGroupStrategy::Failover;
    let preview = preview_group_resolution_with_chains(
        "g",
        TransportProtocol::Tcp,
        &[
            node("a", ProxyProtocol::Http, 1001),
            node("b", ProxyProtocol::Socks5, 1002),
            down,
        ],
        &[g],
        &[ch],
    );
    assert_eq!(preview.resolved_node_id.as_deref(), Some("ch"));
    assert_eq!(preview.latency_ms, Some(40));
}

#[test]
fn a_fixed_port_can_pin_a_chain_and_udp_stays_blocked() {
    let engine = engine(Vec::new(), vec![chain("ch", &["a", "b"])], nodes());
    let snap = engine.snapshot();
    let port = crate::ProxyPort {
        id: "p".into(),
        name: "p".into(),
        follow_rules: false,
        proxy_id: Some("ch".into()),
        ..Default::default()
    };
    let tcp = snap.port_route(&port, &query(TransportProtocol::Tcp), false);
    assert_eq!(tcp.action, RuleAction::Proxy("ch".into()));
    let udp = snap.port_route(&port, &query(TransportProtocol::Udp), false);
    assert_eq!(udp.action, RuleAction::Block);
}

#[test]
fn chain_hop_resolves_maximum_validated_group_nesting_depth() {
    let mut groups = Vec::new();
    for i in 0..8 {
        let member = if i == 7 { "b" } else { &format!("g{}", i + 1) };
        groups.push(group(&format!("g{i}"), &[member]));
    }
    let chains = vec![chain("ch", &["a", "g0"])];
    validate_routing_with_chains(
        &[],
        &nodes(),
        &groups,
        &chains,
        &RuleAction::Proxy("ch".into()),
    )
    .expect("8 nested groups inside chain hop must pass validation");
    let eng = engine(groups, chains, nodes());
    assert_eq!(
        eng.preview(&query(TransportProtocol::Tcp)).action,
        RuleAction::Proxy("ch".into())
    );
    let route = eng
        .snapshot()
        .lookup_route("ch")
        .expect("chain route must resolve");
    assert_eq!(route.entry().id, "a");
    assert_eq!(route.exit.id, "b");
}

/// The node ids chain `ch` dials, entry first.
fn path(groups: Vec<ProxyGroup>, hops: &[&str], nodes: Vec<ProxyNode>) -> Vec<String> {
    let route = engine(groups, vec![chain("ch", hops)], nodes)
        .snapshot()
        .lookup_route("ch")
        .unwrap();
    route
        .via
        .iter()
        .chain(std::iter::once(&route.exit))
        .map(|node| node.id.clone())
        .collect()
}

fn choosing(id: &str, strategy: ProxyGroupStrategy, members: &[&str]) -> ProxyGroup {
    ProxyGroup {
        strategy,
        ..group(id, members)
    }
}

#[test]
fn a_group_that_chooses_keeps_off_nodes_already_in_the_chain() {
    use ProxyGroupStrategy::{AutoFastest, Failover, LoadBalance, Random};
    for strategy in [Failover, AutoFastest, LoadBalance, Random] {
        let pair = |id| choosing(id, strategy, &["a", "b"]);
        // The same group twice over, beside a fixed hop before or after it.
        let got = path(vec![pair("g1"), pair("g2")], &["g1", "g2"], nodes());
        assert_eq!(got, ["a", "b"], "{strategy:?}");
        let got = path(vec![pair("g")], &["a", "g"], nodes());
        assert_eq!(got, ["a", "b"], "{strategy:?}");
        let got = path(vec![pair("g")], &["g", "a"], nodes());
        assert_eq!(got, ["b", "a"], "{strategy:?}");
        // The group with one member chooses first.
        let only = choosing("only", strategy, &["a"]);
        let got = path(vec![pair("g"), only], &["g", "only"], nodes());
        assert_eq!(got, ["b", "a"], "{strategy:?}");
        // Also when the choosing group sits inside a manual one.
        let outer = group("outer", &["g"]);
        let got = path(vec![pair("g"), outer], &["a", "outer"], nodes());
        assert_eq!(got, ["a", "b"], "{strategy:?}");
    }
}

#[test]
fn a_manual_selection_and_the_only_choice_stay_as_they_are() {
    let got = path(vec![group("g", &["a", "b"])], &["a", "g"], nodes());
    assert_eq!(got, ["a", "a"]);
    let only = choosing("g", ProxyGroupStrategy::Failover, &["a"]);
    assert_eq!(path(vec![only], &["a", "g"], nodes()), ["a", "a"]);
}

#[test]
fn a_repeated_node_is_kept_over_a_broken_one() {
    for strategy in [
        ProxyGroupStrategy::Failover,
        ProxyGroupStrategy::AutoFastest,
        ProxyGroupStrategy::LoadBalance,
    ] {
        let mut all = nodes();
        all[1].healthy = false;
        all[1].latency_ms = Some(900);
        let g = choosing("g", strategy, &["a", "b"]);
        assert_eq!(path(vec![g], &["a", "g"], all), ["a", "a"], "{strategy:?}");
    }
}

fn vpn(id: &str) -> ProxyNode {
    let mut node = node(id, ProxyProtocol::L2tp, 1701);
    node.username = Some("user".into());
    node.password = Some("pw".into());
    node
}

#[test]
fn a_vpn_node_can_only_be_the_first_hop() {
    let mut all = nodes();
    all.push(vpn("v"));
    let check = |groups: &[ProxyGroup], chains: &[ProxyChain]| {
        validate_routing_with_chains(&[], &all, groups, chains, &RuleAction::Direct)
    };
    assert!(check(&[], &[chain("ch", &["v", "b"])]).is_ok());
    assert!(check(&[group("g", &["v"])], &[chain("ch", &["g", "b"])]).is_ok());
    let at = Some(Position::Chain(1));
    let err = check(&[], &[chain("ch", &["b", "v"])]).unwrap_err();
    assert_eq!(issue(err), (Issue::ChainVpnHop, at));
    // Nor through a group that could pick it.
    let err = check(&[group("g", &["a", "v"])], &[chain("ch", &["b", "g"])]).unwrap_err();
    assert_eq!(issue(err), (Issue::ChainVpnHop, at));
}

#[test]
fn a_vpn_node_carries_udp_alone_but_not_for_further_hops() {
    let alone = UpstreamRoute::direct(vpn("v"));
    assert!(alone.carries_udp());
    let front = UpstreamRoute {
        via: vec![vpn("v")],
        exit: node("b", ProxyProtocol::Socks5, 1002),
    };
    assert!(!front.carries_udp());
}

#[test]
fn a_vpn_node_needs_both_halves_of_its_sign_in() {
    assert_eq!(vpn("v").auth_issue(), None);
    for (user, password) in [(None, Some("pw")), (Some("user"), None), (None, None)] {
        let mut bad = vpn("v");
        bad.username = user.map(str::to_owned);
        bad.password = password.map(str::to_owned);
        assert_eq!(bad.auth_issue(), Some(Issue::Credentials), "{user:?}");
    }
}
