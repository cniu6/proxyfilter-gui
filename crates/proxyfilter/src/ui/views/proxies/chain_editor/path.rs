//! The chain drawn as a route: this machine, each hop in order, then the site,
//! joined by one line. Hop cards are reordered by dragging; the site's card
//! shows the exit address a saved chain really has.
use super::{hop_warning, panel, Lists};
use crate::i18n::{chains as tr, common, ip_info as ip_tr, nodes as node_tr};
use crate::ui::tokens::{BODY, CAPTION, ROW_RADIUS};
use crate::ui::views::ip_places;
use crate::ui::widgets::pill::{tag_pill, TagTone};
use crate::ui::widgets::prose::prose;
use crate::ui::widgets::{control::ControlExt, reorder};
use crate::ui::{chain_draft::ChainDraft, components::hint, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, Disableable, Icon, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{preview_group_resolution_with_chains, TransportProtocol};
use std::net::IpAddr;

/// The column the line and its markers run down.
const RAIL: Pixels = px(32.);

/// What one hop's card says.
struct Hop {
    name: String,
    detail: String,
    latency: Option<u32>,
    down: bool,
}

fn describe(id: &str, cfg: &Lists<'_>) -> Hop {
    if let Some(node) = cfg.nodes.iter().find(|n| n.id == id) {
        let host = proxyfilter_core::bare_ip_host(&node.host);
        let address = if host.contains(':') {
            format!("[{host}]:{}", node.port)
        } else {
            format!("{host}:{}", node.port)
        };
        return Hop {
            name: node.name.clone(),
            detail: format!("{} · {address}", node.protocol.label()),
            latency: node.latency_ms.filter(|_| node.healthy),
            down: !node.healthy && node.latency_ms.is_some(),
        };
    }
    let Some(group) = cfg.groups.iter().find(|g| g.id == id) else {
        return Hop {
            name: id.to_owned(),
            detail: String::new(),
            latency: None,
            down: true,
        };
    };
    // The member a connection would use right now.
    let picked = preview_group_resolution_with_chains(
        id,
        TransportProtocol::Tcp,
        cfg.nodes,
        cfg.groups,
        cfg.chains,
    );
    let member = picked
        .resolved_node_id
        .as_ref()
        .and_then(|id| cfg.nodes.iter().find(|n| &n.id == id));
    let strategy = super::super::group_editor::strategy_label(group.strategy);
    Hop {
        name: group.name.clone(),
        detail: match member {
            Some(node) => format!("{strategy} → {}", node.name),
            None => format!("{strategy} · {}", node_tr::resolved_none()),
        },
        latency: picked.latency_ms.filter(|_| picked.healthy),
        down: member.is_none(),
    }
}

/// A round marker on the line: an icon for the two ends, a number for a hop.
fn marker(cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .flex_shrink_0()
        .size(px(26.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(theme.primary.opacity(0.55))
        .bg(theme.primary.opacity(0.14))
        .text_color(theme.primary)
        .text_size(CAPTION)
        .font_semibold()
}

/// One station of the route: its marker beside its card.
fn station(mark: Div, card: impl IntoElement) -> Div {
    h_flex()
        .items_center()
        .gap_2()
        .child(div().w(RAIL).flex().justify_center().child(mark))
        .child(div().flex_1().min_w_0().child(card))
}

/// The line between two stations, pointing the way traffic goes.
fn link(cx: &App) -> Div {
    let color = cx.theme().primary.opacity(0.55);
    div().w(RAIL).child(
        v_flex()
            .w_full()
            .items_center()
            .child(div().w(px(2.)).h(px(6.)).bg(color))
            .child(
                Icon::new(IconName::ArrowDown)
                    .with_size(px(12.))
                    .text_color(color),
            ),
    )
}

fn frame(cx: &App) -> Div {
    h_flex()
        .min_w_0()
        .items_center()
        .gap_2()
        .px_2p5()
        .py_1p5()
        .min_h(px(44.))
        .rounded(ROW_RADIUS)
        .bg(cx.theme().background)
        .border_1()
        .border_color(cx.theme().border)
}

/// A name over a muted second line.
fn titled(name: impl Into<SharedString>, detail: impl Into<SharedString>, cx: &App) -> Div {
    let detail: SharedString = detail.into();
    v_flex()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .truncate()
                .text_size(BODY)
                .font_medium()
                .child(name.into()),
        )
        .when(!detail.is_empty(), |c| {
            c.child(
                div()
                    .truncate()
                    .text_size(CAPTION)
                    .text_color(cx.theme().muted_foreground)
                    .child(detail),
            )
        })
}

fn hop_card(
    idx: usize,
    total: usize,
    id: &str,
    cfg: &Lists<'_>,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let hop = describe(id, cfg);
    let warning = hop_warning(id, cfg.nodes, cfg.groups, cfg.chains);
    let role = if idx == 0 {
        Some(tr::entry())
    } else if idx + 1 == total {
        Some(tr::exit())
    } else {
        None
    };
    let theme = cx.theme();
    let (dot, state) = match (hop.down, hop.latency) {
        (true, _) => (theme.danger, node_tr::unavailable().to_owned()),
        (false, Some(ms)) => (theme.success, node_tr::measured(ms)),
        (false, None) => (theme.muted_foreground, node_tr::not_probed().to_owned()),
    };
    let remove_id = id.to_owned();
    let row = frame(cx)
        .id(("chain-hop", idx))
        .cursor_grab()
        .when(warning.is_some(), |row| row.border_color(theme.warning))
        .child(reorder::grip(cx))
        .child(titled(hop.name.clone(), hop.detail, cx))
        .when_some(role, |row, role| {
            row.child(tag_pill(role, TagTone::Accent, cx))
        })
        .child(
            h_flex()
                .flex_shrink_0()
                .items_center()
                .gap_1p5()
                .text_size(CAPTION)
                .text_color(theme.muted_foreground)
                .child(div().size(px(7.)).rounded_full().bg(dot))
                .child(state),
        )
        .child(reorder::shield(
            Button::new(("chain-rm", idx))
                .dense()
                .ghost()
                .icon(IconName::Close)
                .accessibility_label(format!("{} · {}", common::remove(), hop.name))
                .tooltip(common::remove())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(c) = &mut this.chain {
                        c.toggle(&remove_id);
                    }
                    cx.notify();
                })),
        ));
    let row = reorder::attach(
        row,
        reorder::DragItem {
            scope: "chain-hops",
            from: idx,
            label: hop.name.into(),
            width: px(320.),
        },
        cx,
        |this: &mut ProxyFilterApp, from, to, cx| {
            if let Some(c) = &mut this.chain {
                c.move_hop(from, to);
            }
            cx.notify();
        },
    );
    v_flex()
        .gap_1()
        .child(station(marker(cx).child((idx + 1).to_string()), row))
        .when_some(warning, |c, text| {
            c.child(
                div()
                    .pl(RAIL)
                    .text_size(CAPTION)
                    .text_color(cx.theme().warning)
                    .child(prose(text)),
            )
        })
}

/// The site's card: the address it sees, asked through the whole saved chain.
/// Unsaved hops are another route, so nothing is shown for them.
fn target(app: &ProxyFilterApp, draft: &ChainDraft, cx: &Context<ProxyFilterApp>) -> Div {
    let saved = draft
        .original
        .as_ref()
        .filter(|chain| chain.hops == draft.hops)
        .map(|chain| chain.id.clone());
    let base = frame(cx);
    let Some(id) = saved else {
        return base.child(titled(tr::target_site(), tr::exit_after_save(), cx));
    };
    let ips = app.core.node_ips(&id);
    let shown: Vec<IpAddr> = if ips.running || ips.failed {
        Vec::new()
    } else {
        [ips.v4.map(IpAddr::V4), ips.v6.map(IpAddr::V6)]
            .into_iter()
            .flatten()
            .collect()
    };
    let state = if ips.running {
        Some(node_tr::exit_running().to_owned())
    } else if ips.failed {
        Some(app.core.node_ip_problem(&id).map_or_else(
            || node_tr::exit_failed().to_owned(),
            |p| ip_tr::status_failed(p.text(), p.code()),
        ))
    } else if shown.is_empty() {
        Some(node_tr::exit_unknown().to_owned())
    } else {
        None
    };
    let addresses = shown.into_iter().map(|ip| {
        h_flex()
            .min_w_0()
            .items_center()
            .gap_2()
            .child(div().flex_shrink_0().text_size(BODY).child(ip.to_string()))
            .child(ip_places::line(&app.core.ip_place(ip), cx))
    });
    base.child(
        titled(tr::target_site(), "", cx)
            .child(
                div()
                    .text_size(CAPTION)
                    .text_color(cx.theme().muted_foreground)
                    .child(node_tr::col_exit()),
            )
            .children(addresses)
            .when_some(state, |c, state| c.child(hint(state, cx))),
    )
    .child(
        Button::new("chain-exit-refresh")
            .icon(AssetIcon::RefreshCw)
            .text_label(node_tr::refresh_ips())
            .disabled(ips.running)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.refresh_exits_for(std::slice::from_ref(&id), cx);
            })),
    )
}

pub(super) fn render(
    app: &ProxyFilterApp,
    draft: &ChainDraft,
    cfg: &Lists<'_>,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let total = draft.hops.len();
    let icon = |icon: AssetIcon| marker(cx).child(Icon::new(icon).with_size(px(14.)));
    let mut route = v_flex().child(station(
        icon(AssetIcon::Monitor),
        frame(cx).child(titled(ip_tr::place_loopback(), "", cx)),
    ));
    for (idx, id) in draft.hops.iter().enumerate() {
        route = route
            .child(link(cx))
            .child(hop_card(idx, total, id, cfg, cx));
    }
    if total == 0 {
        route = route
            .child(link(cx))
            .child(div().pl(RAIL).child(hint(tr::hops_empty(), cx)));
    }
    route = route
        .child(link(cx))
        .child(station(icon(AssetIcon::Globe), target(app, draft, cx)));
    panel(tr::hops(), cx)
        .flex_grow(3.)
        .flex_basis(px(420.))
        .when(total > 1, |p| {
            p.child(reorder::reorder_hint(common::drag_reorder(), cx))
        })
        .child(route)
}
