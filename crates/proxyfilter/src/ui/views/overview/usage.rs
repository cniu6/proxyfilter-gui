//! Read-only breakdowns of the same cumulative usage displayed in the KPI row.
use super::{common, route_label, tr};
use crate::format::format_bytes;
use crate::i18n::connections as conn_tr;
use crate::ui::app_icons;
use crate::ui::components::{card, hint, section_header, vertical_rule};
use crate::ui::palette;
use crate::ui::tokens::SUBCARD_RADIUS;
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    h_flex, progress::Progress, tag::Tag, theme::ActiveTheme, v_flex, Icon, IconName, Sizable,
    StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::telemetry::{MERGED_KEY, UNKNOWN_PROCESS};
use proxyfilter_core::{RouteFlowSummary, TelemetrySnapshot};

const RANK_LIMIT: usize = 5;

/// Show both directions and keep migrated traffic of unknown route separate.
pub(super) fn routes(snap: &TelemetrySnapshot, cx: &App) -> Div {
    let theme = cx.theme();
    let mut panel = v_flex()
        .gap_2()
        .child(section_header(tr::traffic(), tr::traffic_help(), None, cx))
        .child(route(
            common::direct(),
            snap.direct_up_bytes,
            snap.direct_down_bytes,
            theme.chart_2,
            cx,
        ))
        .child(route(
            common::proxy(),
            snap.proxy_up_bytes,
            snap.proxy_down_bytes,
            theme.chart_1,
            cx,
        ));
    let other_up = snap
        .total_up_bytes
        .saturating_sub(snap.direct_up_bytes)
        .saturating_sub(snap.proxy_up_bytes);
    let other_down = snap
        .total_down_bytes
        .saturating_sub(snap.direct_down_bytes)
        .saturating_sub(snap.proxy_down_bytes);
    if other_up > 0 || other_down > 0 {
        panel = panel.child(route(
            tr::unclassified(),
            other_up,
            other_down,
            theme.muted_foreground,
            cx,
        ));
    }
    panel
}

fn route(label: &'static str, up: u64, down: u64, color: Hsla, cx: &App) -> Div {
    v_flex()
        .gap_1()
        .py_1()
        .border_t_1()
        .border_color(cx.theme().border)
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .child(route_label(label, color))
                .child(
                    div()
                        .text_sm()
                        .font_semibold()
                        .child(format_bytes(up.saturating_add(down))),
                ),
        )
        .child(hint(
            tr::directions(format_bytes(down), format_bytes(up)),
            cx,
        ))
}

fn app_label<'a>(name: &'a str, path: &str) -> &'a str {
    // The aggregate has no PID. Keep real applications with the same name and a known path.
    if name == MERGED_KEY && path.is_empty() {
        tr::other_apps()
    } else if name.is_empty()
        || (matches!(name, "mixed-client" | UNKNOWN_PROCESS) && path.is_empty())
    {
        common::unknown_process()
    } else {
        name
    }
}

struct Entry {
    label: String,
    detail: String,
    bytes: u64,
    icon: Option<(String, String)>,
}

fn node_entry<'a>(id: &str, bytes: u64, find_name: impl FnOnce(&str) -> Option<&'a str>) -> Entry {
    if id == MERGED_KEY {
        return Entry {
            label: tr::other_nodes().into(),
            detail: String::new(),
            bytes,
            icon: None,
        };
    }
    let name = find_name(id);
    Entry {
        label: name.unwrap_or(id).to_owned(),
        detail: name.map_or_else(String::new, |_| format!("ID: {id}")),
        bytes,
        icon: None,
    }
}

/// App usage excludes anonymous flows. Node IDs survive removal from the current profile.
pub(super) fn rankings(app: &ProxyFilterApp, cx: &App) -> Div {
    let snap = &app.snapshot;
    let apps = snap
        .app_summaries
        .iter()
        .filter(|item| item.up_bytes > 0 || item.down_bytes > 0)
        .take(RANK_LIMIT)
        .map(|item| {
            app_icons::warm_name_index(&item.process_name, &item.process_path);
            let show_icon = item.process_name != MERGED_KEY || !item.process_path.is_empty();
            Entry {
                label: app_label(&item.process_name, &item.process_path).to_owned(),
                detail: item.process_path.clone(),
                bytes: item.up_bytes.saturating_add(item.down_bytes),
                icon: show_icon.then(|| (item.process_path.clone(), item.process_name.clone())),
            }
        })
        .collect();
    let mut by_node: Vec<_> = snap
        .per_proxy_bytes
        .iter()
        .filter(|(_, bytes)| **bytes > 0)
        .collect();
    by_node.sort_unstable_by(|(a, x), (b, y)| y.cmp(x).then_with(|| a.cmp(b)));
    let (nodes, direct_details) = {
        let cfg = app.core.config.read();
        let entries = by_node
            .into_iter()
            .take(RANK_LIMIT)
            .map(|(id, &bytes)| {
                node_entry(id, bytes, |key| {
                    cfg.proxies
                        .iter()
                        .find(|node| node.id == key)
                        .map(|node| node.name.as_str())
                })
            })
            .collect();
        (entries, cfg.advanced_protection.handle_direct_connections)
    };
    let mut app_card = ranking(tr::apps(), tr::no_app_usage(), apps, cx);
    if !direct_details {
        app_card = app_card.child(hint(tr::direct_privacy(), cx));
    }
    let node_card = ranking(tr::nodes(), tr::no_node_usage(), nodes, cx);
    if app.compact {
        card(cx).child(app_card).child(
            node_card
                .border_t_1()
                .border_color(cx.theme().border)
                .pt_3(),
        )
    } else {
        card(cx)
            .flex_row()
            .p_4()
            .gap_4()
            .items_stretch()
            .child(app_card.flex_1().min_w_0())
            .child(vertical_rule(cx))
            .child(node_card.flex_1().min_w_0())
    }
}

fn ranking(title: &'static str, empty: &'static str, entries: Vec<Entry>, cx: &App) -> Div {
    let Some(top) = entries.first().map(|item| item.bytes) else {
        return v_flex()
            .gap_1()
            .child(section_header(title, empty, None, cx));
    };
    let subtitle = tr::ranking(RANK_LIMIT);
    v_flex()
        .gap_3()
        .child(section_header(title, subtitle, None, cx))
        .children(entries.into_iter().enumerate().map(|(i, item)| {
            let ratio = item.bytes as f64 / top as f64;
            let total = format_bytes(item.bytes);
            let bar = Progress::new((title, i))
                .small()
                .value((ratio * 100.) as f32)
                .accessibility_label(tr::total_label(&item.label, &total));
            let mut row = v_flex().gap_1().child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .text_xs()
                    .when_some(item.icon, |line, (path, name)| {
                        line.child(app_icons::app_icon(&path, &name, 16., cx))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_medium()
                            .child(item.label),
                    )
                    .child(div().flex_shrink_0().child(total)),
            );
            if !item.detail.is_empty() {
                row = row.child(hint(item.detail, cx).truncate().text_ellipsis_middle());
            }
            row.child(bar)
        }))
}

/// Visual pipeline from application -> matched rule/guard -> resolved node/NIC -> Internet.
pub(super) fn topology(app: &ProxyFilterApp, cx: &App) -> Div {
    let theme = cx.theme();
    let snap = &app.snapshot;
    let flows: Vec<&RouteFlowSummary> = snap.route_flows.iter().take(8).collect();
    let panel = card(cx).gap_3().child(section_header(
        tr::topology_title(),
        tr::topology_subtitle(),
        None,
        cx,
    ));
    if flows.is_empty() {
        return panel.child(
            v_flex()
                .rounded(SUBCARD_RADIUS)
                .bg(palette::track(cx))
                .border_1()
                .border_color(theme.border)
                .p_4()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .text_sm()
                        .font_medium()
                        .text_color(theme.foreground)
                        .child(tr::topology_empty()),
                )
                .child(hint(tr::topology_empty_hint(), cx)),
        );
    }
    let cfg = app.core.config.read();
    let resolve_proxy_name = |id: &str| -> String {
        cfg.proxy_groups
            .iter()
            .find(|g| g.id == id)
            .map(|g| g.name.clone())
            .or_else(|| {
                cfg.proxies
                    .iter()
                    .find(|n| n.id == id)
                    .map(|n| n.name.clone())
            })
            .unwrap_or_else(|| id.to_owned())
    };
    let hop = |icon: AssetIcon, text: String, accent: Hsla| {
        h_flex()
            .items_center()
            .gap_1p5()
            .px_2p5()
            .py_1()
            .rounded(px(6.))
            .bg(accent.opacity(0.12))
            .border_1()
            .border_color(accent.opacity(0.28))
            .max_w(px(210.))
            .child(Icon::new(icon).with_size(px(13.)).text_color(accent))
            .child(
                div()
                    .text_xs()
                    .font_medium()
                    .text_color(theme.foreground)
                    .truncate()
                    .child(text),
            )
    };
    let arrow = |color: Hsla| {
        div().px_0p5().child(
            Icon::new(IconName::ChevronRight)
                .with_size(px(12.))
                .text_color(color),
        )
    };

    let rows = flows.into_iter().map(|flow| {
        app_icons::warm_name_index(&flow.process_name, &flow.process_path);
        let app_name = app_label(&flow.process_name, &flow.process_path).to_owned();
        let app_hop_el = h_flex()
            .items_center()
            .gap_1p5()
            .px_2p5()
            .py_1()
            .rounded(px(6.))
            .bg(theme.primary.opacity(0.12))
            .border_1()
            .border_color(theme.primary.opacity(0.28))
            .max_w(px(210.))
            .child(app_icons::app_icon(
                &flow.process_path,
                &flow.process_name,
                14.,
                cx,
            ))
            .child(
                div()
                    .text_xs()
                    .font_medium()
                    .text_color(theme.foreground)
                    .truncate()
                    .child(app_name),
            );
        let rule_text = conn_tr::rule_name(flow.rule_source, &flow.rule_name).to_owned();
        let (route_icon, route_text, tone): (AssetIcon, String, Hsla) =
            match flow.route_kind.as_str() {
                "proxy" => (
                    AssetIcon::Globe,
                    tr::topology_route_proxy(resolve_proxy_name(&flow.route_target)),
                    theme.chart_1,
                ),
                "direct_nic" => (
                    AssetIcon::EthernetPort,
                    tr::topology_route_nic(&flow.route_target),
                    theme.chart_2,
                ),
                "bypass" => (
                    AssetIcon::ShieldCheck,
                    tr::topology_route_bypass().to_owned(),
                    theme.info,
                ),
                "block" => (
                    AssetIcon::ShieldCheck,
                    tr::topology_route_block().to_owned(),
                    theme.danger,
                ),
                _ => (
                    AssetIcon::Zap,
                    tr::topology_route_direct().to_owned(),
                    theme.chart_2,
                ),
            };
        let total = flow.up_bytes.saturating_add(flow.down_bytes);
        h_flex()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap_2()
            .p_2p5()
            .rounded(SUBCARD_RADIUS)
            .bg(palette::track(cx))
            .border_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .items_center()
                    .flex_wrap()
                    .gap_1p5()
                    .min_w_0()
                    .when(flow.active_conns > 0, |row| {
                        row.child(div().size(px(7.)).rounded_full().bg(theme.success))
                    })
                    .child(app_hop_el)
                    .child(arrow(tone))
                    .child(hop(AssetIcon::Split, rule_text, theme.muted_foreground))
                    .child(arrow(tone))
                    .child(hop(route_icon, route_text, tone))
                    .when(flow.route_kind != "block", |row| {
                        row.child(arrow(tone)).child(hop(
                            AssetIcon::Globe,
                            tr::topology_internet().to_owned(),
                            tone,
                        ))
                    }),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .child(
                        Tag::secondary()
                            .small()
                            .child(tr::topology_flows(flow.total_conns)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child(format_bytes(total)),
                    ),
            )
    });
    panel.child(v_flex().gap_2().children(rows))
}

#[cfg(test)]
mod tests {
    use super::{app_label, node_entry};
    use proxyfilter_core::telemetry::MERGED_KEY;

    #[test]
    fn aggregate_usage_cannot_be_attributed_to_a_node_with_the_same_id() {
        let lookup = |id: &str| match id {
            "<其他>" => Some("未使用节点"),
            "node-1" => Some("普通节点"),
            _ => None,
        };
        let merged = node_entry("<其他>", 7, lookup);
        assert_eq!(merged.label, "其他节点（合并统计）");
        assert_eq!(merged.bytes, 7);
        assert!(merged.detail.is_empty());
        assert_eq!(node_entry("node-1", 7, lookup).label, "普通节点");
        assert_eq!(node_entry("removed", 7, lookup).label, "removed");
        assert_eq!(app_label(MERGED_KEY, ""), "其他应用（合并统计）");
        crate::i18n::with_locale(crate::i18n::Locale::En, || {
            assert_eq!(app_label(MERGED_KEY, ""), "Other apps (combined)");
            assert_eq!(app_label(MERGED_KEY, "/bin/app"), MERGED_KEY);
            assert_eq!(node_entry("node-1", 7, lookup).label, "普通节点");
        });
    }

    #[test]
    fn anonymous_mixed_traffic_does_not_invent_a_process() {
        assert_eq!(app_label("mixed-client", ""), "未识别进程");
        assert_eq!(app_label("", ""), "未识别进程");
        assert_eq!(
            app_label("mixed-client", "test/mixed-client"),
            "mixed-client"
        );
        assert_eq!(app_label("browser", ""), "browser");
    }
}
