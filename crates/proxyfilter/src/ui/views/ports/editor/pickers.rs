//! Adapter and route choices backed by the current configuration snapshot.
use super::*;
use crate::ui::views::ports::listens::{self, Listen};
use crate::ui::widgets::egress_picker::{egress_picker, EgressPicker};
use crate::ui::widgets::nic_picker::{nic_picker, NicOption, NicPicked, NicPicker, NoAdapter};
use crate::ui::widgets::segmented::segmented;
use crate::ui::widgets::upstream_picker;
use gpui_kit::prelude::FluentBuilder;
/// Addresses a port can actually use on this adapter: concrete, not loopback,
/// not link-local, and none while it is offline.
pub(in crate::ui::views::ports) fn usable_addresses(nic: &NetworkInterfaceInfo) -> Vec<String> {
    if !nic.is_up {
        return Vec::new();
    }
    nic.ipv4
        .iter()
        .chain(&nic.ipv6)
        .filter_map(|raw| {
            let ip = raw.split('/').next().unwrap_or("").trim();
            ip.parse::<std::net::IpAddr>().ok()
        })
        .filter(|ip| !ip.is_loopback() && !validate::forbidden(*ip))
        .map(|ip| ip.to_string())
        .collect()
}

/// The loopback adapter is not offered: the first card already stands for it.
pub(in crate::ui::views::ports) fn is_loopback(nic: &NetworkInterfaceInfo) -> bool {
    let mut addresses = nic.ipv4.iter().chain(&nic.ipv6).peekable();
    addresses.peek().is_some()
        && addresses.all(|raw| {
            raw.split('/')
                .next()
                .and_then(|ip| ip.trim().parse::<std::net::IpAddr>().ok())
                .is_some_and(|ip| ip.is_loopback())
        })
}

/// Whether a card stands for this address of the draft.
fn has_card(listen: &Listen, nics: &[NetworkInterfaceInfo]) -> bool {
    let (ip, nic_id) = listen;
    match nic_id {
        None => ip.is_loopback(),
        Some(id) => nics
            .iter()
            .find(|nic| nic.id == *id)
            .is_some_and(|nic| usable_addresses(nic).contains(&ip.to_string())),
    }
}

/// Where the port listens: loopback and one card per adapter address, any
/// number of them together.
pub(super) fn listen_grid(
    draft: &Draft,
    nics: &[NetworkInterfaceInfo],
    loaded: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let chosen = draft.listens(cx);
    let selected = |id: &str, address: &str| {
        chosen
            .iter()
            .any(|(ip, nic)| nic.as_deref() == Some(id) && ip.to_string() == address)
    };
    let no_adapter = NoAdapter {
        title: tr::nic_loopback(),
        summary: "127.0.0.1",
        selected: chosen
            .iter()
            .any(|(ip, nic)| nic.is_none() && ip.is_loopback()),
    };
    let mut options = Vec::new();
    for nic in nics.iter().filter(|nic| !is_loopback(nic)) {
        let addresses = usable_addresses(nic);
        if addresses.is_empty() {
            options.push(NicOption {
                nic,
                address: None,
                selected: false,
                enabled: false,
                order: None,
            });
        }
        options.extend(addresses.into_iter().map(|address| NicOption {
            nic,
            selected: selected(&nic.id, &address),
            address: Some(address),
            enabled: true,
            order: None,
        }));
    }
    let nics_now = nics.to_vec();
    let grid = nic_picker(
        NicPicker {
            key: "ports-listen-nic",
            no_adapter: Some(no_adapter),
            options,
            gone: loaded && !chosen.iter().all(|listen| has_card(listen, nics)),
        },
        move |this, picked, window, cx| {
            let Some(draft) = &mut this.ports.draft else {
                return;
            };
            let mut next = draft.listens(cx);
            match picked {
                NicPicked::NoAdapter => listens::toggle_loopback(&mut next),
                NicPicked::Adapter { id, address } => {
                    let Some(ip) = address.as_deref().and_then(|a| a.parse().ok()) else {
                        return;
                    };
                    listens::toggle(&mut next, (ip, Some(id.clone())));
                }
                NicPicked::Gone => {
                    next.retain(|listen| has_card(listen, &nics_now));
                    if next.is_empty() {
                        listens::toggle_loopback(&mut next);
                    }
                }
            }
            draft.set_listens(next, window, cx);
        },
        cx,
    );
    let several = !draft.more_listen.is_empty();
    let number = validate::parse_listen(&draft.listen_field().text(cx)).map(|(_, p)| p);
    v_flex()
        .gap_2()
        .child(grid)
        .child(hint(tr::nic_multi_hint(), cx))
        .when_some(number.filter(|_| several), |column, port| {
            let all: Vec<String> = chosen
                .iter()
                .map(|(ip, _)| std::net::SocketAddr::new(*ip, port).to_string())
                .collect();
            column.child(hint(tr::listening_at(all.join(", ")), cx))
        })
}

/// Which adapters the port's own traffic leaves by.
pub(super) fn outbound_grid(
    draft: &Draft,
    nics: &[NetworkInterfaceInfo],
    loaded: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let options = nics
        .iter()
        .filter(|nic| !is_loopback(nic))
        .map(|nic| {
            let address = usable_addresses(nic).into_iter().next();
            NicOption {
                nic,
                selected: false,
                enabled: address.is_some(),
                address,
                order: None,
            }
        })
        .collect();
    egress_picker(
        EgressPicker {
            key: "ports-outbound-nic",
            value: draft.outbound_nic_id.as_deref(),
            no_adapter: Some((tr::nic_system(), tr::nic_system_hint())),
            options,
            loaded,
        },
        |this, value| {
            if let Some(draft) = &mut this.ports.draft {
                draft.outbound_nic_id = value;
            }
        },
        cx,
    )
}

pub(super) fn route_picker(draft: &Draft, cfg: &AppConfig, cx: &Context<ProxyFilterApp>) -> Div {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Kind {
        FollowRules,
        Direct,
        Proxy,
    }
    let current = match &draft.route {
        RouteChoice::FollowRules => Kind::FollowRules,
        RouteChoice::Direct => Kind::Direct,
        RouteChoice::Proxy(_) => Kind::Proxy,
    };
    let options = [
        (Kind::FollowRules, tr::route_follow()),
        (Kind::Direct, tr::route_direct()),
        (Kind::Proxy, crate::i18n::rules::editor::proxy()),
    ];
    let mut block = v_flex().gap_2().child(segmented(
        "ports-route-kind",
        &options,
        current,
        move |this, kind, _, _| {
            if let Some(draft) = &mut this.ports.draft {
                draft.route = match kind {
                    Kind::FollowRules => RouteChoice::FollowRules,
                    Kind::Direct => RouteChoice::Direct,
                    Kind::Proxy => match &draft.route {
                        RouteChoice::Proxy(id) => RouteChoice::Proxy(id.clone()),
                        _ => RouteChoice::Proxy(String::new()),
                    },
                };
            }
        },
        cx,
    ));
    if let RouteChoice::Proxy(selected_id) = &draft.route {
        block = block.child(upstream_picker::single_picker(
            "ports-upstream",
            cfg,
            (!selected_id.is_empty()).then_some(selected_id.as_str()),
            false,
            &draft.route_scroll,
            |this, id| {
                if let Some(draft) = &mut this.ports.draft {
                    draft.route = RouteChoice::Proxy(id);
                }
            },
            cx,
        ));
    }
    block
}
