//! Behaviour contracts for stable-ID batch selection on the proxies page.
//! No network, no config files and no window are used.

use super::{
    apply_add_to_group, apply_move, apply_move_to, apply_reorder_member, delete_blockers,
    expand_probe_targets, BatchState, DeleteBlocker, Move,
};
use proxyfilter_core::{
    AppConfig, ProxyChain, ProxyGroup, ProxyGroupStrategy, ProxyNode, ProxyPort, ProxyProtocol,
    RoutingRule, RuleAction, TransportProtocol,
};

const ORDER: [&str; 5] = ["grp-a", "node-a", "node-b", "node-c", "grp-b"];

fn strings(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| (*id).to_owned()).collect()
}

fn node(id: &str) -> ProxyNode {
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
        latency_ms: None,
        healthy: false,
    }
}

fn group(id: &str, members: &[&str]) -> ProxyGroup {
    ProxyGroup {
        id: id.into(),
        name: format!("Group {id}"),
        strategy: ProxyGroupStrategy::Manual,
        members: members.iter().map(|m| (*m).to_owned()).collect(),
        ..Default::default()
    }
}

fn config() -> AppConfig {
    AppConfig {
        proxies: ["node-a", "node-b", "node-c"].map(node).to_vec(),
        proxy_groups: vec![group("grp-a", &["node-a"]), group("grp-b", &["node-b"])],
        ..Default::default()
    }
}

fn rule(id: &str, action: RuleAction) -> RoutingRule {
    RoutingRule {
        id: id.into(),
        name: format!("Rule {id}"),
        action,
        protocol: TransportProtocol::Any,
        ..Default::default()
    }
}

fn selected(state: &BatchState, ids: &[&str]) {
    // `selected_ids()` comes from a BTreeSet, so compare in the same order.
    let mut expected = ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
    expected.sort();
    expected.dedup();
    assert_eq!(state.selected_ids(), expected);
    assert_eq!(state.len(), ids.len());
    assert_eq!(state.is_empty(), ids.is_empty());
    for id in ids {
        assert!(state.is_selected(id));
    }
}

#[test]
fn selection_is_id_keyed_and_shift_uses_the_visible_order() {
    let mut state = BatchState::default();
    state.toggle("node-a", false, &strings(&ORDER), 7);
    assert_eq!(state.anchor(), Some("node-a"));
    assert!(state.is_selected("node-a"));

    state.toggle("node-c", true, &strings(&ORDER), 7);
    selected(&state, &["node-a", "node-b", "node-c"]);
    // A repeated shift range grows from the original anchor.
    state.toggle("grp-b", true, &strings(&ORDER), 7);
    selected(&state, &["node-a", "node-b", "node-c", "grp-b"]);

    // Backwards ranges work too, and plain clicks toggle without moving other ids.
    state.clear();
    state.toggle("node-c", false, &strings(&ORDER), 7);
    state.toggle("grp-a", true, &strings(&ORDER), 7);
    selected(&state, &["grp-a", "node-a", "node-b", "node-c"]);
    state.toggle("node-b", false, &strings(&ORDER), 7);
    assert!(!state.is_selected("node-b"));
}

#[test]
fn select_all_and_clear_only_touch_the_current_filter() {
    let mut state = BatchState::default();
    state.select_visible(&strings(&["node-a", "node-b"]), 1);
    state.select_visible(&strings(&["node-c"]), 1);
    selected(&state, &["node-a", "node-b", "node-c"]);

    state.clear_visible(&strings(&["node-a", "node-b"]));
    selected(&state, &["node-c"]);

    state.select_visible(&strings(&["node-a"]), 1);
    state.retain_visible(&strings(&["node-c"]));
    selected(&state, &["node-c"]);
}

#[test]
fn a_new_config_revision_forgets_selection_and_pending_delete() {
    let mut state = BatchState::default();
    state.toggle("node-a", false, &strings(&ORDER), 4);
    state.request_delete(4);
    assert_eq!(
        state.pending_delete(),
        Some(["node-a".to_owned()].as_slice())
    );

    // The same revision keeps the selection; a new one discards it.
    assert!(!state.sync_revision(4));
    assert!(!state.is_empty());
    assert!(state.sync_revision(5));
    assert!(state.is_empty());
    assert!(state.pending_delete().is_none());
    assert!(!state.sync_revision(5));
}

#[test]
fn delete_requires_its_own_confirmation_and_rechecks_the_snapshot() {
    let mut state = BatchState::default();
    state.toggle("node-a", false, &strings(&ORDER), 3);
    assert!(state.pending_delete().is_none());
    state.request_delete(3);
    assert_eq!(state.pending_delete_revision(), Some(3));
    state.cancel_delete();
    assert!(state.pending_delete().is_none());
    state.request_delete(3);
    assert_eq!(state.take_delete(), Some(vec!["node-a".to_owned()]));
    assert!(state.pending_delete().is_none());
}

#[test]
fn references_block_deletion_instead_of_being_silently_broken() {
    let mut cfg = config();
    cfg.default_action = RuleAction::Proxy("node-c".into());
    cfg.rules
        .push(rule("tcp", RuleAction::Proxy("node-a".into())));
    let mut udp = rule("udp", RuleAction::Block);
    udp.udp_action = Some(RuleAction::AdaptiveGroup {
        candidates: vec!["node-b".into()],
        fallback_direct: false,
        max_latency_ms: 1000,
    });
    cfg.rules.push(udp);

    let ids = vec![
        "node-a".to_owned(),
        "node-b".to_owned(),
        "node-c".to_owned(),
    ];
    assert_eq!(
        delete_blockers(&cfg, &ids),
        vec![
            DeleteBlocker::DefaultAction,
            DeleteBlocker::Rule("tcp".into(), "Rule tcp".into()),
            DeleteBlocker::Rule("udp".into(), "Rule udp".into()),
            DeleteBlocker::Group("grp-a".into(), "Group grp-a".into()),
            DeleteBlocker::Group("grp-b".into(), "Group grp-b".into()),
        ]
    );

    // A group used as a member of another group is equally unsafe.
    let ids = vec!["grp-a".to_owned()];
    let mut cfg = config();
    cfg.proxy_groups[1] = group("grp-b", &["grp-a"]);
    assert_eq!(
        delete_blockers(&cfg, &ids),
        vec![DeleteBlocker::Group("grp-b".into(), "Group grp-b".into())]
    );
}

#[test]
fn unreferenced_ids_have_no_delete_blockers() {
    let cfg = config();
    let ids = vec!["node-c".to_owned()];
    // node-c is not yet a member of any group in `config()`.
    assert!(delete_blockers(&cfg, &ids).is_empty());
}

#[test]
fn a_fixed_port_reference_blocks_deleting_its_node() {
    let mut cfg = config();
    cfg.proxy_ports.push(ProxyPort {
        id: "fixed".into(),
        name: "LAN proxy".into(),
        proxy_id: Some("node-c".into()),
        follow_rules: false,
        ..Default::default()
    });
    assert_eq!(
        delete_blockers(&cfg, &["node-c".to_owned()]),
        vec![DeleteBlocker::Port("fixed".into(), "LAN proxy".into())]
    );
    // A node that no rule, group or port references remains safe to delete.
    cfg.proxies.push(node("spare"));
    assert!(delete_blockers(&cfg, &["spare".to_owned()]).is_empty());
}

#[test]
fn selected_entries_move_as_a_block_within_their_own_kind() {
    let mut cfg = config();
    let ids = vec!["node-a".to_owned(), "node-b".to_owned()];
    assert_eq!(apply_move(&mut cfg, &ids, Move::Down), 2);
    assert_eq!(
        cfg.proxies
            .iter()
            .map(|n| n.id.as_str())
            .collect::<Vec<_>>(),
        ["node-c", "node-a", "node-b"]
    );
    assert_eq!(apply_move(&mut cfg, &ids, Move::Up), 2);
    assert_eq!(
        cfg.proxies
            .iter()
            .map(|n| n.id.as_str())
            .collect::<Vec<_>>(),
        ["node-a", "node-b", "node-c"]
    );
    assert_eq!(apply_move(&mut cfg, &ids, Move::Top), 0);
    assert_eq!(apply_move(&mut cfg, &["node-c".to_owned()], Move::Top), 1);
    assert_eq!(
        cfg.proxies
            .iter()
            .map(|n| n.id.as_str())
            .collect::<Vec<_>>(),
        ["node-c", "node-a", "node-b"]
    );
    assert_eq!(
        apply_move(&mut cfg, &["node-a".to_owned()], Move::Bottom),
        1
    );
    assert_eq!(
        cfg.proxies
            .iter()
            .map(|n| n.id.as_str())
            .collect::<Vec<_>>(),
        ["node-c", "node-b", "node-a"]
    );
    assert_eq!(apply_move(&mut cfg, &["missing".to_owned()], Move::Up), 0);
}

#[test]
fn batch_move_keeps_group_and_node_lists_independent() {
    let mut cfg = config();
    let ids = vec!["grp-b".to_owned(), "node-a".to_owned()];
    assert_eq!(apply_move(&mut cfg, &ids, Move::Up), 1);
    assert_eq!(
        cfg.proxy_groups
            .iter()
            .map(|g| g.id.as_str())
            .collect::<Vec<_>>(),
        ["grp-b", "grp-a"]
    );
    assert_eq!(
        cfg.proxies
            .iter()
            .map(|n| n.id.as_str())
            .collect::<Vec<_>>(),
        ["node-a", "node-b", "node-c"]
    );
}

#[test]
fn dragging_into_a_group_appends_once_and_rejects_cycles() {
    let mut cfg = config();
    let ids = vec![
        "node-c".to_owned(),
        "node-a".to_owned(),
        "node-a".to_owned(),
    ];
    assert_eq!(apply_add_to_group(&mut cfg, &ids, "grp-a"), 1);
    assert_eq!(cfg.proxy_groups[0].members, ["node-a", "node-c"]);
    assert_eq!(
        apply_add_to_group(&mut cfg, &["grp-a".to_owned()], "grp-a"),
        0
    );

    // grp-a already reaches grp-b through node-b; adding it back would cycle.
    let mut cfg = config();
    cfg.proxy_groups[0].members.push("grp-b".into());
    assert_eq!(
        apply_add_to_group(&mut cfg, &["grp-b".to_owned()], "grp-a"),
        0
    );
    assert_eq!(
        apply_add_to_group(&mut cfg, &["missing".to_owned()], "grp-a"),
        0
    );
}

#[test]
fn moving_a_sparse_selection_leaves_unselected_rows_in_order() {
    let mut cfg = config();
    cfg.proxies.push(node("d"));
    let ids = strings(&["node-a", "node-c"]);
    assert_eq!(apply_move(&mut cfg, &ids, Move::Bottom), 2);
    assert_eq!(
        cfg.proxies
            .iter()
            .map(|n| n.id.as_str())
            .collect::<Vec<_>>(),
        ["node-b", "d", "node-a", "node-c"]
    );
}

#[test]
fn nested_group_lookup_expands_nodes_once_and_rejects_reverse_edges() {
    let mut cfg = config();
    let ids = strings(&["grp-a"]);
    cfg.proxy_groups[0].members.push("grp-b".into());
    assert_eq!(apply_add_to_group(&mut cfg, &ids, "grp-b"), 0);
    assert_eq!(
        super::expand_probe_targets(&cfg, &ids),
        ["node-a", "node-b"]
    );
    assert_eq!(
        super::expand_probe_targets(&cfg, &strings(&["grp-a", "node-b"])),
        ["node-a", "node-b"]
    );
    assert!(super::expand_probe_targets(&cfg, &[]).is_empty());
    assert!(super::expand_probe_targets(&cfg, &strings(&["unknown"])).is_empty());
}

#[test]
fn a_selection_change_cancels_pending_deletion() {
    let mut batch = BatchState::default();
    let ids = strings(&ORDER);
    batch.toggle("node-a", false, &ids, 1);
    batch.request_delete(1);
    batch.toggle("node-b", true, &ids, 1);
    assert!(batch.pending_delete().is_none());
}

fn chain(id: &str, hops: &[&str]) -> ProxyChain {
    ProxyChain {
        id: id.into(),
        name: format!("Chain {id}"),
        hops: hops.iter().map(|h| (*h).to_owned()).collect(),
        ..Default::default()
    }
}

#[test]
fn a_chain_hop_blocks_deleting_its_node_unless_the_chain_goes_too() {
    let mut cfg = config();
    cfg.proxy_chains = vec![chain("ch", &["node-c", "grp-b"])];
    assert_eq!(
        delete_blockers(&cfg, &strings(&["node-c"])),
        [DeleteBlocker::Chain("ch".into(), "Chain ch".into())]
    );
    assert!(delete_blockers(&cfg, &strings(&["node-c", "ch"])).is_empty());
}

#[test]
fn chains_join_groups_and_move_in_their_own_list() {
    let mut cfg = config();
    cfg.proxy_chains = vec![
        chain("ch1", &["node-a", "node-b"]),
        chain("ch2", &["grp-a", "node-c"]),
    ];
    assert_eq!(apply_add_to_group(&mut cfg, &strings(&["ch1"]), "grp-b"), 1);
    assert_eq!(cfg.proxy_groups[1].members, ["node-b", "ch1"]);
    // ch2 passes through grp-a, so it cannot become a member of grp-a.
    assert_eq!(apply_add_to_group(&mut cfg, &strings(&["ch2"]), "grp-a"), 0);
    assert_eq!(apply_move(&mut cfg, &strings(&["ch2"]), Move::Top), 1);
    let order: Vec<_> = cfg.proxy_chains.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(order, ["ch2", "ch1"]);
    assert_eq!(cfg.proxies[0].id, "node-a");
}

#[test]
fn probing_a_selection_measures_selected_chains_end_to_end() {
    let mut cfg = config();
    cfg.proxy_chains = vec![chain("ch", &["node-a", "node-b"])];
    assert_eq!(
        expand_probe_targets(&cfg, &strings(&["grp-b", "ch"])),
        ["node-b", "ch"]
    );
    // Chains nested inside a selected group must also be included as probe targets.
    cfg.proxy_groups[1].members.push("ch".into());
    assert_eq!(
        expand_probe_targets(&cfg, &strings(&["grp-b"])),
        ["node-b", "ch"]
    );
}

#[test]
fn dropping_on_a_same_kind_row_reorders_and_carries_the_selection() {
    let mut cfg = config();
    // Down: the dragged node lands after the target, where the line shows.
    assert!(apply_move_to(&mut cfg, "node-a", "node-b", false, &[]));
    let ids =
        |cfg: &AppConfig| -> Vec<String> { cfg.proxies.iter().map(|n| n.id.clone()).collect() };
    assert_eq!(ids(&cfg), ["node-b", "node-a", "node-c"]);
    // Up with a selected block: both selected nodes land below the target too.
    let selected = strings(&["node-b", "node-c"]);
    assert!(apply_move_to(
        &mut cfg, "node-c", "node-a", false, &selected
    ));
    assert_eq!(ids(&cfg), ["node-a", "node-b", "node-c"]);
    // The top half of the first row is the one place above a row.
    assert!(apply_move_to(&mut cfg, "node-c", "node-a", true, &selected));
    assert_eq!(ids(&cfg), ["node-b", "node-c", "node-a"]);
    // An unselected drag moves alone even when other rows are selected.
    assert!(apply_move_to(
        &mut cfg,
        "node-b",
        "node-a",
        false,
        &strings(&["node-c"])
    ));
    assert_eq!(ids(&cfg), ["node-c", "node-a", "node-b"]);
    // Different kinds, a target inside the moving block, or itself: no-op.
    assert!(!apply_move_to(&mut cfg, "node-a", "grp-a", false, &[]));
    assert!(!apply_move_to(&mut cfg, "node-a", "node-a", false, &[]));
    assert!(!apply_move_to(
        &mut cfg,
        "node-a",
        "node-c",
        false,
        &strings(&["node-a", "node-c"])
    ));
    assert!(!apply_move_to(&mut cfg, "grp-b", "grp-a", false, &[]));
    assert!(apply_move_to(&mut cfg, "grp-b", "grp-a", true, &[]));
    assert_eq!(cfg.proxy_groups[0].id, "grp-b");
}

#[test]
fn repin_revision_keeps_selection_aligned_with_post_reorder_revision() {
    let mut state = super::BatchState::default();
    let ordered = strings(&["node-a", "node-b"]);
    state.toggle("node-a", false, &ordered, 7);
    assert_eq!(state.pinned_revision(), Some(7));
    assert!(state.revision_mismatch(8));
    state.repin_revision(8);
    assert_eq!(state.pinned_revision(), Some(8));
    assert!(!state.revision_mismatch(8));
    assert!(!state.sync_revision(8));
    assert!(state.is_selected("node-a"));
}

#[test]
fn reorder_member_moves_member_inside_its_group() {
    let mut cfg = config();
    cfg.proxy_groups[0].members.push("node-c".into());
    assert!(apply_reorder_member(
        &mut cfg,
        "grp-a",
        "node-c",
        "node-a",
        true,
        &[]
    ));
    assert_eq!(
        cfg.proxy_groups
            .iter()
            .find(|g| g.id == "grp-a")
            .unwrap()
            .members,
        vec!["node-c", "node-a"]
    );
    assert!(!apply_reorder_member(
        &mut cfg,
        "grp-a",
        "node-a",
        "node-a",
        false,
        &[]
    ));
    assert!(!apply_reorder_member(
        &mut cfg,
        "missing",
        "node-a",
        "node-c",
        false,
        &[]
    ));
}

#[test]
fn selected_group_members_are_dragged_together() {
    let mut cfg = config();
    cfg.proxy_groups[0].members = ["a", "b", "c", "d", "e"].map(String::from).to_vec();
    let picked = ["b".to_owned(), "d".to_owned()];
    assert!(apply_reorder_member(
        &mut cfg, "grp-a", "d", "e", false, &picked
    ));
    assert_eq!(cfg.proxy_groups[0].members, ["a", "c", "e", "b", "d"]);
    assert!(apply_reorder_member(
        &mut cfg, "grp-a", "b", "a", false, &picked
    ));
    assert_eq!(cfg.proxy_groups[0].members, ["a", "b", "d", "c", "e"]);
}
