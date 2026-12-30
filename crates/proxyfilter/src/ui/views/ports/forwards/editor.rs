//! Inline editor, NIC & client allowlist validation, and save flow for port forwards.
use super::confirm::ForwardConfirm;
use crate::i18n::{common, ports as tr};
use crate::ui::components::hint;
use crate::ui::fields::Field;
use crate::ui::tokens::{BODY, CAPTION, CARD_RADIUS, SECTION_TITLE};
use crate::ui::views::ports::editor::pickers::{is_loopback, usable_addresses};
use crate::ui::views::ports::model::{self, RouteChoice};
use crate::ui::views::ports::validate;
use crate::ui::widgets::control::{self, ControlExt};
use crate::ui::widgets::egress_picker::{egress_picker, EgressPicker};
use crate::ui::widgets::nic_picker::{nic_picker, NicOption, NicPicked, NicPicker, NoAdapter};
use crate::ui::widgets::segmented::segmented;
use crate::ui::widgets::suggest::{
    self, host_suggestions, listen_suggestions, port_suggestions, LocalNicAddr, SavedNodeHint,
    Suggestion, SuggestionGroup,
};
use crate::ui::widgets::upstream_picker;
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    theme::ActiveTheme,
    v_flex, Disableable, StyledExt,
};
use gpui_kit::*;
use proxyfilter_core::issue::Issue;
use proxyfilter_core::{
    AppConfig, NetworkInterfaceInfo, PortForward, PortForwardProtocol, MAX_PORT_FORWARDS,
};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::rc::Rc;

/// Editable draft for one port-forwarding rule.
pub(in crate::ui) struct ForwardDraft {
    pub editing_id: Option<String>,
    pub original: PortForward,
    pub name: Field,
    pub listen: Field,
    pub clients: Field,
    pub listen_nic_id: Option<String>,
    pub target_host: Field,
    pub target_port: Field,
    pub protocol: PortForwardProtocol,
    pub route: RouteChoice,
    pub route_scroll: UniformListScrollHandle,
    pub outbound_nic_id: Option<String>,
    pub enabled: bool,
    pub error: Option<&'static str>,
    pub revision: u64,
}

impl ForwardDraft {
    pub(in crate::ui) fn new(
        source: Option<&PortForward>,
        revision: u64,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let base = source.cloned().unwrap_or_else(|| PortForward {
            id: crate::ui::fields::fresh_id("fwd"),
            ..PortForward::default()
        });
        let route = if base.follow_rules {
            RouteChoice::FollowRules
        } else if let Some(id) = base.proxy_id.clone() {
            RouteChoice::Proxy(id)
        } else {
            RouteChoice::Direct
        };
        let port_text = if base.target_port > 0 {
            base.target_port.to_string()
        } else {
            String::new()
        };
        Self {
            editing_id: source.map(|f| f.id.clone()),
            name: Field::new(base.name.clone(), tr::name_placeholder, window, cx),
            listen: Field::new_no_space(
                base.listen_addr.clone(),
                tr::listen_placeholder,
                window,
                cx,
            ),
            clients: Field::new(
                base.allowed_clients.join(", "),
                tr::clients_placeholder,
                window,
                cx,
            ),
            listen_nic_id: base.listen_nic_id.clone(),
            target_host: Field::new_host(
                base.target_host.clone(),
                tr::fwd_target_host_hint,
                window,
                cx,
            ),
            target_port: Field::new_port(port_text, tr::fwd_target_port_hint, window, cx),
            protocol: base.protocol,
            route,
            route_scroll: UniformListScrollHandle::new(),
            outbound_nic_id: base.outbound_nic_id.clone(),
            enabled: base.enabled,
            error: None,
            revision,
            original: base,
        }
    }

    pub(in crate::ui) fn refresh(&self, window: &mut Window, cx: &mut App) {
        self.name.refresh(window, cx);
        self.listen.refresh(window, cx);
        self.clients.refresh(window, cx);
        self.target_host.refresh(window, cx);
        self.target_port.refresh(window, cx);
    }

    fn reaches_network(&self, cx: &App) -> bool {
        self.listen_nic_id.is_some()
            || validate::parse_listen(&self.listen.text(cx))
                .is_some_and(|(ip, _)| !ip.is_loopback())
            || !self.clients.text(cx).trim().is_empty()
    }

    pub(super) fn build(
        &self,
        cfg: &AppConfig,
        nics: &[NetworkInterfaceInfo],
        cx: &App,
    ) -> Result<PortForward, &'static str> {
        let name = self.name.text(cx).trim().to_owned();
        if name.is_empty() || name.len() > 256 || name.chars().any(char::is_control) {
            return Err(tr::err_name());
        }
        let listen_raw = self.listen.text(cx).trim().to_owned();
        let Some((listen_ip, listen_port)) = validate::parse_listen(&listen_raw) else {
            return Err(tr::err_invalid_addr());
        };
        let listen = SocketAddr::new(listen_ip, listen_port);
        validate::check_listen(listen_ip, self.listen_nic_id.as_deref(), nics)
            .map_err(validate::Invalid::message)?;
        let raw_clients = validate::split_clients(&self.clients.text(cx));
        let allowed_clients =
            validate::check_clients(&raw_clients, &[(listen_ip, self.listen_nic_id.as_deref())])
                .map_err(validate::Invalid::message)?;
        let target_host = self.target_host.text(cx).trim().to_owned();
        if target_host.is_empty()
            || target_host
                .chars()
                .any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(tr::fwd_err_target());
        }
        let target_port: u16 = self
            .target_port
            .text(cx)
            .trim()
            .parse()
            .ok()
            .filter(|&p| p > 0)
            .ok_or_else(tr::fwd_err_target)?;
        let (follow_rules, proxy_id) = match &self.route {
            RouteChoice::FollowRules => (true, None),
            RouteChoice::Direct => (false, None),
            RouteChoice::Proxy(id) => {
                let exists = cfg.proxies.iter().any(|p| p.id == *id)
                    || cfg.proxy_groups.iter().any(|g| g.id == *id)
                    || cfg.proxy_chains.iter().any(|c| c.id == *id);
                if id.is_empty() || !exists {
                    return Err(tr::err_proxy_missing());
                }
                (false, Some(id.clone()))
            }
        };
        let candidate = PortForward {
            id: self.original.id.clone(),
            name,
            enabled: self.enabled,
            listen_addr: listen_raw,
            listen_nic_id: self.listen_nic_id.clone(),
            allowed_clients,
            protocol: self.protocol,
            target_host,
            target_port,
            follow_rules,
            proxy_id,
            outbound_nic_id: self.outbound_nic_id.clone(),
        };
        if candidate.loops_to_self(listen) {
            return Err(tr::fwd_err_loop());
        }
        candidate
            .binding()
            .map_err(|err| match err.downcast_ref::<Issue>() {
                Some(Issue::PortClients) => tr::err_nonloopback_clients(),
                _ => tr::err_invalid_addr(),
            })?;
        if self.editing_id.is_none() && cfg.port_forwards.len() >= MAX_PORT_FORWARDS {
            return Err(tr::fwd_max_reached());
        }
        if candidate.enabled {
            check_conflicts(&candidate, listen, cfg)?;
        }
        Ok(candidate)
    }
}

fn check_conflicts(
    candidate: &PortForward,
    listen: SocketAddr,
    cfg: &AppConfig,
) -> Result<(), &'static str> {
    if candidate.protocol.accepts_tcp() {
        if validate::primary_mixed_addr(cfg)
            .is_some_and(|p| p.port() == listen.port() && p.ip() == listen.ip().to_canonical())
        {
            return Err(validate::Invalid::PortMixed.message());
        }
        if cfg.proxy_ports.iter().any(|p| {
            p.enabled
                && p.addresses().iter().any(|a| {
                    a.port() == listen.port() && a.ip().to_canonical() == listen.ip().to_canonical()
                })
        }) {
            return Err(tr::err_dup_addr());
        }
    }
    if cfg.port_forwards.iter().any(|other| {
        other.enabled
            && other.id != candidate.id
            && other.protocol.overlaps(candidate.protocol)
            && same_listen_addr(&other.listen_addr, &candidate.listen_addr)
    }) {
        return Err(tr::err_dup_addr());
    }
    Ok(())
}

pub(super) fn same_listen_addr(a: &str, b: &str) -> bool {
    match (
        a.trim().parse::<SocketAddr>(),
        b.trim().parse::<SocketAddr>(),
    ) {
        (Ok(left), Ok(right)) => {
            left.port() == right.port() && left.ip().to_canonical() == right.ip().to_canonical()
        }
        _ => a.trim() == b.trim(),
    }
}

fn listen_grid(
    draft: &ForwardDraft,
    nics: &[NetworkInterfaceInfo],
    loaded: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let parsed = validate::parse_listen(&draft.listen.text(cx));
    let current_ip = parsed.map(|(ip, _)| ip);
    let loopback_selected =
        draft.listen_nic_id.is_none() && current_ip.is_some_and(|ip| ip.is_loopback());
    let has_card = match &draft.listen_nic_id {
        None => current_ip.is_some_and(|ip| ip.is_loopback()),
        Some(id) => nics.iter().find(|n| n.id == *id).is_some_and(|nic| {
            current_ip.is_some_and(|ip| usable_addresses(nic).contains(&ip.to_string()))
        }),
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
            selected: draft.listen_nic_id.as_deref() == Some(nic.id.as_str())
                && current_ip.is_some_and(|ip| ip.to_string() == address),
            address: Some(address),
            enabled: true,
            order: None,
        }));
    }
    let grid = nic_picker(
        NicPicker {
            key: "forward-listen-nic",
            no_adapter: Some(NoAdapter {
                title: tr::nic_loopback(),
                summary: "127.0.0.1",
                selected: loopback_selected,
            }),
            options,
            gone: loaded && draft.listen_nic_id.is_some() && !has_card,
        },
        move |this, picked, window, cx| {
            let Some(d) = &mut this.ports.forward_draft else {
                return;
            };
            let port = validate::parse_listen(&d.listen.text(cx))
                .map(|(_, p)| p)
                .unwrap_or(9000);
            match picked {
                NicPicked::NoAdapter | NicPicked::Gone => {
                    d.listen_nic_id = None;
                    d.listen.set_text(
                        SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port).to_string(),
                        window,
                        cx,
                    );
                    d.clients.set_text("", window, cx);
                }
                NicPicked::Adapter { id, address } => {
                    let Some(ip) = address.as_deref().and_then(|a| a.parse::<IpAddr>().ok()) else {
                        return;
                    };
                    d.listen_nic_id = Some(id.clone());
                    d.listen
                        .set_text(SocketAddr::new(ip, port).to_string(), window, cx);
                }
            }
        },
        cx,
    );
    v_flex()
        .gap_1()
        .child(grid)
        .child(hint(tr::fwd_listen_single_hint(), cx))
}

/// Renders the inline editor card for creating or editing a port forward.
pub(super) fn render(
    app: &ProxyFilterApp,
    draft: &ForwardDraft,
    cfg: &AppConfig,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let theme = cx.theme();
    let nics = app.ports.nics.clone().unwrap_or_default();
    let loaded = app.ports.nics.is_some();
    let proto_options = [
        (PortForwardProtocol::Both, "TCP+UDP"),
        (PortForwardProtocol::Tcp, "TCP"),
        (PortForwardProtocol::Udp, "UDP"),
    ];
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum RouteKind {
        Direct,
        FollowRules,
        Proxy,
    }
    let route_kind = match &draft.route {
        RouteChoice::Direct => RouteKind::Direct,
        RouteChoice::FollowRules => RouteKind::FollowRules,
        RouteChoice::Proxy(_) => RouteKind::Proxy,
    };
    let route_options = [
        (RouteKind::Direct, tr::route_direct()),
        (RouteKind::FollowRules, tr::route_follow()),
        (RouteKind::Proxy, crate::i18n::rules::editor::proxy()),
    ];
    let mut route_block = v_flex().gap_2().child(segmented(
        "forward-route-kind",
        &route_options,
        route_kind,
        move |this, kind, _, _| {
            if let Some(d) = &mut this.ports.forward_draft {
                d.route = match kind {
                    RouteKind::Direct => RouteChoice::Direct,
                    RouteKind::FollowRules => RouteChoice::FollowRules,
                    RouteKind::Proxy => match &d.route {
                        RouteChoice::Proxy(id) => RouteChoice::Proxy(id.clone()),
                        _ => RouteChoice::Proxy(String::new()),
                    },
                };
            }
        },
        cx,
    ));
    if let RouteChoice::Proxy(selected) = &draft.route {
        route_block = route_block.child(upstream_picker::single_picker(
            "forward-upstream",
            cfg,
            (!selected.is_empty()).then_some(selected.as_str()),
            draft.protocol == PortForwardProtocol::Udp,
            &draft.route_scroll,
            |this, id| {
                if let Some(d) = &mut this.ports.forward_draft {
                    d.route = RouteChoice::Proxy(id);
                }
            },
            cx,
        ));
    }
    let egress_options = nics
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
    let reaches_network = draft.reaches_network(cx);
    let mut form = v_flex()
        .gap_2()
        .p_3()
        .rounded(CARD_RADIUS)
        .bg(theme.secondary)
        .border_1()
        .border_color(theme.border)
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(div().text_size(SECTION_TITLE).font_semibold().child(
                    if draft.editing_id.is_some() {
                        tr::fwd_editor_edit()
                    } else {
                        tr::fwd_editor_new()
                    },
                ))
                .child(
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .child(control::refresh_button(
                            "forward-editor-refresh-nics-spin",
                            Button::new("forward-editor-refresh-nics")
                                .icon(AssetIcon::RefreshCw)
                                .text_label(if app.ports.refreshing {
                                    tr::nic_refreshing()
                                } else {
                                    tr::refresh_nics()
                                })
                                .disabled(app.ports.refreshing),
                            cx.listener(|this, _, window, cx| {
                                model::spawn_nic_refresh(&mut this.ports, window, cx);
                            }),
                            AssetIcon::RefreshCw,
                            app.ports.refreshing,
                            cx,
                        ))
                        .child(
                            Button::new("forward-editor-cancel")
                                .icon(AssetIcon::ArrowLeft)
                                .text_label(common::cancel())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ports.forward_draft = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("forward-editor-save")
                                .primary()
                                .icon(AssetIcon::Check)
                                .text_label(tr::save())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    save(this, window, cx);
                                })),
                        ),
                ),
        );
    let nic_addrs = Rc::new(LocalNicAddr::from_nics(&nics));
    let used_addrs = Rc::new({
        let mut used: Vec<String> = cfg
            .port_forwards
            .iter()
            .filter(|f| draft.editing_id.as_deref() != Some(f.id.as_str()))
            .map(|f| f.listen_addr.clone())
            .collect();
        used.extend(
            cfg.proxy_ports
                .iter()
                .flat_map(|p| p.addresses().into_iter().map(|a| a.to_string())),
        );
        if let Some(primary) = validate::primary_mixed_addr(cfg) {
            used.push(primary.to_string());
        }
        used
    });
    let entity = cx.entity().downgrade();
    form = form
        .child(
            v_flex()
                .gap_1()
                .child(hint(tr::field_name(), cx))
                .child(control::input(&draft.name.entity(), tr::field_name())),
        )
        .child(
            v_flex().gap_1().child(hint(tr::field_listen(), cx)).child(
                suggest::SuggestInput::input(
                    &draft.listen.entity(),
                    tr::field_listen(),
                    move |query, typed| {
                        listen_suggestions(query, typed, true, None, &used_addrs, &nic_addrs)
                    },
                )
                .common_heading(common::suggest_common_listens())
                .min_popup_width(px(280.))
                .on_pick(move |item: &Suggestion, window, cx| {
                    let nic_id = item.paired_nic_id.clone();
                    let picked = item.value.clone();
                    let _ = entity.update(cx, |this, cx| {
                        let Some(d) = &mut this.ports.forward_draft else {
                            return;
                        };
                        if let Some(id) = nic_id {
                            d.listen_nic_id = Some(id);
                        } else if validate::parse_listen(&picked)
                            .is_some_and(|(ip, _)| ip.is_loopback())
                        {
                            d.listen_nic_id = None;
                            if !d.clients.text(cx).is_empty() {
                                d.clients.set_text("", window, cx);
                            }
                        }
                        cx.notify();
                    });
                }),
            ),
        )
        .child(
            v_flex()
                .gap_1()
                .child(hint(tr::field_listen_address(), cx))
                .child(listen_grid(draft, &nics, loaded, cx)),
        );
    if reaches_network {
        form = form
            .child(draft.clients.render(tr::field_clients(), cx))
            .child(hint(tr::fwd_clients_warning(), cx));
    }
    let saved_nodes = Rc::new(SavedNodeHint::from_proxies(&cfg.proxies));
    let nodes_for_host = Rc::clone(&saved_nodes);
    let nodes_for_port = saved_nodes;
    let current_host = draft.target_host.text(cx);
    let target_port_entity = draft.target_port.entity();
    form = form
        .child(
            h_flex()
                .gap_2()
                .flex_wrap()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(180.))
                        .gap_1()
                        .child(hint(tr::fwd_target_host(), cx))
                        .child(
                            suggest::SuggestInput::input(
                                &draft.target_host.entity(),
                                tr::fwd_target_host(),
                                move |query, typed| {
                                    host_suggestions(query, typed, &nodes_for_host, None)
                                },
                            )
                            .common_heading(common::suggest_common_hosts())
                            .min_popup_width(px(280.))
                            .on_pick(
                                move |item: &Suggestion, window, cx| {
                                    if let Some(p) = item.paired_port {
                                        let is_quick = item.group == SuggestionGroup::QuickFill;
                                        let empty =
                                            target_port_entity.read(cx).value().trim().is_empty();
                                        if is_quick || empty {
                                            target_port_entity.update(cx, |s, cx| {
                                                s.set_value(p.to_string(), window, cx)
                                            });
                                        }
                                    }
                                },
                            ),
                        ),
                )
                .child(
                    v_flex()
                        .w(px(140.))
                        .gap_1()
                        .child(hint(tr::fwd_target_port(), cx))
                        .child(
                            suggest::SuggestInput::input(
                                &draft.target_port.entity(),
                                tr::fwd_target_port(),
                                move |query, typed| {
                                    port_suggestions(
                                        query,
                                        typed,
                                        None,
                                        Some(current_host.as_str()),
                                        &nodes_for_port,
                                    )
                                },
                            )
                            .common_heading(common::suggest_common_ports())
                            .min_popup_width(px(240.)),
                        ),
                ),
        )
        .child(
            v_flex()
                .gap_1()
                .child(hint(tr::fwd_protocol(), cx))
                .child(segmented(
                    "forward-proto",
                    &proto_options,
                    draft.protocol,
                    |this, protocol, _, _| {
                        if let Some(d) = &mut this.ports.forward_draft {
                            d.protocol = protocol;
                        }
                    },
                    cx,
                )),
        )
        .child(
            v_flex()
                .gap_1()
                .child(hint(tr::field_route(), cx))
                .child(route_block),
        )
        .child(
            v_flex()
                .gap_1()
                .child(hint(tr::field_outbound_address(), cx))
                .child(egress_picker(
                    EgressPicker {
                        key: "forward-outbound-nic",
                        value: draft.outbound_nic_id.as_deref(),
                        no_adapter: Some((tr::nic_system(), tr::nic_system_hint())),
                        options: egress_options,
                        loaded,
                    },
                    |this, value| {
                        if let Some(d) = &mut this.ports.forward_draft {
                            d.outbound_nic_id = value;
                        }
                    },
                    cx,
                )),
        )
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    v_flex()
                        .gap_0p5()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_size(BODY).child(tr::field_enabled()))
                        .child(hint(tr::enabled_warning(), cx)),
                )
                .child(
                    Switch::new("forward-enabled-switch")
                        .accessibility_label(tr::field_enabled())
                        .checked(draft.enabled)
                        .on_change(cx.listener(|this, on: &bool, _, cx| {
                            if let Some(d) = &mut this.ports.forward_draft {
                                d.enabled = *on;
                            }
                            cx.notify();
                        })),
                ),
        );
    if reaches_network {
        form = form.child(hint(tr::fwd_err_stop_first(), cx));
    }
    if let Some(err) = draft.error {
        form = form.child(div().text_size(CAPTION).text_color(theme.danger).child(err));
    }
    form
}

fn save(this: &mut ProxyFilterApp, window: &mut Window, cx: &mut Context<ProxyFilterApp>) {
    let Some(draft) = this.ports.forward_draft.as_mut() else {
        return;
    };
    let (revision, cfg) = this.core.config_snapshot();
    if revision != draft.revision {
        draft.error = Some(crate::i18n::runtime::stale());
        cx.notify();
        return;
    }
    let nics = this.ports.nics.clone().unwrap_or_default();
    let value = match draft.build(&cfg, &nics, cx) {
        Ok(val) => val,
        Err(err) => {
            draft.error = Some(err);
            cx.notify();
            return;
        }
    };
    draft.error = None;
    let editing_id = draft.editing_id.clone();
    let old_sources = cfg
        .port_forwards
        .iter()
        .find(|f| f.id == value.id)
        .filter(|old| {
            value.enabled
                && this.core.forward_stats(&old.id).running
                && same_listen_addr(&old.listen_addr, &value.listen_addr)
                && old.protocol == value.protocol
                && (old.listen_nic_id != value.listen_nic_id
                    || old.allowed_clients != value.allowed_clients)
        })
        .map(|old| {
            if old.allowed_clients.is_empty() {
                old.listen_nic_id
                    .clone()
                    .unwrap_or_else(|| tr::nic_loopback().to_owned())
            } else {
                old.allowed_clients.join(", ")
            }
        });
    if old_sources.is_some() || (value.enabled && value.reaches_network()) {
        this.ports.forward_confirm = Some(ForwardConfirm::Review {
            revision,
            creating: editing_id.is_none(),
            candidate: Box::new(value),
            old_sources,
        });
        cx.notify();
        return;
    }
    commit(this, value, editing_id, window, cx);
}

pub(super) fn commit(
    this: &mut ProxyFilterApp,
    value: PortForward,
    editing_id: Option<String>,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    this.change_config(
        tr::fwd_saved(),
        window,
        cx,
        move |cfg| {
            if let Some(id) = editing_id {
                if let Some(existing) = cfg.port_forwards.iter_mut().find(|f| f.id == id) {
                    *existing = value;
                    return;
                }
            }
            cfg.port_forwards.push(value);
        },
        |app, ok, _| {
            if ok {
                app.ports.forward_draft = None;
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::same_listen_addr;

    #[test]
    fn same_listen_handles_canonical_ipv6_and_ports() {
        assert!(same_listen_addr(
            "[2001:db8::1]:9000",
            "[2001:db8:0:0:0:0:0:1]:9000"
        ));
        assert!(!same_listen_addr("127.0.0.1:9000", "127.0.0.1:9001"));
    }
}
