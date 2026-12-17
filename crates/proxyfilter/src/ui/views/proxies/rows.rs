//! Flattened view model of the proxies table: groups first, then nodes, one
//! row each. Built from a config snapshot so the table never holds a lock
//! while it renders, and so the shaping is testable without a window.
use crate::i18n::nodes as tr;
use crate::ui::ProxyKindFilter;
use proxyfilter_core::{
    preview_group_resolution, ProxyGroup, ProxyGroupStrategy, ProxyNode, ProxyProtocol,
    TransportProtocol,
};
use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Group,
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
    /// Last observed real proxy exit from the shared IP cache. Only a click on
    /// Refresh starts a query; these values are read-only display data.
    pub v4: Option<Ipv4Addr>,
    pub v6: Option<Ipv6Addr>,
    pub ip_running: bool,
    pub ip_failed: bool,
    /// Most recently observed proxy server address from successful connections
    /// or probes. Read-only display data, never an exit IP.
    pub server_v4: Option<Ipv4Addr>,
    pub server_v6: Option<Ipv6Addr>,
}

type ExitIps = (Option<Ipv4Addr>, Option<Ipv6Addr>, bool, bool);
type ServerIps = (Option<Ipv4Addr>, Option<Ipv6Addr>);
type ProbeFn<'a> = &'a dyn Fn(&str) -> Option<String>;
type ExitFn<'a> = &'a dyn Fn(&str) -> ExitIps;
type ServerFn<'a> = &'a dyn Fn(&str) -> ServerIps;

/// Read-only lookups that differ per host but are shared by every row.
pub(super) struct Lookups<P, I, S> {
    pub probe: P,
    pub ips: I,
    pub server_ips: S,
}

/// Shared read-only lookups used while building rows. Grouping these keeps the
/// build helpers below the argument-count limit without hiding what they read.
struct Context<'a> {
    nodes: &'a [ProxyNode],
    groups: &'a [ProxyGroup],
    node_map: HashMap<&'a str, &'a ProxyNode>,
    group_map: HashMap<&'a str, &'a ProxyGroup>,
    nics: &'a HashMap<String, String>,
    usage: &'a HashMap<String, u64>,
    probe: ProbeFn<'a>,
    ips: ExitFn<'a>,
    server_ips: ServerFn<'a>,
}

/// Build the rows the filter shows. `lookups` reads probe labels and cached
/// addresses; `nics` maps adapter ids to friendly names; `usage` is this
/// session's bytes per node id.
pub(super) fn build<P, I, S>(
    nodes: &[ProxyNode],
    groups: &[ProxyGroup],
    filter: ProxyKindFilter,
    nics: &HashMap<String, String>,
    usage: &HashMap<String, u64>,
    lookups: Lookups<P, I, S>,
) -> Vec<ProxyRow>
where
    P: Fn(&str) -> Option<String>,
    I: Fn(&str) -> ExitIps,
    S: Fn(&str) -> ServerIps,
{
    let ctx = Context {
        nodes,
        groups,
        node_map: nodes.iter().map(|n| (n.id.as_str(), n)).collect(),
        group_map: groups.iter().map(|g| (g.id.as_str(), g)).collect(),
        nics,
        usage,
        probe: &lookups.probe,
        ips: &lookups.ips,
        server_ips: &lookups.server_ips,
    };
    let mut rows = Vec::with_capacity(nodes.len() + groups.len());
    if filter != ProxyKindFilter::Nodes {
        rows.extend(groups.iter().map(|g| group_row(g, &ctx)));
    }
    if filter != ProxyKindFilter::Groups {
        rows.extend(nodes.iter().map(|n| node_row(n, &ctx)));
    }
    rows
}

fn member_label(
    id: &str,
    node_map: &HashMap<&str, &ProxyNode>,
    group_map: &HashMap<&str, &ProxyGroup>,
) -> String {
    node_map
        .get(id)
        .map(|n| n.name.clone())
        .or_else(|| group_map.get(id).map(|g| g.name.clone()))
        .unwrap_or_else(|| id.to_owned())
}

fn group_row(group: &ProxyGroup, ctx: &Context<'_>) -> ProxyRow {
    let resolution =
        preview_group_resolution(&group.id, TransportProtocol::Tcp, ctx.nodes, ctx.groups);
    let (health, status, target) = match &resolution.resolved_node_id {
        Some(id) => {
            let name = member_label(id, &ctx.node_map, &ctx.group_map);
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
            .map(|id| (id.clone(), member_label(id, &ctx.node_map, &ctx.group_map)))
            .collect()
    } else {
        Vec::new()
    };
    let (v4, v6, ip_running, ip_failed) = resolution
        .resolved_node_id
        .as_deref()
        .map(ctx.ips)
        .unwrap_or_default();
    let (server_v4, server_v6) = resolution
        .resolved_node_id
        .as_deref()
        .map(ctx.server_ips)
        .unwrap_or_default();
    let member_nodes = group
        .members
        .iter()
        .filter_map(|id| ctx.node_map.get(id.as_str()));
    let bytes = member_nodes
        .clone()
        .map(|n| ctx.usage.get(&n.id).copied().unwrap_or(0))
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
            .and_then(|id| ctx.nics.get(id).cloned()),
        v4,
        v6,
        ip_running,
        ip_failed,
        server_v4,
        server_v6,
    }
}

fn node_row(node: &ProxyNode, ctx: &Context<'_>) -> ProxyRow {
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
    let status = match (&health, (ctx.probe)(&node.id)) {
        (Health::Up(Some(ms)), _) => tr::latency_ms(*ms),
        (_, Some(label)) => label,
        (Health::Up(None), None) => tr::online().to_owned(),
        (Health::Down, None) => tr::unavailable().to_owned(),
        _ => tr::not_probed().to_owned(),
    };
    let used_by: Vec<&str> = ctx
        .groups
        .iter()
        .filter(|g| g.members.contains(&node.id))
        .map(|g| g.name.as_str())
        .collect();
    let target = if node.host.contains(':') {
        format!("[{}]:{}", node.host, node.port)
    } else {
        format!("{}:{}", node.host, node.port)
    };
    let (v4, v6, ip_running, ip_failed) = (ctx.ips)(&node.id);
    let (server_v4, server_v6) = (ctx.server_ips)(&node.id);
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
        bytes: ctx.usage.get(&node.id).copied().unwrap_or(0),
        probe_ids: vec![node.id.clone()],
        nic: node
            .bind_nic_id
            .as_ref()
            .and_then(|id| ctx.nics.get(id).cloned()),
        v4,
        v6,
        ip_running,
        ip_failed,
        server_v4,
        server_v6,
    }
}

#[cfg(test)]
#[path = "rows/tests.rs"]
mod tests;
