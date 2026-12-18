//! Flattened view model of the proxies table: groups first, then nodes, one
//! row each. Built from a config snapshot so the table never holds a lock
//! while it renders, and so the shaping is testable without a window.
use crate::i18n::nodes as tr;
use crate::ui::ProxyKindFilter;
use proxyfilter_core::{
    preview_group_resolution_with_chains, ProxyChain, ProxyGroup, ProxyGroupStrategy, ProxyNode,
    ProxyProtocol, TransportProtocol,
};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Group,
    Chain,
    Node,
}

/// What the type badge shows; the table maps it to a colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TypeTone {
    Strategy,
    Socks,
    Http,
    Other,
}

/// One state per row, read the same way for nodes and groups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Health {
    /// Reachable, with the measured latency when there is one.
    Up(Option<u32>),
    /// A probe ran and failed, or a group has nothing to send to.
    Down,
    /// A group falls back to a direct connection.
    Fallback,
    /// No observation yet in this session (or a probe is running).
    Unknown,
}

#[derive(Debug, Clone)]
pub(super) struct ProxyRow {
    pub kind: Kind,
    pub id: String,
    pub name: String,
    /// Secondary text after the name: member count for a group, the groups
    /// that use a node.
    pub detail: String,
    pub type_label: String,
    pub tone: TypeTone,
    /// Node address, or the member a group resolves to right now.
    pub target: String,
    /// Manual groups only: the members to pick from, as `(id, label)`.
    pub choices: Vec<(String, String)>,
    pub chosen: Option<String>,
    pub health: Health,
    pub status: String,
    /// Bytes this session sent through the node, or through a group's
    /// member nodes, as the overview counts them.
    pub bytes: u64,
    /// Ids probed by the row's probe button (a node itself, or group members).
    pub probe_ids: Vec<String>,
    pub nic: Option<String>,
}

/// Build the rows the filter shows, without chains (the shape older tests use).
#[cfg(test)]
pub(super) fn build(
    nodes: &[ProxyNode],
    groups: &[ProxyGroup],
    filter: ProxyKindFilter,
    nics: &HashMap<String, String>,
    usage: &HashMap<String, u64>,
    probe: impl Fn(&str) -> Option<String>,
) -> Vec<ProxyRow> {
    build_all(nodes, groups, &[], filter, nics, usage, probe)
}

/// Build the rows the filter shows: groups, then chains, then nodes. `probe`
/// reads a running or finished probe label for a node or chain id; `nics`
/// maps adapter ids to friendly names; `usage` is this session's bytes per
/// node id.
pub(super) fn build_all(
    nodes: &[ProxyNode],
    groups: &[ProxyGroup],
    chains: &[ProxyChain],
    filter: ProxyKindFilter,
    nics: &HashMap<String, String>,
    usage: &HashMap<String, u64>,
    probe: impl Fn(&str) -> Option<String>,
) -> Vec<ProxyRow> {
    let names = Names::new(nodes, groups, chains);
    let shows = |kind: ProxyKindFilter| filter == ProxyKindFilter::All || filter == kind;
    let mut rows = Vec::with_capacity(nodes.len() + groups.len() + chains.len());
    if shows(ProxyKindFilter::Groups) {
        rows.extend(
            groups
                .iter()
                .map(|g| group_row(g, nodes, groups, chains, &names, nics, usage)),
        );
    }
    if shows(ProxyKindFilter::Chains) {
        rows.extend(
            chains
                .iter()
                .map(|c| chain::row(c, nodes, groups, chains, &names, usage, &probe)),
        );
    }
    if shows(ProxyKindFilter::Nodes) {
        rows.extend(
            nodes
                .iter()
                .map(|n| node_row(n, groups, nics, usage, &probe)),
        );
    }
    rows
}

/// Display names for every id a group member or chain hop can name.
pub(super) struct Names<'a> {
    nodes: HashMap<&'a str, &'a ProxyNode>,
    labels: HashMap<&'a str, &'a str>,
}

impl<'a> Names<'a> {
    fn new(nodes: &'a [ProxyNode], groups: &'a [ProxyGroup], chains: &'a [ProxyChain]) -> Self {
        let labels = nodes
            .iter()
            .map(|n| (n.id.as_str(), n.name.as_str()))
            .chain(groups.iter().map(|g| (g.id.as_str(), g.name.as_str())))
            .chain(chains.iter().map(|c| (c.id.as_str(), c.name.as_str())))
            .collect();
        Self {
            nodes: nodes.iter().map(|n| (n.id.as_str(), n)).collect(),
            labels,
        }
    }

    pub(super) fn label(&self, id: &str) -> String {
        self.labels
            .get(id)
            .map_or_else(|| id.to_owned(), |n| (*n).to_owned())
    }

    pub(super) fn node(&self, id: &str) -> Option<&'a ProxyNode> {
        self.nodes.get(id).copied()
    }
}

fn group_row(
    group: &ProxyGroup,
    nodes: &[ProxyNode],
    groups: &[ProxyGroup],
    chains: &[ProxyChain],
    names: &Names<'_>,
    nics: &HashMap<String, String>,
    usage: &HashMap<String, u64>,
) -> ProxyRow {
    let resolution = preview_group_resolution_with_chains(
        &group.id,
        TransportProtocol::Tcp,
        nodes,
        groups,
        chains,
    );
    let (health, status, target) = match &resolution.resolved_node_id {
        Some(id) => {
            let name = names.label(id);
            let health = if resolution.healthy {
                Health::Up(resolution.latency_ms)
            } else {
                Health::Unknown
            };
            let status = match (resolution.healthy, resolution.latency_ms) {
                (true, Some(ms)) => tr::latency_ms(ms),
                (true, None) => tr::online().to_owned(),
                _ => tr::not_probed().to_owned(),
            };
            (health, status, name)
        }
        None if resolution.fallback_direct => (
            Health::Fallback,
            tr::resolved_direct().to_owned(),
            tr::resolved_direct().to_owned(),
        ),
        None => (
            Health::Down,
            tr::resolved_none().to_owned(),
            tr::resolved_none().to_owned(),
        ),
    };
    let mut detail = tr::member_count(group.members.len());
    match group.strategy {
        ProxyGroupStrategy::AutoFastest => detail.push_str(&format!(
            " · ±{} · ≤{}",
            tr::latency_ms(group.tolerance_ms),
            tr::latency_ms(group.max_latency_ms)
        )),
        ProxyGroupStrategy::Failover => {
            detail.push_str(&format!(" · ≤{}", tr::latency_ms(group.max_latency_ms)))
        }
        _ => {}
    }
    let manual = group.strategy == ProxyGroupStrategy::Manual;
    let choices = if manual {
        group
            .members
            .iter()
            .map(|id| (id.clone(), names.label(id)))
            .collect()
    } else {
        Vec::new()
    };
    let member_nodes = group.members.iter().filter_map(|id| names.node(id));
    let bytes = member_nodes
        .clone()
        .map(|n| usage.get(&n.id).copied().unwrap_or(0))
        .sum();
    ProxyRow {
        kind: Kind::Group,
        id: group.id.clone(),
        name: group.name.clone(),
        detail,
        type_label: super::group_editor::strategy_label(group.strategy).to_owned(),
        tone: TypeTone::Strategy,
        target,
        chosen: manual
            .then(|| {
                group
                    .selected_member
                    .clone()
                    .or_else(|| resolution.resolved_node_id.clone())
            })
            .flatten(),
        choices,
        health,
        status,
        bytes,
        probe_ids: member_nodes.map(|n| n.id.clone()).collect(),
        nic: group
            .bind_nic_id
            .as_ref()
            .and_then(|id| nics.get(id).cloned()),
    }
}

fn node_row(
    node: &ProxyNode,
    groups: &[ProxyGroup],
    nics: &HashMap<String, String>,
    usage: &HashMap<String, u64>,
    probe: &impl Fn(&str) -> Option<String>,
) -> ProxyRow {
    let (type_label, tone) = match node.protocol {
        ProxyProtocol::Socks5 if node.supports_udp => (tr::socks_udp(), TypeTone::Socks),
        ProxyProtocol::Socks5 => (tr::socks_tcp(), TypeTone::Socks),
        ProxyProtocol::Http => (tr::http_tcp(), TypeTone::Http),
        _ => (tr::unsupported(), TypeTone::Other),
    };
    let health = match (node.healthy, node.latency_ms) {
        (true, ms) => Health::Up(ms),
        (false, Some(_)) => Health::Down,
        (false, None) => Health::Unknown,
    };
    let status = match (&health, probe(&node.id)) {
        (Health::Up(Some(ms)), _) => tr::latency_ms(*ms),
        (_, Some(label)) => label,
        (Health::Up(None), None) => tr::online().to_owned(),
        (Health::Down, None) => tr::unavailable().to_owned(),
        _ => tr::not_probed().to_owned(),
    };
    let used_by: Vec<&str> = groups
        .iter()
        .filter(|g| g.members.contains(&node.id))
        .map(|g| g.name.as_str())
        .collect();
    let target = if node.host.contains(':') {
        format!("[{}]:{}", node.host, node.port)
    } else {
        format!("{}:{}", node.host, node.port)
    };
    ProxyRow {
        kind: Kind::Node,
        id: node.id.clone(),
        name: node.name.clone(),
        detail: used_by.join(" · "),
        type_label: type_label.to_owned(),
        tone,
        target,
        choices: Vec::new(),
        chosen: None,
        health,
        status,
        bytes: usage.get(&node.id).copied().unwrap_or(0),
        probe_ids: vec![node.id.clone()],
        nic: node
            .bind_nic_id
            .as_ref()
            .and_then(|id| nics.get(id).cloned()),
    }
}

#[path = "rows/chain.rs"]
mod chain;

#[cfg(test)]
#[path = "rows/tests.rs"]
mod tests;
