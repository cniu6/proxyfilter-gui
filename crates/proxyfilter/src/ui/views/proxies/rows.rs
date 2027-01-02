//! Flattened view model of the proxies table: groups first, then chains, then
//! nodes, one row each. Built from a config snapshot so the table never holds a lock
//! while it renders, and so the shaping is testable without a window.
use crate::core::ip_info::Place;
use crate::i18n::nodes as tr;
use crate::ui::widgets::egress_picker::nic_set_name;
use crate::ui::ProxyKindFilter;
use proxyfilter_core::{
    preview_group_resolution_with_chains, ProxyChain, ProxyGroup, ProxyGroupStrategy, ProxyNode,
    ProxyProtocol, TransportProtocol,
};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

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
    Shadowsocks,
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
    /// Secondary text after the name: member count and latency bounds for a group.
    pub detail: String,
    /// Member count of a group; `None` for chains and nodes.
    pub members: Option<usize>,
    /// Names of proxy groups that include this node (shown in flat node lists).
    pub group_badges: Vec<String>,
    /// User-defined organizational tags attached to a node.
    pub tags: Vec<String>,
    pub has_auth: bool,
    pub insecure_tls: bool,
    pub tls_fragment: bool,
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
    /// Latest real UDP relay & NAT mapping check for single nodes.
    pub udp_probe: Option<crate::core::shared::UdpProbeState>,
    /// Where each of the addresses above is; filled in after the rows.
    pub places: Vec<(IpAddr, Place)>,
}

/// Label, tooltip, and tone key for one node's UDP probe state.
pub(in crate::ui) fn describe_udp_probe(
    state: crate::core::shared::UdpProbeState,
) -> (
    String,
    Option<&'static str>,
    crate::ui::widgets::pill::TagTone,
) {
    use crate::core::shared::UdpProbeState;
    use crate::ui::widgets::pill::TagTone;
    use proxyfilter_engine::UdpProbeOutcome;
    match state {
        UdpProbeState::Running => (tr::udp_probing().to_owned(), None, TagTone::Neutral),
        UdpProbeState::Done(UdpProbeOutcome::Supported {
            latency_ms,
            full_cone: Some(true),
        }) => (
            tr::udp_ok_full_cone(latency_ms),
            Some(tr::udp_tip_full_cone()),
            TagTone::Success,
        ),
        UdpProbeState::Done(UdpProbeOutcome::Supported {
            latency_ms,
            full_cone: Some(false),
        }) => (
            tr::udp_ok_symmetric(latency_ms),
            Some(tr::udp_tip_symmetric()),
            TagTone::Warning,
        ),
        UdpProbeState::Done(UdpProbeOutcome::Supported {
            latency_ms,
            full_cone: None,
        }) => (tr::udp_ok(latency_ms), None, TagTone::Success),
        UdpProbeState::Done(UdpProbeOutcome::Timeout) => (
            tr::udp_timeout().to_owned(),
            Some(tr::udp_tip_timeout()),
            TagTone::Danger,
        ),
        UdpProbeState::Done(UdpProbeOutcome::RelayRefused) => {
            (tr::udp_refused().to_owned(), None, TagTone::Danger)
        }
        UdpProbeState::Done(UdpProbeOutcome::Unsupported) => {
            (tr::udp_unsupported().to_owned(), None, TagTone::Neutral)
        }
        UdpProbeState::Done(UdpProbeOutcome::Failed) => {
            (tr::udp_failed().to_owned(), None, TagTone::Danger)
        }
    }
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
pub(super) struct Context<'a> {
    nodes: &'a [ProxyNode],
    groups: &'a [ProxyGroup],
    chains: &'a [ProxyChain],
    names: Names<'a>,
    nics: &'a HashMap<String, String>,
    usage: &'a HashMap<String, u64>,
    probe: ProbeFn<'a>,
    ips: ExitFn<'a>,
    server_ips: ServerFn<'a>,
}

/// Build the rows the filter shows, without chains (the shape older tests use).
#[cfg(test)]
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
    build_all(nodes, groups, &[], filter, nics, usage, lookups)
}

/// Build the rows the filter shows: groups, then chains, then nodes. `lookups`
/// reads probe labels (for a node or chain id) and cached addresses; `nics`
/// maps adapter ids to friendly names; `usage` is this session's bytes per id.
pub(super) fn build_all<P, I, S>(
    nodes: &[ProxyNode],
    groups: &[ProxyGroup],
    chains: &[ProxyChain],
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
        chains,
        names: Names::new(nodes, groups, chains),
        nics,
        usage,
        probe: &lookups.probe,
        ips: &lookups.ips,
        server_ips: &lookups.server_ips,
    };
    let shows = |kind: ProxyKindFilter| filter == ProxyKindFilter::All || filter == kind;
    let mut rows = Vec::with_capacity(nodes.len() + groups.len() + chains.len());
    if shows(ProxyKindFilter::Groups) {
        rows.extend(groups.iter().map(|g| group_row(g, &ctx)));
    }
    if shows(ProxyKindFilter::Chains) {
        rows.extend(chains.iter().map(|c| chain::row(c, &ctx)));
    }
    if shows(ProxyKindFilter::Nodes) {
        rows.extend(nodes.iter().map(|n| node_row(n, &ctx)));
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

fn group_row(group: &ProxyGroup, ctx: &Context<'_>) -> ProxyRow {
    let resolution = preview_group_resolution_with_chains(
        &group.id,
        TransportProtocol::Tcp,
        ctx.nodes,
        ctx.groups,
        ctx.chains,
    );
    let (health, status, target) = match &resolution.resolved_node_id {
        Some(id) => {
            let name = ctx.names.label(id);
            let health = if resolution.healthy {
                Health::Up(resolution.latency_ms)
            } else {
                Health::Unknown
            };
            let status = match (resolution.healthy, resolution.latency_ms) {
                (true, Some(ms)) => tr::measured(ms),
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
            .map(|id| (id.clone(), ctx.names.label(id)))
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
    let member_nodes = group.members.iter().filter_map(|id| ctx.names.node(id));
    let bytes = member_nodes
        .clone()
        .map(|n| ctx.usage.get(&n.id).copied().unwrap_or(0))
        .sum();
    ProxyRow {
        kind: Kind::Group,
        id: group.id.clone(),
        name: group.name.clone(),
        detail,
        members: Some(group.members.len()),
        group_badges: Vec::new(),
        tags: Vec::new(),
        has_auth: false,
        insecure_tls: false,
        tls_fragment: false,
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
            .and_then(|id| nic_set_name(id, |id| ctx.nics.get(id).cloned())),
        v4,
        v6,
        ip_running,
        ip_failed,
        server_v4,
        server_v6,
        udp_probe: None,
        places: Vec::new(),
    }
}

fn node_row(node: &ProxyNode, ctx: &Context<'_>) -> ProxyRow {
    // Short enough for the type column; the editor spells out TCP and UDP.
    let (type_label, tone) = match node.protocol {
        ProxyProtocol::Socks5 if node.supports_udp => ("SOCKS5 + UDP", TypeTone::Socks),
        ProxyProtocol::Socks5 => ("SOCKS5", TypeTone::Socks),
        ProxyProtocol::Socks4a => ("SOCKS4a", TypeTone::Socks),
        ProxyProtocol::Http => ("HTTP", TypeTone::Http),
        ProxyProtocol::Https => ("HTTPS", TypeTone::Http),
        ProxyProtocol::Shadowsocks if node.supports_udp => {
            (tr::type_ss_udp(), TypeTone::Shadowsocks)
        }
        ProxyProtocol::Shadowsocks => (tr::type_ss(), TypeTone::Shadowsocks),
        ProxyProtocol::L2tp => ("L2TP", TypeTone::Socks),
        ProxyProtocol::Pptp => ("PPTP", TypeTone::Socks),
    };
    let health = match (node.healthy, node.latency_ms) {
        (true, ms) => Health::Up(ms),
        (false, Some(_)) => Health::Down,
        (false, None) => Health::Unknown,
    };
    let status = match (&health, (ctx.probe)(&node.id)) {
        (Health::Up(Some(ms)), _) => tr::measured(*ms),
        (_, Some(label)) => label,
        (Health::Up(None), None) => tr::online().to_owned(),
        (Health::Down, None) => tr::unavailable().to_owned(),
        _ => tr::not_probed().to_owned(),
    };
    let used_by: Vec<String> = ctx
        .groups
        .iter()
        .filter(|g| g.members.contains(&node.id))
        .map(|g| g.name.clone())
        .collect();
    let has_auth = node.has_credentials() && node.protocol != ProxyProtocol::Shadowsocks;
    let insecure_tls = node.protocol.uses_tls() && node.tls_skip_verify;
    let tls_fragment = node.protocol.supports_tls_fragment() && node.tls_fragment;
    let host = proxyfilter_core::bare_ip_host(&node.host);
    let target = if host.contains(':') {
        format!("[{host}]:{}", node.port)
    } else {
        format!("{host}:{}", node.port)
    };
    let (v4, v6, ip_running, ip_failed) = (ctx.ips)(&node.id);
    let (server_v4, server_v6) = (ctx.server_ips)(&node.id);
    ProxyRow {
        kind: Kind::Node,
        id: node.id.clone(),
        name: node.name.clone(),
        detail: String::new(),
        members: None,
        group_badges: used_by,
        tags: node.tags.clone(),
        has_auth,
        insecure_tls,
        tls_fragment,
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
            .and_then(|id| nic_set_name(id, |id| ctx.nics.get(id).cloned())),
        v4,
        v6,
        ip_running,
        ip_failed,
        server_v4,
        server_v6,
        udp_probe: None,
        places: Vec::new(),
    }
}

#[path = "rows/chain.rs"]
mod chain;

#[cfg(test)]
#[path = "rows/tests.rs"]
mod tests;
