//! One classic-table row: selection rail, zebra striping, hit outline and the
//! per-column cells described by `columns.rs`. Interactive cells (switch,
//! reorder pair) stop mouse propagation so pressing a control never selects
//! the row; plain cells let the click bubble to the row's select handler.
use super::super::super::filter;
use super::super::super::nav_state::ActionState;
use super::super::super::rows::{HostLogic, RuleRow};
use super::super::attach_rule_drag;
use super::super::columns::{cell_box, Col, NARROW, WIDE};
use super::cells;
use crate::i18n::rules::list as tr;
use crate::ui::components::hint;
use crate::ui::tokens::TABLE_TEXT;
use crate::ui::widgets::chips::{app_chip_single_line, host_chip_single_line};
use crate::ui::widgets::data_table;
use crate::ui::widgets::pill::{tag_pill, TagTone};
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{h_flex, theme::ActiveTheme, v_flex, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

const WIDE_H: f32 = 36.;
const COMPACT_H: f32 = 52.;

pub(super) fn render(
    app: &ProxyFilterApp,
    row: &RuleRow,
    index: usize,
    hit: bool,
    total_rules: usize,
    compact: bool,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let selected = app.rule_screen.selected.as_deref() == Some(row.id.as_str());
    let theme = cx.theme().clone();
    let search = app.rule_screen.search.text(cx);
    let reorder_ok = filter::reorder_enabled(app.rule_filter, app.rule_screen.proto, &search);
    // In-row arrows act on this row directly: it always counts as "selected".
    let state = ActionState {
        selected: true,
        draft: app.rule.is_some(),
        reorder_ok,
        first: row.position <= 1,
        last: row.position >= total_rules,
    };
    let cols: &[Col] = if compact { NARROW } else { WIDE };
    let id = row.id.clone();
    let can_drag = reorder_ok && app.rule.is_none();
    let mut el = h_flex()
        .id(format!("rule-row-{id}"))
        .h(px(if compact { COMPACT_H } else { WIDE_H }))
        .w_full()
        .items_center()
        .gap_2()
        .px_3()
        .when(index > 0, |r| r.border_t_1().border_color(theme.border))
        .when(hit, |r| r.border_1().border_color(theme.success))
        .cursor_pointer()
        .when(index % 2 == 1 && !selected, |r| {
            r.bg(data_table::zebra_bg(cx))
        })
        .when(!selected, |r| r.hover(|s| s.bg(theme.secondary_hover)))
        .when(selected, |r| r.bg(theme.sidebar_accent))
        .when(!row.enabled, |r| r.opacity(0.55))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                if event.click_count == 2 {
                    let rule = this
                        .core
                        .config
                        .read()
                        .rules
                        .iter()
                        .find(|r| r.id == id)
                        .cloned();
                    if let Some(rule) = rule {
                        this.edit_rule(rule, window, cx);
                    }
                } else {
                    this.rule_screen.selected = Some(id.clone());
                    this.confirm = None;
                    cx.notify();
                }
            }),
        );
    el = attach_rule_drag(el, row, can_drag, cx);
    // 3px selection rail reserved on every row so columns stay aligned; the
    // header renders the same spacer without a colour.
    el = el.child(data_table::row_rail(selected, theme.primary));
    for col in cols {
        el = el.child(cell(row, col, hit, compact, state, can_drag, cx));
    }
    el
}

fn cell(
    row: &RuleRow,
    col: &Col,
    hit: bool,
    compact: bool,
    state: ActionState,
    can_drag: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let inner = match col.key {
        "enable" => cells::enable(row, cx),
        "pos" => cells::position(row, can_drag, cx),
        "name" => name_cell(row, hit, compact, cx),
        "apps" => apps_cell(row, cx),
        "hosts" => hosts_cell(row, cx),
        "ports" => cells::ports(row, cx),
        "proto" => cells::proto(row, cx),
        "action" => cells::action(row, cx),
        "hits" => cells::hits(row, cx),
        "reorder" => cells::reorder(row, state, cx),
        _ => div(),
    };
    cell_box(col.kind).child(inner)
}

fn name_cell(row: &RuleRow, hit: bool, compact: bool, cx: &Context<ProxyFilterApp>) -> Div {
    let has_status_tags = row.shadowed_by.is_some() || !row.enabled || hit;
    let name = div()
        .min_w_0()
        .text_size(TABLE_TEXT)
        .font_semibold()
        .truncate()
        .child(row.name.clone());
    let tags = h_flex()
        .items_center()
        .gap_1()
        .flex_shrink_0()
        .when_some(row.shadowed_by, |r, pos| {
            r.child(tag_pill(
                crate::i18n::rules::shadowed_badge(pos),
                TagTone::Warning,
                cx,
            ))
        })
        .when(!row.enabled, |r| {
            r.child(tag_pill(tr::disabled(), TagTone::Neutral, cx))
        })
        .when(hit, |r| r.child(tag_pill(tr::hits(), TagTone::Accent, cx)));
    if compact {
        return v_flex()
            .min_w_0()
            .gap_0p5()
            .justify_center()
            .child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .min_w_0()
                    .child(name.flex_1())
                    .when(has_status_tags, |line| line.child(tags)),
            )
            .child(hint(compact_summary(row), cx).truncate());
    }
    // Single-line uniform height: priority is conveyed directly by row order (#1, #2...),
    // so omit the redundant numeric weight tag and only show live state badges when active.
    h_flex()
        .items_center()
        .gap_1p5()
        .min_w_0()
        .w_full()
        .child(name.flex_1())
        .when(has_status_tags, |line| line.child(tags))
}

/// `应用 → 主机:端口 · 协议` for the narrow two-line name cell.
fn compact_summary(row: &RuleRow) -> String {
    let list = |items: &[String]| {
        if items.is_empty() {
            tr::any().to_owned()
        } else {
            items.join(";")
        }
    };
    let hosts = if row.hosts.is_empty() {
        tr::any().to_owned()
    } else {
        row.hosts
            .iter()
            .map(|h| h.text.as_str())
            .collect::<Vec<_>>()
            .join(";")
    };
    format!(
        "{} → {}:{} · {}",
        list(&row.apps),
        hosts,
        list(&row.ports),
        if row.protocol == proxyfilter_core::TransportProtocol::Any {
            tr::all().to_owned()
        } else {
            row.protocol.label().to_owned()
        }
    )
}

fn apps_cell(row: &RuleRow, cx: &Context<ProxyFilterApp>) -> Div {
    if row.apps.is_empty() {
        return hint(tr::any(), cx);
    }
    app_chip_single_line(format!("rule-apps-{}", row.id), &row.apps, cx)
}

fn hosts_cell(row: &RuleRow, cx: &Context<ProxyFilterApp>) -> Div {
    let mut chips = h_flex().items_center().gap_1().min_w_0().overflow_hidden();
    match row.host_logic {
        HostLogic::None => return hint(tr::any(), cx),
        HostLogic::Or => {
            chips = chips.child(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr::or()),
            );
        }
        HostLogic::And => {
            chips = chips.child(tag_pill(tr::all_of(), TagTone::Warning, cx));
        }
        HostLogic::Single => {}
    }
    chips.child(host_chip_single_line(
        format!("rule-hosts-{}", row.id),
        &row.hosts,
        cx,
    ))
}
