//! What a picker row says beside its name: the latency, the member a group
//! uses now, and where the server and the exit are. All of it is what the
//! node page already knows; opening a dropdown asks nothing.
use super::TargetKind;
use crate::core::ip_info::Place;
use crate::i18n::nodes as tr;
use crate::ui::ProxyFilterApp;
use proxyfilter_core::{preview_group_resolution_with_chains, TransportProtocol};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Health {
    Up,
    Down,
    Unknown,
}

impl Health {
    /// The node page's reading of a probe result.
    fn of(healthy: bool, latency_ms: Option<u32>) -> Self {
        match (healthy, latency_ms) {
            (true, _) => Self::Up,
            (false, Some(_)) => Self::Down,
            (false, None) => Self::Unknown,
        }
    }
}

/// One address of a row: the server's or the exit's.
#[derive(Debug, Clone)]
pub(super) enum Spot {
    /// Why there is no address to show.
    Missing(&'static str),
    At {
        ip: IpAddr,
        /// There is an address of the other family too.
        more: bool,
        place: Option<Place>,
    },
}

impl Spot {
    pub(super) fn place(&self) -> Option<&Place> {
        match self {
            Self::At { place, .. } => place.as_ref(),
            Self::Missing(_) => None,
        }
    }

    fn new(
        v4: Option<Ipv4Addr>,
        v6: Option<Ipv6Addr>,
        missing: &'static str,
        place: impl FnOnce(IpAddr) -> Option<Place>,
    ) -> Self {
        match v4.map(IpAddr::V4).or(v6.map(IpAddr::V6)) {
            Some(ip) => Self::At {
                ip,
                more: v4.is_some() && v6.is_some(),
                place: place(ip),
            },
            None => Self::Missing(missing),
        }
    }
}

pub(super) struct Facts {
    pub status: String,
    pub health: Health,
    /// The member a group uses now.
    pub member: Option<String>,
    /// `None` when there is no endpoint to describe.
    pub spots: Option<(Spot, Spot)>,
}

fn status(health: Health, latency_ms: Option<u32>, probe: Option<String>) -> String {
    match (health, latency_ms, probe) {
        (Health::Up, Some(ms), _) => tr::measured(ms),
        (_, _, Some(label)) => label,
        (Health::Up, None, None) => tr::online().to_owned(),
        (Health::Down, _, None) => tr::unavailable().to_owned(),
        _ => tr::not_probed().to_owned(),
    }
}

/// Facts of one node or chain; a group answers with the member it uses.
pub(super) fn facts(app: &ProxyFilterApp, id: &str, kind: TargetKind, udp: bool) -> Facts {
    match kind {
        TargetKind::Group => group_facts(app, id, udp),
        TargetKind::Node | TargetKind::Chain => endpoint_facts(app, id),
    }
}

fn group_facts(app: &ProxyFilterApp, id: &str, udp: bool) -> Facts {
    let (resolution, member) = {
        let cfg = app.core.config.read();
        let resolution = preview_group_resolution_with_chains(
            id,
            if udp {
                TransportProtocol::Udp
            } else {
                TransportProtocol::Tcp
            },
            &cfg.proxies,
            &cfg.proxy_groups,
            &cfg.proxy_chains,
        );
        let member = resolution.resolved_node_id.as_ref().and_then(|member| {
            cfg.proxies
                .iter()
                .find(|n| &n.id == member)
                .map(|n| (member.clone(), n.name.clone()))
                .or_else(|| {
                    cfg.proxy_chains
                        .iter()
                        .find(|c| &c.id == member)
                        .map(|c| (member.clone(), c.name.clone()))
                })
        });
        (resolution, member)
    };
    match member {
        Some((member, name)) => Facts {
            member: Some(name),
            ..endpoint_facts(app, &member)
        },
        None => Facts {
            status: if resolution.fallback_direct {
                tr::resolved_direct().to_owned()
            } else {
                tr::resolved_none().to_owned()
            },
            health: if resolution.fallback_direct {
                Health::Unknown
            } else {
                Health::Down
            },
            member: None,
            spots: None,
        },
    }
}

fn endpoint_facts(app: &ProxyFilterApp, id: &str) -> Facts {
    // The lock is let go before the core is asked anything else.
    let (healthy, latency_ms, entry) = {
        let cfg = app.core.config.read();
        if let Some(node) = cfg.proxies.iter().find(|n| n.id == id) {
            (node.healthy, node.latency_ms, Some(node.id.clone()))
        } else if let Some(chain) = cfg.proxy_chains.iter().find(|c| c.id == id) {
            // This computer connects to the first hop.
            let first = chain
                .hops
                .first()
                .filter(|hop| cfg.proxies.iter().any(|n| &n.id == *hop))
                .cloned();
            (chain.healthy, chain.latency_ms, first)
        } else {
            (false, None, None)
        }
    };
    let health = Health::of(healthy, latency_ms);
    let exit = app.core.node_ips(id);
    let exit_missing = if exit.running {
        tr::exit_running()
    } else if exit.failed {
        tr::exit_failed()
    } else {
        tr::exit_unknown()
    };
    let shown = !exit.running && !exit.failed;
    let (v4, v6) = entry
        .map(|entry| app.core.node_server_ips(&entry))
        .unwrap_or_default();
    let place = |ip| app.core.known_place(ip);
    Facts {
        status: status(health, latency_ms, app.core.probe_status(id)),
        health,
        member: None,
        spots: Some((
            Spot::new(
                exit.v4.filter(|_| shown),
                exit.v6.filter(|_| shown),
                exit_missing,
                place,
            ),
            Spot::new(v4, v6, tr::server_unknown(), place),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::{status, Health, Spot};
    use crate::i18n::{nodes as tr, with_locale, Locale};

    #[test]
    fn a_row_reads_its_probe_like_the_node_page() {
        with_locale(Locale::En, || {
            assert_eq!(status(Health::Up, Some(12), None), "12 ms");
            assert_eq!(status(Health::Unknown, None, None), tr::not_probed());
            assert_eq!(status(Health::Down, Some(9), None), tr::unavailable());
            assert_eq!(status(Health::Unknown, None, Some("…".into())), "…");
        });
    }

    #[test]
    fn a_missing_address_says_why_and_two_families_are_marked() {
        with_locale(Locale::En, || {
            let none = Spot::new(None, None, tr::exit_unknown(), |_| unreachable!());
            assert!(matches!(none, Spot::Missing(text) if text == tr::exit_unknown()));
            let both = Spot::new(
                Some("203.0.113.7".parse().unwrap()),
                Some("2001:db8::7".parse().unwrap()),
                tr::exit_unknown(),
                |_| None,
            );
            assert!(matches!(both, Spot::At { more: true, ip, .. } if ip.is_ipv4()));
        });
    }
}
