//! Card style: each rule is a panel spelling out its conditions and action —
//! position badge and name up top, the action pill with protocol and hit bar
//! underneath, then full application/host/port chip rows and an ops strip.
//! Panels sit directly in the page column; chips are the only bordered bits,
//! so no card nests inside another card.
use crate::i18n::rules::list as tr;
mod sections;

use super::super::actions;
use super::super::filter;
use super::super::nav_state::{disabled_reason, ActionState, RowAction, DEFAULT_RULE_ID};
use super::super::rows::{self, ActionKind, RuleRow};
use super::{attach_rule_drag, drag_grip, enable_control, shielded};
use crate::ui::components::hint;
use crate::ui::tokens::{BODY, ROW_RADIUS};
use crate::ui::widgets::pill::{action_pill, position_badge, tag_pill, TagTone};
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    theme::ActiveTheme,
    v_flex, Disableable, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::Move;

pub(super) fn render(app: &ProxyFilterApp, rows: &[RuleRow], cx: &Context<ProxyFilterApp>) -> Div {
    let search = app.rule_screen.search.text(cx);
    let reorder_ok = filter::reorder_enabled(app.rule_filter, app.rule_screen.proto, &search);
    let draft = app.rule.is_some();
    let (total, def_kind, def_label) = {
        let cfg = app.core.config.read();
        let (k, l) =
            rows::describe_action_with_groups(&cfg.default_action, &cfg.proxies, &cfg.proxy_groups);
        (cfg.rules.len(), k, l)
    };
    // Same hit source as the classic table: the last offline preview's rule id.
    let hit_id = app
        .tester
        .result
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .map(|r| r.rule_id.as_str());
    v_flex()
        .gap_2()
        .children(rows.iter().map(|row| {
            // In-card arrows act on this row directly: it always counts as
            // "selected", exactly like the classic row does.
            let state = ActionState {
                selected: true,
                draft,
                reorder_ok,
                first: row.position <= 1,
                last: row.position >= total,
            };
            card_row(app, row, state, hit_id == Some(row.id.as_str()), cx)
        }))
        .child(default_card(
            app,
            &def_kind,
            &def_label,
            hit_id == Some("default"),
            cx,
        ))
}

fn default_card(
    app: &ProxyFilterApp,
    kind: &ActionKind,
    label: &str,
    hit: bool,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let selected = app.rule_screen.selected.as_deref() == Some(DEFAULT_RULE_ID);
    let theme = cx.theme().clone();
    div()
        .id("rule-card-default")
        .flex()
        .flex_col()
        .rounded(ROW_RADIUS)
        .border_2()
        .border_color(if selected {
            theme.link
        } else if hit {
            theme.success
        } else {
            theme.border
        })
        .bg(if selected {
            theme.link.opacity(0.06)
        } else {
            theme.muted.opacity(0.24)
        })
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                if event.click_count == 2 {
                    actions::open_default_editor(this, window, cx);
                } else {
                    this.rule_screen.selected = Some(DEFAULT_RULE_ID.to_owned());
                    this.confirm = None;
                    cx.notify();
                }
            }),
        )
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .px_3()
                .pt_2()
                .child(tag_pill(tr::default(), TagTone::Neutral, cx))
                .child(
                    h_flex()
                        .items_center()
                        .gap_1()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(BODY)
                                .font_semibold()
                                .truncate()
                                .child(tr::default_rule_title()),
                        )
                        .when(hit, |r| r.child(tag_pill(tr::hits(), TagTone::Accent, cx))),
                )
                .child(shielded(
                    Switch::new("card-default-enabled")
                        .checked(true)
                        .disabled(true)
                        .tooltip(tr::default_immutable()),
                )),
        )
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap_2()
                .px_3()
                .py_2()
                .child(hint(
                    format!(
                        "{}: {} · {}: {} · {}: {}",
                        tr::applications(),
                        tr::any(),
                        tr::target_host(),
                        tr::any(),
                        tr::port(),
                        tr::any()
                    ),
                    cx,
                ))
                .child(action_pill(*kind, label.to_owned(), cx)),
        )
        .child(shielded(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_2()
                .px_3()
                .py_2()
                .border_t_1()
                .border_color(theme.border)
                .child(hint(tr::default_immutable(), cx))
                .child(actions::edit_default_action(cx)),
        ))
}

fn card_row(
    app: &ProxyFilterApp,
    row: &RuleRow,
    state: ActionState,
    hit: bool,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let selected = app.rule_screen.selected.as_deref() == Some(row.id.as_str());
    let theme = cx.theme().clone();
    let id = row.id.clone();
    let can_drag = state.reorder_ok && !state.draft;
    let card = div()
        .id(format!("rule-card-{id}"))
        .flex()
        .flex_col()
        .rounded(ROW_RADIUS)
        .border_2()
        .border_color(if selected { theme.link } else { theme.border })
        .when(selected, |p| p.bg(theme.link.opacity(0.06)))
        .when(!row.enabled, |p| p.opacity(0.55))
        .cursor_pointer()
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
        .child(head(row, hit, can_drag, cx))
        .child(sections::action_line(row, cx))
        .child(sections::condition_rows(row, cx))
        .child(ops(row, state, cx));
    attach_rule_drag(card, row, can_drag, cx)
}

/// Badge + name (+ state pills) on the left, enable switch on the right.
fn head(row: &RuleRow, hit: bool, can_drag: bool, cx: &Context<ProxyFilterApp>) -> Div {
    h_flex()
        .items_center()
        .gap_2()
        .px_3()
        .pt_2()
        .when(can_drag, |r| r.child(drag_grip(cx)))
        .child(position_badge(row.position, cx))
        .child(
            h_flex()
                .items_center()
                .gap_1()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(BODY)
                        .font_semibold()
                        .truncate()
                        .child(row.name.clone()),
                )
                .when(!row.enabled, |r| {
                    r.child(tag_pill(tr::disabled(), TagTone::Neutral, cx))
                })
                .when(hit, |r| r.child(tag_pill(tr::hits(), TagTone::Accent, cx)))
                .when_some(row.shadowed_by, |r, pos| {
                    r.child(tag_pill(
                        crate::i18n::rules::shadowed_badge(pos),
                        TagTone::Warning,
                        cx,
                    ))
                }),
        )
        .child(enable_control(row, cx))
}

/// Bottom ops strip: 编辑 / 克隆 / ▲ / ▼ / 移除. The whole strip is
/// `shielded` so a press never reaches the card's select/edit handler, and
/// delete arms the shared `Confirm::DeleteRule` strip under the toolbar.
fn ops(row: &RuleRow, state: ActionState, cx: &Context<ProxyFilterApp>) -> Div {
    let arrow =
        |key: &'static str, icon: IconName, action: RowAction, how: Move, tip: &'static str| {
            let reason = disabled_reason(&state, action);
            let rid = row.id.clone();
            let name = row.name.clone();
            Button::new(format!("card-{key}-{}", row.id))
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
        // `w_full` keeps the top border spanning the card; the shielded
        // wrapper itself already stretches to the panel's width.
        h_flex()
            .w_full()
            .items_center()
            .gap_1()
            .px_3()
            .pt_1()
            .pb_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(actions::edit_rule_button(&row.id, "card", cx))
            .child(actions::clone_rule_button(&row.id, "card", cx))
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
            ))
            .child(actions::remove_rule_button(&row.id, "card", cx)),
    )
}
