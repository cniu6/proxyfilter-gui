//! The one way to pick a proxy group, chain or node anywhere in the app:
//! a dropdown with search, grouped rows that show latency and where the
//! server and the exit are, and a jump to the node page.
//!
//! `menu` holds the dropdown and its open state, `panel` draws what it shows
//! and `facts` reads what each row says. Nothing here looks anything up: the
//! rows repeat what the node page has already asked for.
mod facts;
mod menu;
mod panel;

pub(crate) use menu::{dropdown, field_trigger, single_field, Menu};
pub(crate) use panel::{render as render_panel, width as panel_width, Panel, PanelState};

use crate::i18n::{nodes as n_tr, rules::editor as tr};
use crate::ui::rule_draft::{udp_fit, UdpFit};
use proxyfilter_core::{
    preview_group_resolution_with_chains, AppConfig, ProxyGroupStrategy, TransportProtocol,
};

/// Kind of selectable upstream entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TargetKind {
    Group,
    Chain,
    Node,
}

/// Whether an upstream entry can carry UDP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowFit {
    Node(UdpFit),
    Group(bool),
    /// Whether every hop of the chain relays UDP.
    Chain(bool),
}

impl RowFit {
    pub(crate) fn pickable_udp(self) -> bool {
        matches!(
            self,
            Self::Node(UdpFit::Ready | UdpFit::Disabled) | Self::Group(true) | Self::Chain(true)
        )
    }

    pub(crate) fn udp_label(self, enabling: bool) -> &'static str {
        match self {
            Self::Node(UdpFit::Ready) | Self::Group(true) | Self::Chain(true) => "TCP+UDP",
            Self::Node(UdpFit::Disabled) if enabling => tr::udp_will_enable(),
            Self::Node(UdpFit::Disabled) => tr::udp_disabled(),
            Self::Node(UdpFit::Protocol) => tr::udp_unsupported_protocol(),
            Self::Node(UdpFit::Credentials) => tr::udp_bad_credentials(),
            Self::Group(false) => tr::udp_empty_group(),
            Self::Chain(false) => tr::udp_unsupported_chain(),
        }
    }

    pub(crate) fn capability_tag(self, udp: bool, enabling: bool) -> &'static str {
        if udp {
            self.udp_label(enabling)
        } else if matches!(
            self,
            Self::Node(UdpFit::Ready) | Self::Group(true) | Self::Chain(true)
        ) {
            "TCP+UDP"
        } else {
            "TCP"
        }
    }
}

/// Display fields only; raw upstream IDs never appear in labels.
#[derive(Debug, Clone)]
pub(crate) struct UpstreamRow {
    pub id: String,
    pub name: String,
    pub protocol: String,
    pub kind: TargetKind,
    pub fit: RowFit,
    pub tags: Vec<String>,
}

impl UpstreamRow {
    /// Whether the search box finds this row; `query` is lower case.
    fn matches(&self, query: &str) -> bool {
        if query.is_empty() {
            return true;
        }
        let mut hay = format!("{} {}", self.name, self.protocol);
        for tag in &self.tags {
            hay.push(' ');
            hay.push_str(tag);
        }
        hay.to_lowercase().contains(query)
    }
}

/// Collects proxy groups, multi-hop chains, and nodes in display order.
pub(crate) fn collect_rows(cfg: &AppConfig) -> Vec<UpstreamRow> {
    let mut all =
        Vec::with_capacity(cfg.proxies.len() + cfg.proxy_groups.len() + cfg.proxy_chains.len());
    for group in &cfg.proxy_groups {
        let strat = match group.strategy {
            ProxyGroupStrategy::Manual => n_tr::strat_manual(),
            ProxyGroupStrategy::AutoFastest => n_tr::strat_auto(),
            ProxyGroupStrategy::Failover => n_tr::strat_failover(),
            ProxyGroupStrategy::LoadBalance => n_tr::strat_lb(),
            ProxyGroupStrategy::Random => n_tr::strat_random(),
        };
        let udp_ok = preview_group_resolution_with_chains(
            &group.id,
            TransportProtocol::Udp,
            &cfg.proxies,
            &cfg.proxy_groups,
            &cfg.proxy_chains,
        )
        .resolved_node_id
        .is_some();
        all.push(UpstreamRow {
            id: group.id.clone(),
            name: group.name.clone(),
            protocol: tr::group_kind_tag(strat),
            kind: TargetKind::Group,
            fit: RowFit::Group(udp_ok),
            tags: Vec::new(),
        });
    }
    for chain in &cfg.proxy_chains {
        let udp_ok = preview_group_resolution_with_chains(
            &chain.id,
            TransportProtocol::Udp,
            &cfg.proxies,
            &cfg.proxy_groups,
            &cfg.proxy_chains,
        )
        .resolved_node_id
        .is_some();
        all.push(UpstreamRow {
            id: chain.id.clone(),
            name: chain.name.clone(),
            protocol: crate::i18n::chains::type_label(chain.hops.len()),
            kind: TargetKind::Chain,
            fit: RowFit::Chain(udp_ok),
            tags: Vec::new(),
        });
    }
    for node in &cfg.proxies {
        all.push(UpstreamRow {
            id: node.id.clone(),
            name: node.name.clone(),
            protocol: node.protocol.label().to_owned(),
            kind: TargetKind::Node,
            fit: RowFit::Node(udp_fit(node)),
            tags: node.tags.clone(),
        });
    }
    all
}

#[cfg(test)]
mod tests {
    use super::{RowFit, TargetKind, UpstreamRow};

    #[test]
    fn search_reads_name_kind_and_tags() {
        let row = UpstreamRow {
            id: "n1".into(),
            name: "Tokyo-1".into(),
            protocol: "SOCKS5".into(),
            kind: TargetKind::Node,
            fit: RowFit::Chain(false),
            tags: vec!["Home".into()],
        };
        for query in ["", "tokyo", "socks5", "home"] {
            assert!(row.matches(query), "{query}");
        }
        assert!(!row.matches("n1"), "ids are not searched");
    }
}
