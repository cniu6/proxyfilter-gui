//! Adapter and route choices backed by the current configuration snapshot.
use super::*;
use crate::ui::views::ports::listens::{self, Listen};
use crate::ui::widgets::egress_picker::{egress_picker, EgressPicker};
use crate::ui::widgets::nic_picker::{nic_picker, NicOption, NicPicked, NicPicker, NoAdapter};
use gpui_kit::prelude::FluentBuilder;
/// Addresses a port can actually use on this adapter: concrete, not loopback,
/// not link-local, and none while it is offline.
fn usable_addresses(nic: &NetworkInterfaceInfo) -> Vec<String> {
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
fn is_loopback(nic: &NetworkInterfaceInfo) -> bool {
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

pub(super) fn route_picker(
    draft: &Draft,
    cfg: &AppConfig,
    entity: &WeakEntity<ProxyFilterApp>,
) -> Div {
    let label = match &draft.route {
        RouteChoice::FollowRules => tr::route_follow().into(),
        RouteChoice::Direct => tr::route_direct().into(),
        RouteChoice::Proxy(id) => cfg
            .proxies
            .iter()
            .find(|p| p.id == *id)
            .map(|p| p.name.clone())
            .or_else(|| {
                cfg.proxy_groups
                    .iter()
                    .find(|g| g.id == *id)
                    .map(|g| g.name.clone())
            })
            .or_else(|| {
                cfg.proxy_chains
                    .iter()
                    .find(|c| c.id == *id)
                    .map(|c| crate::i18n::chains::badge(&c.name))
            })
            .unwrap_or_else(|| id.clone()),
    };
    let mut options: Vec<(String, RouteChoice)> = vec![
        (tr::route_follow().into(), RouteChoice::FollowRules),
        (tr::route_direct().into(), RouteChoice::Direct),
    ];
    options.extend(
        cfg.proxies
            .iter()
            .map(|p| (p.name.clone(), RouteChoice::Proxy(p.id.clone()))),
    );
    options.extend(
        cfg.proxy_groups
            .iter()
            .map(|g| (g.name.clone(), RouteChoice::Proxy(g.id.clone()))),
    );
    // 代理链只走 TCP；固定端口上的 UDP 会被拦截，不会绕过前面的跳。
    options.extend(cfg.proxy_chains.iter().map(|c| {
        (
            crate::i18n::chains::badge(&c.name),
            RouteChoice::Proxy(c.id.clone()),
        )
    }));
    let entity = entity.clone();
    control::picker("ports-route-picker")
        .text_label(label)
        .picker_menu(move |mut menu, _, _| {
            for (text, choice) in options.iter().cloned() {
                let handle = entity.clone();
                menu = menu.item(control::menu_item(text).on_click(move |_, _, cx| {
                    let _ = handle.update(cx, |this, cx| {
                        if let Some(draft) = &mut this.ports.draft {
                            draft.route = choice.clone();
                        }
                        cx.notify();
                    });
                }));
            }
            menu
        })
}
