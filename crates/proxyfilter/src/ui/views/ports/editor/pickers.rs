//! Adapter and route choices backed by the current configuration snapshot.
use super::*;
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

pub(super) fn address_picker(
    id: &'static str,
    choices: &[AddressChoice],
    selected_nic: Option<&str>,
    selected_ip: Option<&str>,
    outbound: bool,
    entity: &WeakEntity<ProxyFilterApp>,
) -> Div {
    let label = if let Some(id) = selected_nic {
        choices
            .iter()
            .find(|c| c.nic_id == id && (outbound || selected_ip == Some(c.ip.as_str())))
            .map(|c| {
                if outbound {
                    c.nic_name.clone()
                } else {
                    format!("{} · {}", c.nic_name, c.ip)
                }
            })
            .unwrap_or_else(|| tr::nic_unavailable().into())
    } else if outbound {
        tr::nic_system().into()
    } else {
        tr::nic_select().into()
    };
    let entries: Vec<AddressChoice> = choices.to_vec();
    let selected_nic = selected_nic.map(str::to_owned);
    let selected_ip = selected_ip.map(str::to_owned);
    let entity = entity.clone();
    control::picker(id)
        .text_label(label)
        .accessibility_label(if outbound {
            tr::field_outbound_address()
        } else {
            tr::choose_address()
        })
        .picker_menu(move |mut menu, _, _| {
            if outbound {
                let handle = entity.clone();
                menu = menu.item(
                    control::menu_item(tr::nic_system())
                        .checked(selected_nic.is_none())
                        .on_click(move |_, _, cx| {
                            let _ = handle.update(cx, |this, cx| {
                                if let Some(draft) = &mut this.ports.draft {
                                    draft.outbound_nic_id = None;
                                }
                                cx.notify();
                            });
                        }),
                );
            }
            for choice in entries.iter().cloned() {
                let nic_id = choice.nic_id.clone();
                let ip = choice.ip.clone();
                let label = if outbound {
                    choice.nic_name.clone()
                } else {
                    format!("{} · {}", choice.nic_name, choice.ip)
                };
                let checked = selected_nic.as_deref() == Some(nic_id.as_str())
                    && (outbound || selected_ip.as_deref() == Some(ip.as_str()));
                let handle = entity.clone();
                let outbound_flag = outbound;
                let chosen_ip = ip.clone();
                menu = menu.item(control::menu_item(label).checked(checked).on_click(
                    move |_, window, cx| {
                        let _ = handle.update(cx, |this, cx| {
                            if let Some(draft) = &mut this.ports.draft {
                                if outbound_flag {
                                    draft.outbound_nic_id = Some(nic_id.clone());
                                } else {
                                    draft.listen_nic_id = Some(nic_id.clone());
                                    draft.set_listen_ip(&chosen_ip, window, cx);
                                }
                            }
                            cx.notify();
                        });
                    },
                ));
            }
            menu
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
