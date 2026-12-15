//! One classic-table row: selection rail, zebra striping, hit outline and the
//! per-column cells described by `columns.rs`. Interactive cells (switch,
//! reorder pair) stop mouse propagation so pressing a control never selects
//! the row; plain cells let the click bubble to the row's select handler.
use super::super::super::filter;
use super::super::super::nav_state::ActionState;
use super::super::super::rows::{HostLogic, RuleRow};
use super::super::columns::{cell_box, Col, NARROW, WIDE};
use super::cells;
use crate::i18n::rules::list as tr;
use crate::ui::components::hint;
use crate::ui::widgets::chips::{chip_list, text_chip_list};
use crate::ui::widgets::pill::{tag_pill, TagTone};
use crate::ui::ProxyFiterApp;
use gpui_kit::component::{h_flex, theme::ActiveTheme, v_flex, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

const WIDE_H: f32 = 54.;
const COMPACT_H: f32 = 66.;

pub(super) fn render(
    app: &ProxyFiterApp,
    row: &RuleRow,
    index: usize,
    hit: bool,
    total_rules: usize,
    compact: bool,
    cx: &Context<ProxyFiterApp>,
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
    let mut el = h_flex()
        .id(format!("rule-row-{id}"))
        .h(px(if compact { COMPACT_H } else { WIDE_H }))
        .w_full()
        .items_center()
        .gap_2()
        .px_3()
        // Transparent border keeps hit rows the same height as plain rows.
        .border_1()
        .border_color(if hit {
            theme.success
        } else {
            theme.border.opacity(0.)
        })
        .cursor_pointer()
        .when(index % 2 == 1, |r| r.bg(theme.muted.opacity(0.3)))
        .when(!selected, |r| r.hover(|s| s.bg(theme.muted.opacity(0.6))))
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
    // 3px selection rail reserved on every row so columns stay aligned; the
    // header renders the same spacer without a colour.
    el = el.child(
        div()
            .w(px(3.))
            .h_full()
            .flex_shrink_0()
            .when(selected, |rail| rail.bg(theme.primary)),
    );
    for col in cols {
        el = el.child(cell(row, col, hit, compact, state, cx));
    }
    el
}

fn cell(
    row: &RuleRow,
    col: &Col,
    hit: bool,
    compact: bool,
    state: ActionState,
    cx: &Context<ProxyFiterApp>,
) -> Div {
    let inner = match col.key {
        "enable" => cells::enable(row, cx),
        "pos" => cells::position(row, cx),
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

fn name_cell(row: &RuleRow, hit: bool, compact: bool, cx: &Context<ProxyFiterApp>) -> Div {
    let name = div()
        .w_full()
        .min_w_0()
        .text_sm()
        .font_semibold()
        .truncate()
        .child(row.name.clone());
    let tags = h_flex()
        .items_center()
        .gap_1()
        .flex_wrap()
        .overflow_hidden()
        .child(tag_pill(
            crate::i18n::rules::priority_badge(row.priority),
            TagTone::Neutral,
            cx,
        ))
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
            .child(name)
            .child(tags)
            .child(hint(compact_summary(row), cx).truncate());
    }
    v_flex()
        .min_w_0()
        .gap_1()
        .justify_center()
        .child(name)
        .child(tags)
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
        if row.protocol == proxyfiter_core::TransportProtocol::Any {
            tr::all().to_owned()
        } else {
            row.protocol.label().to_owned()
        }
    )
}

fn apps_cell(row: &RuleRow, cx: &Context<ProxyFiterApp>) -> Div {
    if row.apps.is_empty() {
        return hint(tr::any(), cx);
    }
    text_chip_list(&row.apps, 2, cx)
}

fn hosts_cell(row: &RuleRow, cx: &Context<ProxyFiterApp>) -> Div {
    let mut chips = h_flex().items_center().gap_1().min_w_0();
    match row.host_logic {
        HostLogic::None => return hint(tr::any(), cx),
        HostLogic::Or => {
            chips = chips.child(
                div()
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
    chips.child(chip_list(&row.hosts, 2, cx))
}
