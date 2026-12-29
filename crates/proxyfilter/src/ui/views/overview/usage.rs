//! Read-only breakdowns of the same cumulative usage displayed in the KPI row.
use super::featured::{self, Candidate};
use super::{common, route_label, tr};
use crate::format::format_bytes;
use crate::ui::app_icons;
use crate::ui::components::{card, hint, section_header, vertical_rule};
use crate::ui::tokens::{BODY, CAPTION, TABLE_TEXT};
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{
    h_flex, progress::Progress, theme::ActiveTheme, tooltip::Tooltip, v_flex, Icon, IconName,
    Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::telemetry::{MERGED_KEY, UNKNOWN_PROCESS};
use proxyfilter_core::{AppUsageSummary, TelemetrySnapshot};
use std::collections::HashSet;

const RANK_LIMIT: usize = 5;
/// Folded applications listed once "other apps" is opened.
const OPEN_LIMIT: usize = 20;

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
                        .text_size(BODY)
                        .font_semibold()
                        .child(format_bytes(up.saturating_add(down))),
                ),
        )
        .child(hint(
            tr::directions(format_bytes(down), format_bytes(up)),
            cx,
        ))
}

pub(super) fn app_label<'a>(name: &'a str, path: &str) -> &'a str {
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
    kind: Row,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Row {
    Plain,
    /// "Other apps", opened or not by a click.
    Fold(bool),
    /// An application listed under it.
    Child,
}

fn node_entry<'a>(id: &str, bytes: u64, find_name: impl FnOnce(&str) -> Option<&'a str>) -> Entry {
    if id == MERGED_KEY {
        return Entry {
            label: tr::other_nodes().into(),
            detail: String::new(),
            bytes,
            icon: None,
            kind: Row::Plain,
        };
    }
    let name = find_name(id);
    Entry {
        label: name.unwrap_or(id).to_owned(),
        detail: name.map_or_else(String::new, |_| format!("ID: {id}")),
        bytes,
        icon: None,
        kind: Row::Plain,
    }
}

fn app_entry(item: &AppUsageSummary, kind: Row) -> Entry {
    app_icons::warm_name_index(&item.process_name, &item.process_path);
    let show_icon = item.process_name != MERGED_KEY || !item.process_path.is_empty();
    Entry {
        label: app_label(&item.process_name, &item.process_path).to_owned(),
        detail: item.process_path.clone(),
        bytes: total(item),
        icon: show_icon.then(|| (item.process_path.clone(), item.process_name.clone())),
        kind,
    }
}

fn total(item: &AppUsageSummary) -> u64 {
    item.up_bytes.saturating_add(item.down_bytes)
}

/// The application rows: the named ones, then one row for all the others.
/// Also whether any application is named because a rule routes it.
fn app_entries(snap: &TelemetrySnapshot, open: bool) -> (Vec<Entry>, bool) {
    let ruled: HashSet<&str> = snap
        .route_flows
        .iter()
        .filter(|flow| featured::by_rule(flow))
        .map(|flow| featured::app_id(&flow.process_name, &flow.process_path))
        .collect();
    let used: Vec<&AppUsageSummary> = snap
        .app_summaries
        .iter()
        .filter(|item| total(item) > 0)
        .collect();
    let aggregate =
        |item: &AppUsageSummary| item.process_name == MERGED_KEY && item.process_path.is_empty();
    let candidates: Vec<Candidate<usize>> = used
        .iter()
        .enumerate()
        .filter(|(_, item)| !aggregate(item))
        .map(|(i, item)| Candidate {
            key: i,
            weight: total(item) as f64,
            ruled: ruled.contains(featured::app_id(&item.process_name, &item.process_path)),
        })
        .collect();
    let any_ruled = candidates.iter().any(|app| app.ruled);
    let named = featured::named(candidates, RANK_LIMIT);
    let mut entries: Vec<Entry> = named
        .iter()
        .map(|&i| app_entry(used[i], Row::Plain))
        .collect();
    let rest: Vec<&AppUsageSummary> = used
        .iter()
        .enumerate()
        .filter(|(i, _)| !named.contains(i))
        .map(|(_, item)| *item)
        .collect();
    if rest.is_empty() {
        return (entries, any_ruled);
    }
    let apps = rest.iter().filter(|item| !aggregate(item)).count();
    entries.push(Entry {
        label: if apps == 0 {
            tr::other_apps().to_owned()
        } else {
            tr::other_apps_count(apps)
        },
        detail: String::new(),
        bytes: rest
            .iter()
            .fold(0, |sum: u64, item| sum.saturating_add(total(item))),
        icon: None,
        kind: if apps == 0 {
            Row::Plain
        } else {
            Row::Fold(open)
        },
    });
    if open {
        entries.extend(
            rest.iter()
                .filter(|item| !aggregate(item))
                .take(OPEN_LIMIT)
                .map(|item| app_entry(item, Row::Child)),
        );
    }
    (entries, any_ruled)
}

/// App usage excludes anonymous flows. Node IDs survive removal from the current profile.
pub(super) fn rankings(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    let snap = &app.snapshot;
    let (apps, any_ruled) = app_entries(snap, app.overview_others_open);
    let subtitle = if any_ruled {
        tr::ranking_routed().to_owned()
    } else if apps.iter().any(|entry| entry.kind != Row::Plain) {
        tr::ranking_traffic().to_owned()
    } else {
        tr::ranking(RANK_LIMIT)
    };
    let mut by_node: Vec<_> = snap
        .per_proxy_bytes
        .iter()
        .filter(|(_, bytes)| **bytes > 0)
        .collect();
    by_node.sort_unstable_by(|(a, x), (b, y)| y.cmp(x).then_with(|| a.cmp(b)));
    let names = crate::ui::views::connections::proxy_names(app);
    let nodes = by_node
        .into_iter()
        .take(RANK_LIMIT)
        .map(|(id, &bytes)| node_entry(id, bytes, |key| names.get(key).map(String::as_str)))
        .collect();
    let direct_details = app
        .core
        .config
        .read()
        .advanced_protection
        .handle_direct_connections;
    let mut app_card = ranking(tr::apps(), subtitle, tr::no_app_usage(), apps, cx);
    if !direct_details {
        app_card = app_card.child(hint(tr::direct_privacy(), cx));
    }
    let node_card = ranking(
        tr::nodes(),
        tr::ranking(RANK_LIMIT),
        tr::no_node_usage(),
        nodes,
        cx,
    );
    if app.compact {
        card(cx).child(app_card).child(
            node_card
                .border_t_1()
                .border_color(cx.theme().border)
                .pt_2p5(),
        )
    } else {
        card(cx)
            .flex_row()
            .p_3()
            .gap_3()
            .items_stretch()
            .child(app_card.flex_1().min_w_0())
            .child(vertical_rule(cx))
            .child(node_card.flex_1().min_w_0())
    }
}

fn ranking(
    title: &'static str,
    subtitle: String,
    empty: &'static str,
    entries: Vec<Entry>,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let Some(top) = entries.iter().map(|item| item.bytes).max() else {
        return v_flex()
            .gap_1()
            .child(section_header(title, empty, None, cx));
    };
    let theme = cx.theme();
    let rows = entries.into_iter().enumerate().map(|(i, item)| {
        let ratio = item.bytes as f64 / top as f64;
        let total = format_bytes(item.bytes);
        let bar = Progress::new((title, i))
            .small()
            .value((ratio * 100.) as f32)
            .accessibility_label(tr::total_label(&item.label, &total));
        let detail = item.detail;
        let kind = item.kind;
        h_flex()
            .id((title, i + 100))
            .h(px(30.))
            .w_full()
            .min_w_0()
            .items_center()
            .gap_2()
            .when(i > 0, |r| r.border_t_1().border_color(theme.border))
            .when(!detail.is_empty(), |r| {
                r.tooltip(move |window, cx| Tooltip::new(detail.clone()).build(window, cx))
            })
            .when(matches!(kind, Row::Fold(_)), |r| {
                r.cursor_pointer()
                    .role(Role::Button)
                    .aria_expanded(kind == Row::Fold(true))
                    .hover(|s| s.bg(theme.foreground.opacity(0.05)))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_other_apps(cx)))
                    .child(
                        Icon::new(if kind == Row::Fold(true) {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .with_size(px(13.))
                        .text_color(theme.muted_foreground),
                    )
            })
            .when(kind == Row::Child, |r| r.pl_5())
            .when_some(item.icon, |line, (path, name)| {
                line.child(app_icons::app_icon(&path, &name, 15., cx))
            })
            .child(
                div()
                    .w(px(124.))
                    .flex_shrink_0()
                    .min_w_0()
                    .truncate()
                    .text_size(TABLE_TEXT)
                    .font_medium()
                    .text_color(theme.foreground)
                    .child(item.label),
            )
            .child(div().flex_1().min_w(px(48.)).child(bar))
            .child(
                div()
                    .w(px(72.))
                    .flex_shrink_0()
                    .text_right()
                    .text_size(CAPTION)
                    .text_color(theme.muted_foreground)
                    .child(total),
            )
    });
    v_flex()
        .gap_2()
        .child(section_header(title, subtitle, None, cx))
        .child(v_flex().children(rows))
}

/// Visual pipeline from application -> matched rule/guard -> resolved node/NIC -> Internet,
/// rendered in the same flush `data_table` grid as Rules and Connections.
#[cfg(test)]
mod tests {
    use super::{app_entries, app_label, node_entry, Row};
    use proxyfilter_core::telemetry::MERGED_KEY;
    use proxyfilter_core::{AppUsageSummary, RouteFlowSummary, TelemetrySnapshot};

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

    fn used(name: &str, bytes: u64) -> AppUsageSummary {
        AppUsageSummary {
            process_name: name.into(),
            process_path: format!("/bin/{name}"),
            active_conns: 0,
            total_conns: 1,
            up_bytes: 0,
            down_bytes: bytes,
            up_bps: 0,
            down_bps: 0,
            primary_action: String::new(),
        }
    }

    #[test]
    fn the_ranking_names_proxied_apps_and_folds_the_rest_into_one_row() {
        let flow = |name: &str| RouteFlowSummary {
            process_name: name.into(),
            process_path: format!("/bin/{name}"),
            rule_name: "rule".into(),
            rule_source: Default::default(),
            action_label: String::new(),
            route_kind: "proxy".into(),
            route_target: "node".into(),
            active_conns: 0,
            total_conns: 1,
            up_bytes: 0,
            down_bytes: 0,
        };
        let snap = TelemetrySnapshot {
            app_summaries: vec![used("download", 900), used("browser", 500), used("curl", 1)],
            route_flows: vec![flow("browser"), flow("curl")],
            ..Default::default()
        };
        let brief = |open| -> Vec<(String, u64, Row)> {
            app_entries(&snap, open)
                .0
                .into_iter()
                .map(|e| (e.label, e.bytes, e.kind))
                .collect()
        };
        assert_eq!(
            brief(false),
            [
                ("browser".to_owned(), 500, Row::Plain),
                ("curl".to_owned(), 1, Row::Plain),
                ("其他应用（1 个）".to_owned(), 900, Row::Fold(false)),
            ]
        );
        assert_eq!(brief(true)[3], ("download".to_owned(), 900, Row::Child));
        assert!(app_entries(&snap, false).1);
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
