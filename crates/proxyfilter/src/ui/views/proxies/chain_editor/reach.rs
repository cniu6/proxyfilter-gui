//! Where a hop's address can be dialed from. Only the first hop is dialed by
//! this machine; every later one is dialed by the hop before it, so a loopback
//! or private address there points somewhere else or nowhere.
use super::Lists;
use crate::core::ip_info::{local_place, Place};
use crate::ui::ProxyFilterApp;
use proxyfilter_core::{
    preview_chain_route, preview_group_resolution_with_chains, ProxyChain, ProxyNode,
    TransportProtocol,
};
use std::net::IpAddr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Reach {
    Local,
    Lan,
    Public,
}

impl Reach {
    fn of_ip(ip: IpAddr) -> Self {
        let ip = ip.to_canonical();
        match local_place(ip) {
            None => Self::Public,
            Some(Place::Loopback) => Self::Local,
            Some(_) if ip.is_unspecified() => Self::Local,
            Some(_) => Self::Lan,
        }
    }

    /// What a configured host says by itself. A name is taken as public unless
    /// it can only be a local one.
    pub(super) fn of_host(host: &str) -> Self {
        let host = proxyfilter_core::bare_ip_host(host);
        if let Ok(ip) = host.parse() {
            return Self::of_ip(ip);
        }
        let name = host.trim_end_matches('.').to_ascii_lowercase();
        if name == "localhost" || name.ends_with(".localhost") {
            Self::Local
        } else if !name.contains('.')
            || [".local", ".lan", ".home.arpa"]
                .iter()
                .any(|end| name.ends_with(end))
        {
            Self::Lan
        } else {
            Self::Public
        }
    }
}

/// The node a hop would dial right now: itself, or a group's current member.
pub(super) fn member<'a>(id: &str, cfg: &Lists<'a>) -> Option<&'a ProxyNode> {
    if let Some(node) = cfg.nodes.iter().find(|n| n.id == id) {
        return Some(node);
    }
    cfg.groups.iter().find(|g| g.id == id)?;
    let picked = preview_group_resolution_with_chains(
        id,
        TransportProtocol::Tcp,
        cfg.nodes,
        cfg.groups,
        cfg.chains,
    );
    let picked = picked.resolved_node_id?;
    cfg.nodes.iter().find(|n| n.id == picked)
}

/// The node hop `i` of `hops` would dial. A group picks there with the rest of
/// the chain in view; while another hop has no node, it picks on its own.
pub(super) fn hop_member<'a>(hops: &[String], i: usize, cfg: &Lists<'a>) -> Option<&'a ProxyNode> {
    const DRAFT: &str = "chain-draft";
    let chain = ProxyChain {
        id: DRAFT.into(),
        hops: hops.to_vec(),
        ..Default::default()
    };
    let path = preview_chain_route(DRAFT, cfg.nodes, cfg.groups, std::slice::from_ref(&chain));
    let Some(path) = path else {
        return member(&hops[i], cfg);
    };
    let picked = path.via.iter().chain(std::iter::once(&path.exit)).nth(i)?;
    cfg.nodes.iter().find(|n| n.id == picked.id)
}

/// A hop's reach, also counting the local address its name was last seen at.
/// `None` when the hop has no node to dial.
pub(super) fn of_hop(app: &ProxyFilterApp, id: &str, cfg: &Lists<'_>) -> Option<Reach> {
    member(id, cfg).map(|node| of_node(app, node))
}

pub(super) fn of_node(app: &ProxyFilterApp, node: &ProxyNode) -> Reach {
    let named = Reach::of_host(&node.host);
    let (v4, v6) = app.core.node_server_ips(&node.id);
    // Fake and reserved answers from an engine's DNS say nothing about reach.
    let seen = [v4.map(IpAddr::V4), v6.map(IpAddr::V6)]
        .into_iter()
        .flatten()
        .find_map(|ip| match local_place(ip) {
            Some(Place::Loopback) => Some(Reach::Local),
            Some(Place::Lan) => Some(Reach::Lan),
            _ => None,
        });
    seen.map_or(named, |seen| seen.min(named))
}

#[cfg(test)]
mod tests {
    use super::Reach;

    #[test]
    fn hosts_are_sorted_by_where_they_can_be_dialed_from() {
        for host in [
            "127.0.0.1",
            "::1",
            "[::1]",
            "0.0.0.0",
            "localhost",
            "a.localhost",
        ] {
            assert_eq!(Reach::of_host(host), Reach::Local, "{host}");
        }
        for host in [
            "192.168.1.2",
            "10.0.0.1",
            "172.16.3.4",
            "100.64.0.1",
            "fd00::1",
            "nas",
            "pc.local",
            "r.home.arpa",
        ] {
            assert_eq!(Reach::of_host(host), Reach::Lan, "{host}");
        }
        for host in ["8.138.85.130", "proxy.example.com", "2606:4700:4700::1111"] {
            assert_eq!(Reach::of_host(host), Reach::Public, "{host}");
        }
    }
}
