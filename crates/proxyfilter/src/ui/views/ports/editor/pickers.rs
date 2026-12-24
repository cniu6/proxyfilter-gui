//! Adapter and route choices backed by the current configuration snapshot.
use super::*;
use crate::ui::widgets::nic_card::{self, speed_label, NicCard};
use gpui_kit::prelude::FluentBuilder;
/// Concrete adapter address offered in the picker.
#[derive(Clone)]
pub(super) struct AddressChoice {
    nic_id: String,
    nic_name: String,
    ip: String,
}

/// Gather concrete, non-link-local addresses from the last background snapshot.
pub(super) fn address_choices(nics: &[NetworkInterfaceInfo], outbound: bool) -> Vec<AddressChoice> {
    let mut out = Vec::new();
    for nic in nics.iter().filter(|n| n.is_up) {
        for raw in nic.ipv4.iter().chain(&nic.ipv6) {
            let ip = raw.split('/').next().unwrap_or("").trim();
            if ip.is_empty() || ip.contains('%') {
                continue;
            }
            if let Ok(parsed) = ip.parse::<std::net::IpAddr>() {
                if parsed.is_loopback() || validate::forbidden(parsed) {
                    continue;
                }
                out.push(AddressChoice {
                    nic_id: nic.id.clone(),
                    nic_name: nic.friendly_name.clone(),
                    ip: parsed.to_string(),
                });
                if outbound {
                    break;
                }
            }
        }
    }
    out
}

/// "address · speed"; a speed the system did not report is left out.
fn address_line(ip: &str, nic: Option<&NetworkInterfaceInfo>) -> String {
    match nic.filter(|n| n.speed_mbps > 0) {
        Some(nic) => format!("{ip} · {}", speed_label(nic.speed_mbps)),
        None => ip.to_owned(),
    }
}

/// The adapter a saved port names is gone or offline: keep it visible as the
/// current choice instead of showing nothing selected.
fn gone_card(key: &'static str, cx: &App) -> Stateful<Div> {
    nic_card::card(
        NicCard {
            key,
            index: usize::MAX,
            title: tr::nic_gone().into(),
            summary: tr::nic_gone_hint().into(),
            nic: None,
            selected: true,
            enabled: false,
        },
        |_, _, _| {},
        cx,
    )
}

/// Where the port listens: loopback first, then every concrete adapter address.
pub(super) fn listen_grid(
    draft: &Draft,
    nics: &[NetworkInterfaceInfo],
    loaded: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let choices = address_choices(nics, false);
    let listen_ip = validate::parse_listen(&draft.listen_field().text(cx)).map(|(ip, _)| ip);
    let selected_nic = draft.listen_nic_id.as_deref();
    let loopback = nic_card::card(
        NicCard {
            key: "ports-listen-loopback",
            index: 0,
            title: tr::nic_loopback().into(),
            summary: "127.0.0.1".into(),
            nic: None,
            selected: selected_nic.is_none() && listen_ip.is_some_and(|ip| ip.is_loopback()),
            enabled: true,
        },
        cx.listener(|this, _, window, cx| {
            if let Some(draft) = &mut this.ports.draft {
                draft.listen_nic_id = None;
                draft.set_listen_ip("127.0.0.1", window, cx);
            }
            cx.notify();
        }),
        cx,
    );
    let listen_ip = listen_ip.map(|ip| ip.to_string());
    let gone = loaded && selected_nic.is_some_and(|id| !choices.iter().any(|c| c.nic_id == id));
    nic_card::grid()
        .child(loopback)
        .children(
            choices
                .iter()
                .enumerate()
                .map(|(index, choice)| {
                    let nic = nics.iter().find(|n| n.id == choice.nic_id);
                    let nic_id = choice.nic_id.clone();
                    let ip = choice.ip.clone();
                    nic_card::card(
                        NicCard {
                            key: "ports-listen-nic",
                            index,
                            title: choice.nic_name.clone(),
                            summary: address_line(&choice.ip, nic),
                            nic,
                            selected: selected_nic == Some(choice.nic_id.as_str())
                                && listen_ip.as_deref() == Some(choice.ip.as_str()),
                            enabled: true,
                        },
                        cx.listener(move |this, _, window, cx| {
                            if let Some(draft) = &mut this.ports.draft {
                                draft.listen_nic_id = Some(nic_id.clone());
                                draft.set_listen_ip(&ip, window, cx);
                            }
                            cx.notify();
                        }),
                        cx,
                    )
                })
                .collect::<Vec<_>>(),
        )
        .when(gone, |grid| grid.child(gone_card("ports-listen-gone", cx)))
}

/// Which adapter the port's own traffic leaves by.
pub(super) fn outbound_grid(
    draft: &Draft,
    nics: &[NetworkInterfaceInfo],
    loaded: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let choices = address_choices(nics, true);
    let selected_nic = draft.outbound_nic_id.as_deref();
    let system = nic_card::card(
        NicCard {
            key: "ports-outbound-system",
            index: 0,
            title: tr::nic_system().into(),
            summary: tr::nic_system_hint().into(),
            nic: None,
            selected: selected_nic.is_none(),
            enabled: true,
        },
        cx.listener(|this, _, _, cx| {
            if let Some(draft) = &mut this.ports.draft {
                draft.outbound_nic_id = None;
            }
            cx.notify();
        }),
        cx,
    );
    let gone = loaded && selected_nic.is_some_and(|id| !choices.iter().any(|c| c.nic_id == id));
    nic_card::grid()
        .child(system)
        .children(
            choices
                .iter()
                .enumerate()
                .map(|(index, choice)| {
                    let nic = nics.iter().find(|n| n.id == choice.nic_id);
                    let nic_id = choice.nic_id.clone();
                    nic_card::card(
                        NicCard {
                            key: "ports-outbound-nic",
                            index,
                            title: choice.nic_name.clone(),
                            summary: address_line(&choice.ip, nic),
                            nic,
                            selected: selected_nic == Some(choice.nic_id.as_str()),
                            enabled: true,
                        },
                        cx.listener(move |this, _, _, cx| {
                            if let Some(draft) = &mut this.ports.draft {
                                draft.outbound_nic_id = Some(nic_id.clone());
                            }
                            cx.notify();
                        }),
                        cx,
                    )
                })
                .collect::<Vec<_>>(),
        )
        .when(gone, |grid| {
            grid.child(gone_card("ports-outbound-gone", cx))
        })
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
