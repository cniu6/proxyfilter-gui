//! Adapter and route choices backed by the current configuration snapshot.
use super::*;
use crate::ui::widgets::nic_picker::{nic_picker, NicOption, NicPicked, NicPicker, NoAdapter};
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

/// Where the port listens: loopback first, then one card per adapter address.
pub(super) fn listen_grid(
    draft: &Draft,
    nics: &[NetworkInterfaceInfo],
    loaded: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let listen_ip = validate::parse_listen(&draft.listen_field().text(cx)).map(|(ip, _)| ip);
    let chosen = draft.listen_nic_id.as_deref();
    let no_adapter = NoAdapter {
        title: tr::nic_loopback(),
        summary: "127.0.0.1",
        selected: chosen.is_none() && listen_ip.is_some_and(|ip| ip.is_loopback()),
    };
    let listen_ip = listen_ip.map(|ip| ip.to_string());
    let mut options = Vec::new();
    for nic in nics.iter().filter(|nic| !is_loopback(nic)) {
        let mine = chosen == Some(nic.id.as_str());
        let addresses = usable_addresses(nic);
        if addresses.is_empty() {
            options.push(NicOption {
                nic,
                address: None,
                selected: mine,
                enabled: false,
            });
        }
        options.extend(addresses.into_iter().map(|address| NicOption {
            nic,
            selected: mine && listen_ip.as_deref() == Some(address.as_str()),
            address: Some(address),
            enabled: true,
        }));
    }
    nic_picker(
        NicPicker {
            key: "ports-listen-nic",
            no_adapter: Some(no_adapter),
            options,
            saved: chosen.filter(|_| loaded),
        },
        |this, picked, window, cx| {
            let Some(draft) = &mut this.ports.draft else {
                return;
            };
            match picked {
                NicPicked::NoAdapter => {
                    draft.listen_nic_id = None;
                    draft.set_listen_ip("127.0.0.1", window, cx);
                }
                NicPicked::Adapter { id, address } => {
                    draft.listen_nic_id = Some(id.clone());
                    if let Some(address) = address {
                        draft.set_listen_ip(address, window, cx);
                    }
                }
            }
        },
        cx,
    )
}

/// Which adapter the port's own traffic leaves by.
pub(super) fn outbound_grid(
    draft: &Draft,
    nics: &[NetworkInterfaceInfo],
    loaded: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let chosen = draft.outbound_nic_id.as_deref();
    let options = nics
        .iter()
        .filter(|nic| !is_loopback(nic))
        .map(|nic| {
            let address = usable_addresses(nic).into_iter().next();
            NicOption {
                nic,
                selected: chosen == Some(nic.id.as_str()),
                enabled: address.is_some(),
                address,
            }
        })
        .collect();
    nic_picker(
        NicPicker {
            key: "ports-outbound-nic",
            no_adapter: Some(NoAdapter {
                title: tr::nic_system(),
                summary: tr::nic_system_hint(),
                selected: chosen.is_none(),
            }),
            options,
            saved: chosen.filter(|_| loaded),
        },
        |this, picked, _, _| {
            if let Some(draft) = &mut this.ports.draft {
                draft.outbound_nic_id = match picked {
                    NicPicked::NoAdapter => None,
                    NicPicked::Adapter { id, .. } => Some(id.clone()),
                };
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
