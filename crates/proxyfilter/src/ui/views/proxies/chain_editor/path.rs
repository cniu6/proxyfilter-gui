//! The chain drawn as a route: this machine, each hop in order, then the site,
//! joined by one line. Hop cards are reordered by dragging. The hops are tested
//! as drawn, saved or not: each card shows how long the test address takes from
//! this machine through the hops up to it, and the site's card shows the whole
//! path and the exit address it really has.
use super::reach::{self, Reach};
use super::{hop_warning, panel, Lists};
use crate::core::Layer;
use crate::i18n::{chains as tr, common, ip_info as ip_tr, nodes as node_tr, runtime as run_tr};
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
use proxyfilter_core::DEFAULT_LATENCY_TEST_URL;
use std::net::IpAddr;

/// The column the line and its markers run down.
const RAIL: Pixels = px(32.);

/// The colour of a test result's dot.
#[derive(Clone, Copy)]
enum Signal {
    Up,
    Down,
    Unknown,
}

/// The words for one layer's result.
fn layer_state(layer: Layer) -> (Signal, String) {
    match layer {
        Layer::Untested => (Signal::Unknown, node_tr::not_probed().to_owned()),
        Layer::Testing => (Signal::Unknown, run_tr::probing().to_owned()),
        Layer::Passed(ms) => (Signal::Up, node_tr::measured(ms)),
        Layer::Failed(_) => (Signal::Down, node_tr::unavailable().to_owned()),
    }
}

/// A dot and the words of one test result.
fn signal((signal, text): (Signal, String), cx: &App) -> Div {
    let theme = cx.theme();
    let dot = match signal {
        Signal::Up => theme.success,
        Signal::Down => theme.danger,
        Signal::Unknown => theme.muted_foreground,
    };
    h_flex()
        .flex_shrink_0()
        .items_center()
        .gap_1p5()
        .text_size(CAPTION)
        .text_color(theme.muted_foreground)
        .child(div().size(px(7.)).rounded_full().bg(dot))
        .child(text)
}

/// What one hop's card says.
struct Hop {
    name: String,
    detail: String,
}

fn describe(hops: &[String], i: usize, cfg: &Lists<'_>) -> Hop {
    let id = hops[i].as_str();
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
        };
    }
    let Some(group) = cfg.groups.iter().find(|g| g.id == id) else {
        return Hop {
            name: id.to_owned(),
            detail: String::new(),
        };
    };
    let strategy = super::super::group_editor::strategy_label(group.strategy);
    Hop {
        name: group.name.clone(),
        // The member a connection would use right now.
        detail: match reach::hop_member(hops, i, cfg) {
            Some(node) => format!("{strategy} → {}", node.name),
            None => format!("{strategy} · {}", node_tr::resolved_none()),
        },
    }
}

/// One line under a card, in line with it.
fn note(text: impl Into<SharedString>, color: Hsla) -> Div {
    div()
        .pl(RAIL)
        .text_size(CAPTION)
        .text_color(color)
        .child(prose(text.into()))
}

/// Where the address can be dialed from, in words.
pub(super) fn reach_label(reach: Reach) -> &'static str {
    match reach {
        Reach::Local => ip_tr::place_loopback(),
        Reach::Lan => ip_tr::place_lan(),
        Reach::Public => tr::reach_public(),
    }
}

fn reach_tag(reach: Reach, cx: &App) -> Div {
    tag_pill(reach_label(reach), TagTone::Neutral, cx)
}

/// The saved chain these hops still are, if any: its results are the table's.
fn saved_id(draft: &ChainDraft) -> Option<String> {
    draft
        .original
        .as_ref()
        .filter(|chain| chain.hops == draft.hops)
        .map(|chain| chain.id.clone())
}

/// Test the drawn hops: every layer, or the one that is `only` hops deep. A
/// saved, unchanged chain is timed again too when its whole path is asked for.
fn test(
    app: &mut ProxyFilterApp,
    hops: &[String],
    only: Option<usize>,
    saved: Option<&str>,
    cx: &mut Context<ProxyFilterApp>,
) {
    if let Err(err) = app.core.trial_chain(hops, only) {
        app.problem(&err);
    } else if let Some(id) = saved.filter(|_| only.is_none_or(|n| n == hops.len())) {
        // Already running is fine: the table gets that answer.
        let _ = app.core.probe_all_nodes(&[id.to_owned()]);
    }
    cx.notify();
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
    app: &ProxyFilterApp,
    draft: &ChainDraft,
    (idx, layer): (usize, Layer),
    cfg: &Lists<'_>,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let id = draft.hops[idx].as_str();
    let hop = describe(&draft.hops, idx, cfg);
    let reach = reach::hop_member(&draft.hops, idx, cfg).map(|node| reach::of_node(app, node));
    let warning = hop_warning(id, cfg.nodes, cfg.groups, cfg.chains);
    // Only the first hop is dialed from here.
    let unreachable = idx > 0 && reach.is_some_and(|reach| reach != Reach::Public);
    let role = if idx == 0 {
        Some(tr::entry())
    } else if idx + 1 == draft.hops.len() {
        Some(tr::exit())
    } else {
        None
    };
    let theme = cx.theme();
    let remove_id = id.to_owned();
    let hops = draft.hops.clone();
    let row = frame(cx)
        .id(("chain-hop", idx))
        .cursor_grab()
        .when(warning.is_some() || unreachable, |row| {
            row.border_color(theme.warning)
        })
        .child(reorder::grip(cx))
        .child(titled(hop.name.clone(), hop.detail, cx))
        .when_some(reach, |row, reach| row.child(reach_tag(reach, cx)))
        .when_some(role, |row, role| {
            row.child(tag_pill(role, TagTone::Accent, cx))
        })
        .child(signal(layer_state(layer), cx))
        .child(reorder::shield(
            Button::new(("chain-test", idx))
                .dense()
                .ghost()
                .icon(AssetIcon::Activity)
                .accessibility_label(format!("{} · {}", node_tr::probe(), hop.name))
                .tooltip(node_tr::probe())
                .on_click(cx.listener(move |this, _, _, cx| {
                    test(this, &hops[..], Some(idx + 1), None, cx);
                })),
        ))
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
    let theme = cx.theme();
    v_flex()
        .gap_1()
        .child(station(marker(cx).child((idx + 1).to_string()), row))
        .when_some(warning, |c, text| c.child(note(text, theme.warning)))
        .when(unreachable, |c| {
            c.child(note(tr::front_only(), theme.warning))
        })
        .when_some(
            match layer {
                Layer::Failed(problem) => Some(problem.to_string()),
                _ => None,
            },
            |c, text| c.child(note(text, theme.danger)),
        )
}

/// The address the tests ask for, as the user set it. Empty means only ports
/// are checked.
fn test_address(app: &ProxyFilterApp) -> String {
    let cfg = app.core.config.read();
    cfg.latency_test_url
        .clone()
        .unwrap_or_else(|| DEFAULT_LATENCY_TEST_URL.to_owned())
}

/// The site's card: how long the test address takes through every hop and
/// which address it sees there.
fn target(
    app: &ProxyFilterApp,
    draft: &ChainDraft,
    whole: Layer,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let total = draft.hops.len();
    let base = frame(cx);
    let url = test_address(app);
    let label = |text: &'static str| {
        div()
            .flex_shrink_0()
            .text_size(CAPTION)
            .text_color(cx.theme().muted_foreground)
            .child(text)
    };
    let address = h_flex()
        .min_w_0()
        .items_center()
        .gap_2()
        .child(label(node_tr::latency_url()))
        .child(div().min_w_0().truncate().text_size(CAPTION).child(url));
    // One hop is not yet a chain: there is no whole path to show.
    if total < 2 {
        return base.child(titled(tr::target_site(), "", cx).gap_0p5().child(address));
    }
    let saved = saved_id(draft);
    let (ips, problem) = match &saved {
        Some(id) => (app.core.node_ips(id), app.core.node_ip_problem(id)),
        None => app.core.draft_exit(&draft.hops),
    };
    let shown: Vec<IpAddr> = if ips.running || ips.failed {
        Vec::new()
    } else {
        [ips.v4.map(IpAddr::V4), ips.v6.map(IpAddr::V6)]
            .into_iter()
            .flatten()
            .collect()
    };
    let exit_state = if ips.running {
        Some(node_tr::exit_running().to_owned())
    } else if ips.failed {
        Some(problem.map_or_else(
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
    let (hops, timed) = (draft.hops.clone(), saved.clone());
    let exit_hops = draft.hops.clone();
    base.flex_wrap()
        .child(
            titled(tr::target_site(), "", cx)
                .gap_0p5()
                .child(address.child(signal(layer_state(whole), cx)))
                .child(label(node_tr::col_exit()))
                .children(addresses)
                .when_some(exit_state, |c, state| c.child(hint(state, cx))),
        )
        .child(
            v_flex()
                .flex_shrink_0()
                .gap_1p5()
                .child(
                    Button::new("chain-test-whole")
                        .icon(AssetIcon::Activity)
                        .text_label(tr::probe())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            test(this, &hops, Some(hops.len()), timed.as_deref(), cx);
                        })),
                )
                .child(
                    Button::new("chain-exit-refresh")
                        .icon(AssetIcon::RefreshCw)
                        .text_label(node_tr::refresh_ips())
                        .disabled(ips.running)
                        .on_click(cx.listener(move |this, _, _, cx| match &saved {
                            Some(id) => this.refresh_exits_for(std::slice::from_ref(id), cx),
                            None => {
                                if let Err(err) = this.core.refresh_draft_exit(&exit_hops) {
                                    this.problem(&err);
                                }
                                cx.notify();
                            }
                        })),
                ),
        )
}

/// Every layer in one go.
fn test_all(draft: &ChainDraft, cx: &Context<ProxyFilterApp>) -> Button {
    let (hops, saved) = (draft.hops.clone(), saved_id(draft));
    Button::new("chain-test-all")
        .icon(AssetIcon::Activity)
        .text_label(tr::probe_layers())
        .disabled(draft.hops.is_empty())
        .on_click(cx.listener(move |this, _, _, cx| {
            test(this, &hops, None, saved.as_deref(), cx);
        }))
}

pub(super) fn render(
    app: &ProxyFilterApp,
    draft: &ChainDraft,
    cfg: &Lists<'_>,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let total = draft.hops.len();
    let layers = app.core.chain_trial(&draft.hops);
    let listen = app.core.config.read().mixed_listen_addr.clone();
    let icon = |icon: AssetIcon| marker(cx).child(Icon::new(icon).with_size(px(14.)));
    let mut route = v_flex().child(station(
        icon(AssetIcon::Monitor),
        frame(cx).child(titled(ip_tr::place_loopback(), tr::listening(&listen), cx)),
    ));
    for (idx, layer) in layers.iter().enumerate() {
        route = route
            .child(link(cx))
            .child(hop_card(app, draft, (idx, *layer), cfg, cx));
    }
    if total == 0 {
        route = route
            .child(link(cx))
            .child(div().pl(RAIL).child(hint(tr::hops_empty(), cx)));
    }
    let whole = layers.last().copied().unwrap_or(Layer::Untested);
    route = route.child(link(cx)).child(station(
        icon(AssetIcon::Globe),
        target(app, draft, whole, cx),
    ));
    panel(tr::hops(), cx)
        .flex_grow(3.)
        .flex_basis(px(420.))
        .child(hint(tr::layers_hint(), cx))
        .child(
            h_flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(div().min_w_0().when(total > 1, |c| {
                    c.child(reorder::reorder_hint(common::drag_reorder(), cx))
                }))
                .child(test_all(draft, cx)),
        )
        .child(route)
}
