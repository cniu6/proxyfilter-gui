//! The overview's visual routing topology: a Sankey of this session's flows,
//! applications → route (node, group, NIC, direct, bypass, block) → internet;
//! blocked flows stop at their route.
//! Ribbons split each node by bytes and take the route's colour, with the
//! heavy paths drawn stronger. Nodes are ordinary
//! elements (icons, text, tooltips); only the ribbons are painted.
use crate::ui::widgets::prose::prose;
mod graph;
pub(in crate::ui) mod rates;

use super::featured;
use super::tr;
use super::usage::app_label;
use crate::format::{format_bps, format_bytes};
use crate::ui::app_icons;
use crate::ui::components::{card, hint, section_header};
use crate::ui::palette;
use crate::ui::tokens::{CAPTION, SUBCARD_RADIUS, TABLE_TEXT};
use crate::ui::widgets::chips::{program_tooltip, ProgramLine};
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    tooltip::Tooltip,
    Icon, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graph::{Band, FlowIn, Kind, Node};
use proxyfilter_core::RouteFlowSummary;

const ROW: f32 = 30.;
const GAP: f32 = 10.;
/// How far inside a node a ribbon starts and ends.
const INSET: f32 = 5.;
const MIN_RIBBON: f32 = 1.5;
const APP_W: f32 = 212.;
const ROUTE_W: f32 = 232.;
const SINK_W: f32 = 188.;
/// The shortest a ribbon between two columns gets.
const RIBBON_W: f32 = 28.;
/// Card padding, borders and the page's scrollbar, outside the diagram.
const CARD_CHROME: f32 = 48.;
/// Below this a box drops its figure so the name stays readable.
const FIGURE_FROM_W: f32 = 150.;
/// Names a folded node's tooltip lists before trailing off.
const TIP_NAMES: usize = 12;

/// The three column widths in `room` logical pixels: full size when it fits,
/// otherwise all shrink together so the last column is never cut off.
fn widths(room: f32) -> [f32; 3] {
    if room.is_nan() || room <= 2. * RIBBON_W {
        return [0., 0., 0.];
    }
    let full = [APP_W, ROUTE_W, SINK_W];
    if !room.is_finite() {
        return full;
    }
    let scale = ((room - 2. * RIBBON_W) / full.iter().sum::<f32>()).clamp(0., 1.);
    full.map(|w| (w * scale).floor())
}

pub(super) fn render(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    let flows = inputs(app, &app.snapshot.route_flows);
    let header = |summary: Option<AnyElement>| {
        section_header(tr::topology_title(), tr::topology_subtitle(), summary, cx)
    };
    if flows.is_empty() {
        return card(cx).gap_2().child(header(None)).child(empty(cx));
    }
    let open = app.overview_others_open;
    let g = graph::build(
        &flows,
        open,
        tr::other_apps_count,
        tr::topology_other_routes(),
        tr::topology_internet(),
    );
    let count = g.apps.len().max(g.routes.len()).max(3);
    let height = count as f32 * ROW + (count - 1) as f32 * GAP;
    let slots = |nodes: &[Node]| graph::rows(nodes.len(), height, ROW, GAP);
    let (apps, routes, sinks) = (slots(&g.apps), slots(&g.routes), slots(&g.sinks));
    let ends = |s: &[(f32, f32)]| graph::inset(s, INSET);
    let left = graph::bands(
        &g.left,
        (&g.apps, &ends(&apps)),
        (&g.routes, &ends(&routes)),
    );
    let right = graph::bands(
        &g.right,
        (&g.routes, &ends(&routes)),
        (&g.sinks, &ends(&sinks)),
    );
    // Colour follows the route; strength follows the link's share of all
    // traffic, so the heavy paths stand out while every path stays visible.
    let total: f64 = g.apps.iter().map(|n| n.value).sum();
    let paint = |kind: Kind, value: f64| {
        let share = if total > 0. {
            (value / total) as f32
        } else {
            0.
        };
        color(kind, cx).opacity(0.16 + 0.42 * share.sqrt())
    };
    let left_colors: Vec<Hsla> = g
        .left
        .iter()
        .map(|l| paint(g.routes[l.to].kind, l.value))
        .collect();
    let right_colors: Vec<Hsla> = g
        .right
        .iter()
        .map(|l| paint(g.routes[l.from].kind, l.value))
        .collect();
    let summary = h_flex()
        .gap_2()
        .items_center()
        .child(
            div()
                .text_size(CAPTION)
                .text_color(cx.theme().muted_foreground)
                .child(prose(tr::topology_summary(
                    g.app_count,
                    g.routes.len(),
                    format_bytes(g.bytes),
                ))),
        )
        .when(open || g.apps.iter().any(|n| n.other), |row| {
            row.child(
                Button::new("topology-others")
                    .xsmall()
                    .ghost()
                    .label(if open {
                        tr::hide_other_apps()
                    } else {
                        tr::show_other_apps()
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_other_apps(cx))),
            )
        })
        .into_any_element();
    let [app_w, route_w, sink_w] = widths(f32::from(app.content_w) - CARD_CHROME);
    card(cx).gap_3().child(header(Some(summary))).child(
        h_flex()
            .w_full()
            .h(px(height))
            .items_start()
            .child(column("topo-app", &g.apps, &apps, app_w, cx))
            .child(ribbons(left, left_colors, height, 1.2))
            .child(column("topo-route", &g.routes, &routes, route_w, cx))
            .child(ribbons(right, right_colors, height, 0.8))
            .child(column("topo-sink", &g.sinks, &sinks, sink_w, cx)),
    )
}

fn flow_key(flow: &RouteFlowSummary) -> String {
    format!(
        "{}\u{0}{}\u{0}{}\u{0}{}",
        flow.process_name, flow.process_path, flow.route_kind, flow.route_target
    )
}

/// Bytes per drawn flow. The core keeps one path per rule, so two rules that
/// send an app to the same route (say a group and a node it picks) share a
/// key here and their bytes add up; keeping only one of them read as 0 B/s.
fn flow_totals(flows: &[RouteFlowSummary]) -> std::collections::HashMap<String, u64> {
    let mut totals = std::collections::HashMap::new();
    for f in flows {
        let sum: &mut u64 = totals.entry(flow_key(f)).or_default();
        *sum = sum.saturating_add(f.up_bytes.saturating_add(f.down_bytes));
    }
    totals
}

/// Label every flow the way the rest of the overview does.
fn inputs(app: &ProxyFilterApp, flows: &[RouteFlowSummary]) -> Vec<FlowIn> {
    let totals = flow_totals(flows);
    let mut rates = app
        .topology_rates
        .borrow_mut()
        .sample(web_time::Instant::now(), totals)
        .clone();
    let names = crate::ui::views::connections::proxy_names(app);
    let name_of = |id: &str| names.get(id).cloned().unwrap_or_else(|| id.to_owned());
    flows
        .iter()
        .map(|flow| {
            app_icons::warm_name_index(&flow.process_name, &flow.process_path);
            let (route, label) = match flow.route_kind.as_str() {
                "proxy" => (Kind::Proxy, name_of(&flow.route_target)),
                "direct_nic" => (Kind::Nic, tr::topology_route_nic(&flow.route_target)),
                "bypass" => (Kind::Bypass, tr::topology_route_bypass().to_owned()),
                "block" => (Kind::Block, tr::topology_route_block().to_owned()),
                _ => (Kind::Direct, tr::topology_route_direct().to_owned()),
            };
            FlowIn {
                app_key: format!("{}\u{0}{}", flow.process_name, flow.process_path),
                app_label: app_label(&flow.process_name, &flow.process_path).to_owned(),
                app_icon: (flow.process_path.clone(), flow.process_name.clone()),
                route_key: format!("{}\u{0}{}", flow.route_kind, flow.route_target),
                route_label: label,
                route,
                ruled: featured::by_rule(flow),
                bytes: flow.up_bytes.saturating_add(flow.down_bytes),
                // Shared keys carry their summed speed once.
                rate: rates.remove(&flow_key(flow)).unwrap_or(0.0),
                conns: flow.total_conns,
                active: flow.active_conns,
            }
        })
        .collect()
}

fn color(kind: Kind, cx: &App) -> Hsla {
    let theme = cx.theme();
    match kind {
        // The same two colours as the rate chart's legend above.
        Kind::Proxy => theme.chart_1,
        Kind::Direct => theme.chart_2,
        Kind::Nic => theme.chart_3,
        Kind::Bypass => theme.chart_4,
        Kind::Block => theme.danger,
        Kind::App | Kind::Internet => theme.muted_foreground,
    }
}

/// A node's speed right now, or for the block, how many flows it stopped.
/// The ribbons' width still shows the session's bytes.
fn volume(n: &Node) -> SharedString {
    if n.kind == Kind::Block {
        tr::topology_flows(n.conns).into()
    } else {
        format_bps(n.rate.round() as u64).into()
    }
}

fn icon(kind: Kind) -> AssetIcon {
    match kind {
        Kind::Proxy => AssetIcon::Globe,
        Kind::Direct => AssetIcon::Zap,
        Kind::Nic => AssetIcon::EthernetPort,
        Kind::Bypass => AssetIcon::ShieldCheck,
        Kind::Block => AssetIcon::ShieldAlert,
        Kind::App => AssetIcon::Layers,
        Kind::Internet => AssetIcon::Globe,
    }
}

/// One column of nodes, absolutely placed at their stacked slots.
fn column(
    key: &'static str,
    nodes: &[Node],
    slots: &[(f32, f32)],
    width: f32,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let theme = cx.theme();
    let boxes = nodes
        .iter()
        .zip(slots)
        .enumerate()
        .map(|(i, (n, (top, h)))| {
            let accent = color(n.kind, cx);
            // Built once on hover, so no live speed here: the box shows it.
            let tip = if n.kind == Kind::Block {
                tr::topology_tip_blocked(n.label.clone(), n.conns)
            } else {
                tr::topology_tip(n.label.clone(), format_bytes(n.bytes), n.conns)
            };
            let members: Vec<ProgramLine> = n
                .members
                .iter()
                .zip(&n.member_icons)
                .map(|(label, (path, name))| ProgramLine {
                    path: path.clone(),
                    name: name.clone(),
                    label: label.clone(),
                })
                .collect();
            // The folded applications open on a click.
            let opens = n.other && n.kind == Kind::App;
            let lead = match (&n.icon, n.kind) {
                (Some((path, name)), _) => {
                    app_icons::app_icon(path, name, 15., cx).into_any_element()
                }
                (None, kind) => Icon::new(icon(kind))
                    .with_size(px(13.))
                    .text_color(if kind == Kind::App {
                        theme.muted_foreground
                    } else {
                        accent
                    })
                    .into_any_element(),
            };
            h_flex()
                .id((key, i))
                .absolute()
                .left_0()
                .top(px(*top))
                .w(px(width))
                .h(px(*h))
                .px_2()
                .gap_1p5()
                .items_center()
                .overflow_hidden()
                .rounded(SUBCARD_RADIUS)
                .border_1()
                .border_color(accent.opacity(0.38))
                .bg(accent.opacity(if n.kind == Kind::App { 0.08 } else { 0.14 }))
                .text_size(TABLE_TEXT)
                .map(|b| {
                    if members.is_empty() {
                        b.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    } else {
                        b.tooltip(program_tooltip(
                            Some(tip.clone()),
                            members.clone(),
                            TIP_NAMES,
                        ))
                    }
                })
                .when(opens, |b| {
                    b.cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_other_apps(cx)))
                })
                .child(div().flex_shrink_0().child(lead))
                .child(div().flex_1().min_w_0().truncate().child(n.label.clone()))
                .when(n.active > 0, |b| {
                    b.child(
                        div()
                            .size(px(6.))
                            .rounded_full()
                            .bg(theme.success)
                            .flex_shrink_0(),
                    )
                })
                .when(*h >= 22. && width >= FIGURE_FROM_W, |b| {
                    b.child(
                        div()
                            .flex_shrink_0()
                            .text_size(CAPTION)
                            .text_color(theme.muted_foreground)
                            .child(volume(n)),
                    )
                })
        });
    div()
        .relative()
        .flex_shrink_0()
        .w(px(width))
        .h_full()
        .children(boxes)
}

/// Painted ribbons between two columns; each is a filled band with cubic
/// edges, so wide flows read as wide and crossings stay soft.
fn ribbons(bands: Vec<Band>, colors: Vec<Hsla>, height: f32, grow: f32) -> Div {
    div()
        .h(px(height))
        .flex_basis(px(0.))
        .flex_grow(grow)
        .flex_shrink(1.)
        .min_w(px(RIBBON_W))
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let (x0, x1) = (bounds.left(), bounds.right());
                    let mid = x0 + (x1 - x0) * 0.5;
                    let y = |v: f32| bounds.top() + px(v);
                    for band in &bands {
                        // A path that carried no bytes yet (a block, a fresh
                        // connection) still gets a hairline, so it stays visible.
                        let band = band.thick(MIN_RIBBON);
                        let mut path = PathBuilder::fill();
                        path.move_to(point(x0, y(band.from.0)));
                        path.cubic_bezier_to(
                            point(x1, y(band.to.0)),
                            point(mid, y(band.from.0)),
                            point(mid, y(band.to.0)),
                        );
                        path.line_to(point(x1, y(band.to.1)));
                        path.cubic_bezier_to(
                            point(x0, y(band.from.1)),
                            point(mid, y(band.to.1)),
                            point(mid, y(band.from.1)),
                        );
                        path.close();
                        if let Ok(path) = path.build() {
                            window.paint_path(path, colors[band.link]);
                        }
                    }
                },
            )
            .size_full(),
        )
}

fn empty(cx: &App) -> Div {
    let theme = cx.theme();
    h_flex()
        .rounded(SUBCARD_RADIUS)
        .bg(palette::track(cx))
        .border_1()
        .border_color(theme.border)
        .px_3()
        .py_2p5()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_2()
        .child(
            div()
                .text_size(TABLE_TEXT)
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.foreground)
                .child(tr::topology_empty()),
        )
        .child(hint(tr::topology_empty_hint(), cx))
}

#[cfg(test)]
mod tests {
    #[test]
    fn narrow_columns_shrink_together_and_still_fit() {
        for room in [320.0_f32, 520., 650., 900., 1600.] {
            let [a, b, c] = super::widths(room);
            assert!(a + b + c + 2. * super::RIBBON_W <= room.max(56.), "{room}");
        }
        assert_eq!(super::widths(1600.), [212., 232., 188.]);
    }

    #[test]
    fn non_finite_or_negative_room_produces_finite_zero_widths() {
        assert_eq!(super::widths(f32::NAN), [0., 0., 0.]);
        assert_eq!(super::widths(f32::NEG_INFINITY), [0., 0., 0.]);
        assert_eq!(super::widths(-50.), [0., 0., 0.]);
        assert_eq!(super::widths(f32::INFINITY), [212., 232., 188.]);
    }

    use super::{flow_key, flow_totals};
    use proxyfilter_core::RouteFlowSummary;

    fn flow(rule: &str, bytes: u64) -> RouteFlowSummary {
        RouteFlowSummary {
            process_name: "python3".into(),
            process_path: "/usr/bin/python3".into(),
            rule_name: rule.into(),
            rule_source: Default::default(),
            action_label: String::new(),
            route_kind: "proxy".into(),
            route_target: "node-a".into(),
            active_conns: 1,
            total_conns: 1,
            up_bytes: bytes,
            down_bytes: 0,
        }
    }

    #[test]
    fn rules_sharing_a_route_add_their_bytes() {
        let flows = [flow("via group", 9000), flow("straight to A", 0)];
        let totals = flow_totals(&flows);
        assert_eq!(totals.len(), 1);
        assert_eq!(totals[&flow_key(&flows[0])], 9000);
    }
}
