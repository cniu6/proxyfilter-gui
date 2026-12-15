//! Flow rail pieces: the numbered node column, the select/edit wrapper for
//! each card, the 「未命中 ↓」 connector and the dashed default endpoint.
use super::super::super::actions::edit_default_action;
use super::super::super::nav_state::ActionState;
use super::super::super::rows::{self, RuleRow};
use super::super::attach_rule_drag;
use super::card;
use super::model::{shows_fallthrough, NodeMark};
use crate::i18n::rules::list as tr;
use crate::ui::widgets::pill::{action_accent, action_pill, tag_pill, TagTone};
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{h_flex, theme::ActiveTheme, v_flex, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Rail gutter width: the node column the 2px line runs through.
fn gutter(compact: bool) -> f32 {
    if compact {
        20.
    } else {
        24.
    }
}

/// One flow entry: node column on the rail, condition card on the right.
/// Clicking selects; double-click edits — same semantics as the other styles.
pub(super) fn item(
    row: &RuleRow,
    mark: NodeMark,
    state: ActionState,
    selected: bool,
    compact: bool,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let id = row.id.clone();
    let dimmed = mark == NodeMark::Dimmed;
    let can_drag = state.reorder_ok && !state.draft;
    let entry = h_flex()
        .id(format!("rule-flow-{id}"))
        .w_full()
        .items_start()
        .gap_3()
        .cursor_pointer()
        .when(!row.enabled || dimmed, |el| {
            el.opacity(if row.enabled { 0.6 } else { 0.55 })
        })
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
        )
        .child(node_column(row, mark, compact, cx))
        .child(card::card(row, mark, state, selected, cx));
    attach_rule_drag(entry, row, can_drag, cx)
}

/// The 24px (20px narrow) numbered node sitting on the 2px rail, with the
/// line continuing to the card's bottom edge.
fn node_column(row: &RuleRow, mark: NodeMark, compact: bool, cx: &App) -> Div {
    let theme = cx.theme().clone();
    let accent = action_accent(row.action.kind, cx);
    let base = if compact { 20. } else { 24. };
    // A hit node grows a few pixels and takes the full accent border.
    let (size, border) = match mark {
        NodeMark::Hit => (base + 4., accent),
        _ => (base, accent.opacity(0.6)),
    };
    let digits = row.position.to_string();
    let node = div()
        .w(px(size))
        .h(px(size))
        .rounded_full()
        .border_2()
        .border_color(border)
        .bg(accent.opacity(0.14))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .text_color(accent)
        .font_semibold()
        .when(digits.len() > 2, |n| n.text_size(px(9.)))
        .when(digits.len() <= 2, |n| n.text_xs())
        .child(digits);
    v_flex()
        .w(px(gutter(compact)))
        .flex_shrink_0()
        .items_center()
        // Short stub above the first node keeps the rail visually continuous.
        .child(div().w(px(2.)).h(px(6.)).bg(theme.border))
        .child(node)
        .child(div().w(px(2.)).flex_1().bg(theme.border))
}

/// Connector between two nodes: the rail continues and, while the fall-
/// through is meaningful, a muted 「未命中 ↓」 labels it.
pub(super) fn connector(mark: NodeMark, has_hit: bool, compact: bool, cx: &App) -> Div {
    let theme = cx.theme().clone();
    let mut line = h_flex().items_center().gap_3().w_full().child(
        div()
            .w(px(gutter(compact)))
            .flex_shrink_0()
            .flex()
            .justify_center()
            .child(div().w(px(2.)).h(px(14.)).bg(theme.border)),
    );
    if shows_fallthrough(mark, has_hit) {
        line = line.child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(tr::unmatched_down()),
        );
    }
    line
}

/// Dashed endpoint card: 「其余所有连接 → 默认动作」 with 「更改…」. It
/// lights up when the preview fell through every rule.
pub(super) fn endpoint(
    kind: &rows::ActionKind,
    label: &str,
    hit_default: bool,
    compact: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let theme = cx.theme().clone();
    h_flex()
        .w_full()
        .items_start()
        .gap_3()
        .child(
            v_flex()
                .w(px(gutter(compact)))
                .flex_shrink_0()
                .items_center()
                .child(div().w(px(2.)).h(px(6.)).bg(theme.border))
                .child(
                    div()
                        .w(px(if compact { 20. } else { 24. }))
                        .h(px(if compact { 20. } else { 24. }))
                        .rounded_full()
                        .border_1()
                        .border_color(theme.muted_foreground.opacity(0.5))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("→"),
                ),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .rounded(px(10.))
                .border_1()
                .border_dashed()
                .border_color(if hit_default {
                    theme.link
                } else {
                    theme.border
                })
                .bg(if hit_default {
                    theme.link.opacity(0.06)
                } else {
                    theme.secondary
                })
                .px_3()
                .py_2()
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .flex_wrap()
                        .child(div().text_sm().font_semibold().child(tr::remaining()))
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child("→"),
                        )
                        .child(action_pill(*kind, label.to_owned(), cx))
                        .when(hit_default, |c| {
                            c.child(tag_pill(tr::hits(), TagTone::Accent, cx))
                        })
                        .child(div().flex_1())
                        .child(edit_default_action(cx)),
                ),
        )
}
