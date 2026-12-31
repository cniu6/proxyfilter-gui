//! Compact list rows: selection, status, route summary and drag reordering.
use super::{listens, Pending};
use crate::format::{format_bps, format_bytes};
use crate::i18n::ports as tr;
use crate::ui::widgets::egress_picker::nic_set_name;

use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::pill::{tag_pill, TagTone};
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    tooltip::Tooltip,
    v_flex, Disableable, Icon, Selectable, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{AppConfig, NetworkInterfaceInfo, ProxyPort, MAX_PROXY_PORTS};

pub(super) const ROW_H: f32 = 46.;

mod order;
use crate::ui::widgets::reorder;
#[cfg(test)]
use order::move_id;
use order::{attach_drag, reorder_by};
pub(in crate::ui) fn render(
    app: &ProxyFilterApp,
    cfg: &AppConfig,
    nics: &[NetworkInterfaceInfo],
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let mut rows = v_flex().gap_1p5();
    let total = cfg.proxy_ports.len();
    for (index, port) in cfg.proxy_ports.iter().enumerate() {
        let id = port.id.clone();
        let key_id = id.clone();
        let selected = app.ports.selected.contains(&id);
        let stats = app.core.port_stats(&id);
        let mut row = h_flex()
            .id(("port-row", index))
            .w_full()
            .min_h(px(ROW_H))
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .rounded(crate::ui::tokens::ROW_RADIUS)
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().secondary)
            .when(selected, |r| r.border_color(cx.theme().primary))
            .tab_index(0)
            .focus_visible(|style| style.border_color(cx.theme().primary))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if let Some(step) = reorder::step_from(event, cx) {
                    reorder_by(this, &key_id, step, window, cx);
                    cx.stop_propagation();
                    window.prevent_default();
                }
            }))
            .child(reorder::grip(cx))
            .child(
                Button::new(("port-select", index))
                    .dense()
                    .ghost()
                    .icon(if selected {
                        AssetIcon::Check
                    } else {
                        AssetIcon::Square
                    })
                    .selected(selected)
                    .accessibility_label(tr::choose_port(&port.name))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.ports.selected.remove(&id) {
                            this.ports.selected.insert(id.clone());
                        }
                        cx.notify();
                    })),
            );
        row = body(row, port, index, route_label(port, nics, cfg), &stats, cx);
        row = actions(row, port, index, total, port.enabled, cx);
        row = attach_drag(row, port, index, app.core.config_revision(), selected, cx);
        rows = rows.child(row);
    }
    rows
}

/// The account a port asks for, shown in its row.
pub(super) fn account_tag(user: &str, cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
    h_flex()
        .gap_1()
        .items_center()
        .min_w_0()
        .text_size(crate::ui::tokens::CAPTION)
        .text_color(muted)
        .child(
            Icon::new(AssetIcon::Lock)
                .with_size(px(12.))
                .text_color(muted),
        )
        .child(tr::account_user(user))
}

/// Opens the account dialog of a port; `target` is `None` for the main one.
pub(super) fn lock_button(
    id: impl Into<ElementId>,
    target: Option<String>,
    locked: bool,
    name: &str,
    cx: &Context<ProxyFilterApp>,
) -> Button {
    Button::new(id)
        .dense()
        .ghost()
        .icon(if locked {
            AssetIcon::Lock
        } else {
            AssetIcon::LockOpen
        })
        .selected(locked)
        .accessibility_label(format!("{} · {name}", tr::account_button()))
        .tooltip(tr::account_button())
        .on_click(cx.listener(move |app, _, window, cx| {
            super::account::open_account(app, target.clone(), window, cx)
        }))
}

fn body(
    row: Stateful<Div>,
    port: &ProxyPort,
    index: usize,
    route: String,
    stats: &crate::core::ports::PortStats,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let status = if stats.running {
        tr::status_running()
    } else {
        tr::status_not_running()
    };
    let error = if port.enabled && !stats.running {
        Some(tr::status_error())
    } else {
        None
    };
    let mut detail = h_flex()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(
            div()
                .text_size(crate::ui::tokens::CAPTION)
                .text_color(theme.muted_foreground)
                .child(match port.more_listen.len() {
                    0 => port.listen_addr.clone(),
                    more => format!("{} +{more}", port.listen_addr),
                }),
        )
        .child(
            div()
                // Without this a long node name keeps its full width and
                // runs under the row's buttons instead of wrapping.
                .min_w_0()
                .text_size(crate::ui::tokens::CAPTION)
                .text_color(theme.muted_foreground)
                .child(route),
        );
    if let Some(auth) = &port.auth {
        detail = detail.child(account_tag(&auth.username, cx));
    }
    if let Some(err) = error {
        detail = detail.child(
            div()
                .text_size(crate::ui::tokens::CAPTION)
                .text_color(theme.danger)
                .child(err),
        );
    }
    let up = tr::traffic_up(format_bps(stats.up_bps), format_bytes(stats.up_bytes));
    let down = tr::traffic_down(format_bps(stats.down_bps), format_bytes(stats.down_bytes));
    let live = tr::fwd_conn_live(stats.active, stats.active_tcp, stats.active_udp);
    let total = tr::fwd_conn_total(stats.total_tcp, stats.total_udp);
    let rejected = (stats.rejected > 0).then(|| tr::fwd_conn_rejected(stats.rejected));
    let allowlist = (!port.allowed_clients.is_empty())
        .then(|| (port.allowed_clients.len(), port.allowed_clients.join(", ")));
    row.child(
        v_flex()
            .flex_1()
            .min_w_0()
            .gap_1()
            .child(
                h_flex()
                    .id(("port-summary", index))
                    .role(Role::Label)
                    .aria_value(format!(
                        "{} · {} · {} · {up} · {down} · {live} · {total}{}",
                        port.name,
                        listens::addresses(port).join(", "),
                        status,
                        rejected
                            .as_deref()
                            .map(|r| format!(" · {r}"))
                            .unwrap_or_default()
                    ))
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        div()
                            .min_w_0()
                            .text_size(crate::ui::tokens::BODY)
                            .font_medium()
                            .text_color(theme.foreground)
                            .child(port.name.clone()),
                    )
                    .when_some(allowlist, |line, (count, tip)| {
                        line.child(
                            div()
                                .id(("port-allowlist", index))
                                .tooltip(move |window, cx| {
                                    Tooltip::new(tip.clone()).build(window, cx)
                                })
                                .child(tag_pill(tr::fwd_allowlist(count), TagTone::Warning, cx)),
                        )
                    })
                    .child(
                        div()
                            .text_size(crate::ui::tokens::BADGE_TEXT)
                            .text_color(if stats.running {
                                theme.success
                            } else {
                                theme.muted_foreground
                            })
                            .child(status),
                    ),
            )
            .child(detail)
            .child(
                h_flex()
                    .gap_3()
                    .flex_wrap()
                    .text_size(crate::ui::tokens::CAPTION)
                    .text_color(theme.muted_foreground)
                    .child(up)
                    .child(down)
                    .child(live)
                    .child(total)
                    .when_some(rejected, |strip, text| {
                        strip.child(div().text_color(theme.danger).child(text))
                    }),
            ),
    )
}

/// Show the actual route without exposing credentials or long ids.
fn route_label(port: &ProxyPort, nics: &[NetworkInterfaceInfo], cfg: &AppConfig) -> String {
    let mut parts = Vec::new();
    let adapter = |id: &str| {
        nic_set_name(id, |id| {
            let nic = nics.iter().find(|n| n.id == id);
            nic.map(|n| n.friendly_name.clone())
        })
        .unwrap_or_else(|| tr::nic_unavailable().into())
    };
    let mut listening: Vec<String> = port
        .listen_nic_id
        .iter()
        .chain(port.more_listen.iter().filter_map(|m| m.nic_id.as_ref()))
        .map(|id| adapter(id))
        .collect();
    listening.dedup();
    if !listening.is_empty() {
        parts.push(tr::listening_on(listening.join(", ")));
    }
    if port.follow_rules {
        parts.push(tr::route_follow().to_owned());
    } else if let Some(id) = &port.proxy_id {
        parts.push(tr::route_fixed().to_owned());
        parts.push(
            cfg.proxies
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
                .unwrap_or_else(|| tr::err_proxy_missing().into()),
        );
    } else {
        parts.push(tr::route_direct().to_owned());
    }
    if let Some(id) = &port.outbound_nic_id {
        parts.push(tr::outgoing_on(adapter(id)));
    }
    parts.join(" · ")
}

mod actions;
use actions::actions;
#[cfg(test)]
mod tests;
