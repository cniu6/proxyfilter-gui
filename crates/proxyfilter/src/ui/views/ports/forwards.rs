//! Port forwarding section and compact metric rows on the Proxy Ports page.
//! Reuses `widgets::upstream_picker`, `nic_picker`, and `egress_picker`.
mod confirm;
mod editor;

pub(in crate::ui) use confirm::ForwardConfirm;
pub(in crate::ui) use editor::ForwardDraft;

use super::model;
use crate::format::{format_bps, format_bytes};
use crate::i18n::ports as tr;
use crate::ui::components::{card, hint};
use crate::ui::tokens::{BODY, CAPTION, ROW_RADIUS, SECTION_TITLE};
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::dense_table::icon_action;
use crate::ui::widgets::egress_picker::nic_set_name;
use crate::ui::widgets::pill::{tag_pill, TagTone};
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    theme::ActiveTheme,
    tooltip::Tooltip,
    v_flex, Disableable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{AppConfig, NetworkInterfaceInfo, PortForward, MAX_PORT_FORWARDS};

/// Renders the inline editor for a port-forward draft.
pub(super) fn editor(
    app: &ProxyFilterApp,
    draft: &ForwardDraft,
    cfg: &AppConfig,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    editor::render(app, draft, cfg, cx)
}

/// Renders the active port-forward confirmation dialog, if any.
pub(super) fn render_confirm(
    app: &ProxyFilterApp,
    cx: &Context<ProxyFilterApp>,
) -> Option<Stateful<Div>> {
    confirm::render(app, cx)
}

/// Renders the Port Forwarding header and list below Proxy Ports.
pub(super) fn section(
    app: &ProxyFilterApp,
    cfg: &AppConfig,
    nics: &[NetworkInterfaceInfo],
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let full = cfg.port_forwards.len() >= MAX_PORT_FORWARDS;
    let mut header = card(cx).child(
        h_flex()
            .items_center()
            .justify_between()
            .gap_3()
            .flex_wrap()
            .child(
                v_flex()
                    .gap_0p5()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(SECTION_TITLE)
                            .font_semibold()
                            .child(tr::fwd_title()),
                    )
                    .child(hint(tr::fwd_subtitle(), cx)),
            )
            .child(
                Button::new("forwards-add")
                    .primary()
                    .icon(AssetIcon::Plus)
                    .text_label(tr::fwd_add())
                    .disabled(full)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.ports.nics.is_none() {
                            model::spawn_nic_refresh(&mut this.ports, window, cx);
                        }
                        let (revision, cfg) = this.core.config_snapshot();
                        let draft = ForwardDraft::new(None, revision, window, cx);
                        draft
                            .listen
                            .set_text(suggest_forward_addr(&cfg), window, cx);
                        this.ports.forward_draft = Some(draft);
                        cx.notify();
                    })),
            ),
    );
    if full {
        header = header.child(hint(tr::fwd_max_reached(), cx));
    }
    let mut list = card(cx);
    if cfg.port_forwards.is_empty() {
        list = list.child(hint(tr::fwd_empty(), cx));
    } else {
        let mut rows = v_flex().gap_1p5();
        for (idx, fwd) in cfg.port_forwards.iter().enumerate() {
            rows = rows.child(row(app, cfg, nics, fwd, idx, cx));
        }
        list = list.child(rows);
    }
    v_flex().gap_2p5().child(header).child(list)
}

fn canonical_addr(raw: &str) -> Option<std::net::SocketAddr> {
    let addr = raw.trim().parse::<std::net::SocketAddr>().ok()?;
    Some(std::net::SocketAddr::new(
        addr.ip().to_canonical(),
        addr.port(),
    ))
}

fn suggest_forward_addr(cfg: &AppConfig) -> String {
    let mut used = std::collections::HashSet::new();
    if let Some(primary) = super::validate::primary_mixed_addr(cfg) {
        used.insert(std::net::SocketAddr::new(
            primary.ip().to_canonical(),
            primary.port(),
        ));
    }
    for port in &cfg.proxy_ports {
        for addr in port.addresses() {
            used.insert(std::net::SocketAddr::new(
                addr.ip().to_canonical(),
                addr.port(),
            ));
        }
    }
    for fwd in &cfg.port_forwards {
        if let Some(addr) = canonical_addr(&fwd.listen_addr) {
            used.insert(addr);
        }
    }
    for port in 9000u16..=9999 {
        let candidate = std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, port));
        if !used.contains(&candidate) {
            return candidate.to_string();
        }
    }
    "127.0.0.1:9000".to_owned()
}

fn adapter_name(id: &str, nics: &[NetworkInterfaceInfo]) -> String {
    nic_set_name(id, |single| {
        nics.iter()
            .find(|n| n.id == single)
            .map(|n| n.friendly_name.clone())
    })
    .unwrap_or_else(|| tr::nic_unavailable().to_owned())
}

fn route_summary(fwd: &PortForward, nics: &[NetworkInterfaceInfo], cfg: &AppConfig) -> String {
    let mut parts = Vec::new();
    if let Some(nic) = &fwd.listen_nic_id {
        parts.push(tr::listening_on(adapter_name(nic, nics)));
    }
    let route = if fwd.follow_rules {
        tr::route_follow().to_owned()
    } else if let Some(id) = &fwd.proxy_id {
        cfg.proxies
            .iter()
            .find(|n| n.id == *id)
            .map(|n| n.name.clone())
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
            .unwrap_or_else(|| tr::err_proxy_missing().to_owned())
    } else {
        tr::route_direct().to_owned()
    };
    parts.push(route);
    if let Some(nic) = &fwd.outbound_nic_id {
        parts.push(tr::outgoing_on(adapter_name(nic, nics)));
    }
    parts.join(" · ")
}

fn target_label(fwd: &PortForward) -> String {
    if fwd.target_host.contains(':') && !fwd.target_host.starts_with('[') {
        format!("[{}]:{}", fwd.target_host, fwd.target_port)
    } else {
        format!("{}:{}", fwd.target_host, fwd.target_port)
    }
}

fn row(
    app: &ProxyFilterApp,
    cfg: &AppConfig,
    nics: &[NetworkInterfaceInfo],
    fwd: &PortForward,
    idx: usize,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let theme = cx.theme();
    let stats = app.core.forward_stats(&fwd.id);
    let dot_color = if stats.running {
        theme.success
    } else if fwd.enabled {
        theme.danger
    } else {
        theme.muted_foreground
    };
    let status = if stats.running {
        tr::status_running()
    } else if fwd.enabled {
        tr::status_error()
    } else {
        tr::status_not_running()
    };
    let target = target_label(fwd);
    let down = tr::traffic_down(format_bps(stats.down_bps), format_bytes(stats.down_bytes));
    let up = tr::traffic_up(format_bps(stats.up_bps), format_bytes(stats.up_bytes));
    let live = tr::fwd_conn_live(stats.active, stats.active_tcp, stats.active_udp);
    let total = tr::fwd_conn_total(stats.total_tcp, stats.total_udp);
    let rejected = (stats.rejected > 0).then(|| tr::fwd_conn_rejected(stats.rejected));
    let allowlist = (!fwd.allowed_clients.is_empty())
        .then(|| (fwd.allowed_clients.len(), fwd.allowed_clients.join(", ")));
    let aria = format!(
        "{} · {} → {target} · {status} · {down} · {up} · {live} · {total}{}",
        fwd.name,
        fwd.listen_addr,
        rejected
            .as_deref()
            .map(|r| format!(" · {r}"))
            .unwrap_or_default()
    );

    let edit_fwd = fwd.clone();
    let toggle_fwd = fwd.clone();
    let del_id = fwd.id.clone();
    let del_name = fwd.name.clone();
    h_flex()
        .id(("forward-row", idx))
        .w_full()
        .min_h(px(46.))
        .items_center()
        .gap_3()
        .px_3()
        .py_2()
        .rounded(ROW_RADIUS)
        .border_1()
        .border_color(theme.border)
        .bg(theme.secondary)
        .child(
            div()
                .size(px(8.))
                .rounded_full()
                .bg(dot_color)
                .flex_shrink_0(),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(
                    h_flex()
                        .id(("forward-summary", idx))
                        .role(Role::Label)
                        .aria_value(aria)
                        .items_center()
                        .gap_2()
                        .flex_wrap()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(BODY)
                                .font_medium()
                                .truncate()
                                .child(fwd.name.clone()),
                        )
                        .child(tag_pill(fwd.protocol.label(), TagTone::Accent, cx))
                        .when_some(allowlist, |line, (count, tip)| {
                            line.child(
                                div()
                                    .id(("forward-allowlist", idx))
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(tip.clone()).build(window, cx)
                                    })
                                    .child(tag_pill(
                                        tr::fwd_allowlist(count),
                                        TagTone::Warning,
                                        cx,
                                    )),
                            )
                        })
                        .child(
                            div()
                                .text_size(CAPTION)
                                .text_color(if stats.running {
                                    theme.success
                                } else if fwd.enabled {
                                    theme.danger
                                } else {
                                    theme.muted_foreground
                                })
                                .child(status),
                        ),
                )
                .child(hint(
                    format!(
                        "{} → {target} · {}",
                        fwd.listen_addr,
                        route_summary(fwd, nics, cfg)
                    ),
                    cx,
                ))
                .child(
                    h_flex()
                        .gap_3()
                        .flex_wrap()
                        .text_size(CAPTION)
                        .text_color(theme.muted_foreground)
                        .child(down)
                        .child(up)
                        .child(live)
                        .child(total)
                        .when_some(rejected, |strip, text| {
                            strip.child(div().text_color(theme.danger).child(text))
                        }),
                ),
        )
        .child(
            Switch::new(("forward-toggle", idx))
                .accessibility_label(tr::field_enabled())
                .checked(fwd.enabled)
                .on_change(cx.listener(move |this, enabled: &bool, window, cx| {
                    let enabled = *enabled;
                    if enabled && toggle_fwd.reaches_network() {
                        let revision = this.core.config_revision();
                        this.ports.forward_confirm = Some(ForwardConfirm::Enable {
                            id: toggle_fwd.id.clone(),
                            name: toggle_fwd.name.clone(),
                            listen_addr: toggle_fwd.listen_addr.clone(),
                            clients: toggle_fwd.allowed_clients.join(", "),
                            revision,
                        });
                        cx.notify();
                        return;
                    }
                    let id = toggle_fwd.id.clone();
                    this.change_config(
                        if enabled {
                            tr::started()
                        } else {
                            tr::stopped_msg()
                        },
                        window,
                        cx,
                        move |cfg| {
                            if let Some(entry) = cfg.port_forwards.iter_mut().find(|f| f.id == id) {
                                entry.enabled = enabled;
                            }
                        },
                        |_, _, _| {},
                    );
                })),
        )
        .child(
            icon_action(("forward-edit", idx), AssetIcon::SquarePen, tr::edit()).on_click(
                cx.listener(move |this, _, window, cx| {
                    if this.ports.nics.is_none() {
                        model::spawn_nic_refresh(&mut this.ports, window, cx);
                    }
                    let revision = this.core.config_revision();
                    this.ports.forward_draft =
                        Some(ForwardDraft::new(Some(&edit_fwd), revision, window, cx));
                    cx.notify();
                }),
            ),
        )
        .child(
            icon_action(("forward-delete", idx), AssetIcon::Trash, tr::delete()).on_click(
                cx.listener(move |this, _, _, cx| {
                    let revision = this.core.config_revision();
                    this.ports.forward_confirm = Some(ForwardConfirm::Delete {
                        id: del_id.clone(),
                        name: del_name.clone(),
                        revision,
                    });
                    cx.notify();
                }),
            ),
        )
}

#[cfg(test)]
mod tests {
    use super::suggest_forward_addr;
    use proxyfilter_core::{AppConfig, EngineMode, PortForward, PortListen, ProxyPort};
    use std::net::{IpAddr, Ipv4Addr};

    #[test]
    fn suggest_forward_addr_excludes_mixed_proxy_more_listen_and_canonical_forwards() {
        let mut cfg = AppConfig {
            active_engine: EngineMode::MixedInbound,
            mixed_listen_addr: "localhost:9000".to_owned(),
            ..AppConfig::default()
        };
        cfg.proxy_ports.push(ProxyPort {
            listen_addr: "127.0.0.1:9001".to_owned(),
            ..ProxyPort::default()
        });
        cfg.proxy_ports.push(ProxyPort {
            listen_addr: "10.0.0.1:9002".to_owned(),
            more_listen: vec![PortListen {
                addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
                nic_id: None,
            }],
            ..ProxyPort::default()
        });
        cfg.port_forwards.push(PortForward {
            listen_addr: " [::ffff:127.0.0.1]:9003 ".to_owned(),
            ..PortForward::default()
        });

        assert_eq!(suggest_forward_addr(&cfg), "127.0.0.1:9004");
    }
}
