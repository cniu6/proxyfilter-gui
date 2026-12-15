//! One compact row: a 28px single line — `#n`, the small enable switch,
//! name, summary, action text label and the ▲▼ pair. Interactive cells stop
//! mouse propagation so a control press never selects the row.
use super::super::super::filter;
use super::super::super::nav_state::{disabled_reason, ActionState, RowAction};
use super::super::super::rows::RuleRow;
use super::super::columns::{cell_box, Col};
use super::super::{attach_rule_drag, drag_grip, enable_control_small, shielded};
use super::model::{action_text, display_name, summary};
use crate::i18n::rules::list as tr;
use crate::ui::components::hint;
use crate::ui::tokens::TABLE_TEXT;
use crate::ui::widgets::data_table;
use crate::ui::widgets::pill::{action_accent, tag_pill, TagTone};
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    Disableable, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::Move;

const ROW_H: f32 = 28.;

pub(super) fn render(
    app: &ProxyFilterApp,
    row: &RuleRow,
    cols: &[Col],
    hit: bool,
    total_rules: usize,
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
    let id = row.id.clone();
    let can_drag = reorder_ok && app.rule.is_none();
    let mut el = h_flex()
        .id(format!("rule-compact-{id}"))
        .h(px(ROW_H))
        .w_full()
        .items_center()
        .gap_2()
        .px_3()
        .when(hit, |r| r.border_1().border_color(theme.success))
        .cursor_pointer()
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
    el = el.child(data_table::row_rail(selected, theme.primary));
    for col in cols {
        el = el.child(cell(row, col, state, can_drag, cx));
    }
    el
}

fn cell(
    row: &RuleRow,
    col: &Col,
    state: ActionState,
    can_drag: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let inner = match col.key {
        "pos" => h_flex()
            .w_full()
            .items_center()
            .gap_1()
            .when(can_drag, |r| r.child(drag_grip(cx)))
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("#{}", row.position)),
            )
            .into_any_element(),
        "enable" => h_flex()
            .w_full()
            .items_center()
            .justify_end()
            .child(enable_control_small(row, cx))
            .into_any_element(),
        "name" => h_flex()
            .items_center()
            .gap_1()
            .min_w_0()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(TABLE_TEXT)
                    .font_semibold()
                    .truncate()
                    .child(display_name(&row.name)),
            )
            .when_some(row.shadowed_by, |r, pos| {
                r.child(tag_pill(
                    crate::i18n::rules::shadowed_badge(pos),
                    TagTone::Warning,
                    cx,
                ))
            })
            .into_any_element(),
        "summary" => hint(summary(row), cx).truncate().into_any_element(),
        "action" => action_label(row, cx).into_any_element(),
        "reorder" => reorder(row, state, cx).into_any_element(),
        _ => div().into_any_element(),
    };
    cell_box(col.kind).child(inner)
}

/// Semantic dot + accent-coloured text, not a pill.
fn action_label(row: &RuleRow, cx: &Context<ProxyFilterApp>) -> Div {
    let accent = action_accent(row.action.kind, cx);
    h_flex()
        .items_center()
        .gap_1()
        .min_w_0()
        .child(
            div()
                .w(px(6.))
                .h(px(6.))
                .rounded_full()
                .bg(accent)
                .flex_shrink_0(),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_xs()
                .font_medium()
                .text_color(accent)
                .truncate()
                .child(action_text(row)),
        )
}

/// Same ▲▼ availability as the toolbar via `nav_state::disabled_reason`.
fn reorder(row: &RuleRow, state: ActionState, cx: &Context<ProxyFilterApp>) -> Div {
    let arrow =
        |key: &'static str, icon: IconName, action: RowAction, how: Move, tip: &'static str| {
            let reason = disabled_reason(&state, action);
            let rid = row.id.clone();
            let name = row.name.clone();
            Button::new(format!("compact-{key}-{}", row.id))
                .xsmall()
                .ghost()
                .icon(icon)
                .accessibility_label(tr::rule_hint(tip, name))
                .tooltip(reason.unwrap_or(tip))
                .disabled(reason.is_some())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.reorder_rule(&rid, how, window, cx);
                }))
        };
    shielded(
        h_flex()
            .items_center()
            .gap_0p5()
            .child(arrow(
                "up",
                IconName::ArrowUp,
                RowAction::Up,
                Move::Up,
                tr::up(),
            ))
            .child(arrow(
                "down",
                IconName::ArrowDown,
                RowAction::Down,
                Move::Down,
                tr::down(),
            )),
    )
}
