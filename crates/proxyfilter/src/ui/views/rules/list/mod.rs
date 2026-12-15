//! The rules list: one dense, virtual table (`table.rs`) plus the shared
//! drag grip, drag payload, enable switch and the editor's side panel.
use crate::i18n::rules::list as tr;
use crate::ui::tokens::{BODY, CAPTION};
mod table;

pub(super) use table::{render, visible};

use super::{model, rows::RuleRow};
use crate::ui::{
    components::{card, hint},
    tokens::{self, ROW_RADIUS},
    ProxyFilterApp,
};
use gpui_kit::component::{h_flex, switch::Switch, theme::ActiveTheme, v_flex, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Classic 2x3 vertical 6-dot drag grip (`⋮⋮`) placed at the leading edge of
/// every draggable rule row so priority dragging feels natural and unmistakable.
pub(super) fn drag_grip(cx: &App) -> Div {
    let dot_color = cx.theme().muted_foreground.opacity(0.75);
    let col = || {
        v_flex()
            .gap(px(2.))
            .child(div().w(px(2.5)).h(px(2.5)).rounded_full().bg(dot_color))
            .child(div().w(px(2.5)).h(px(2.5)).rounded_full().bg(dot_color))
            .child(div().w(px(2.5)).h(px(2.5)).rounded_full().bg(dot_color))
    };
    h_flex()
        .items_center()
        .justify_center()
        .gap(px(2.))
        .px(px(2.))
        .py(px(2.))
        .flex_shrink_0()
        .cursor_grab()
        .child(col())
        .child(col())
}

#[derive(Clone)]
pub(super) struct DragRule {
    pub id: String,
    pub label: String,
}

struct DraggedRuleView(String);

impl Render for DraggedRuleView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_1p5()
            .rounded(ROW_RADIUS)
            .bg(theme.popover)
            .border_1()
            .border_color(theme.primary)
            .shadow_md()
            .text_size(CAPTION)
            .font_semibold()
            .text_color(theme.foreground)
            .child(drag_grip(cx))
            .child(self.0.clone())
    }
}

/// Attach intuitive drag-and-drop priority reordering to any rule row/card when unfiltered.
pub(super) fn attach_rule_drag(
    el: Stateful<Div>,
    row: &RuleRow,
    reorder_ok: bool,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    if !reorder_ok {
        return el;
    }
    let payload = DragRule {
        id: row.id.clone(),
        label: format!("#{} · {}", row.position, row.name),
    };
    let drop_target_id = row.id.clone();
    el.on_drag(payload, |drag, _, _, cx| {
        cx.new(|_| DraggedRuleView(drag.label.clone()))
    })
    .drag_over::<DragRule>(|style, _, _, cx| {
        style
            .border_t_2()
            .border_color(cx.theme().primary)
            .bg(cx.theme().primary.opacity(0.10))
    })
    .on_drop::<DragRule>(cx.listener(move |this, dragged: &DragRule, window, cx| {
        this.reorder_rule_to(&dragged.id, &drop_target_id, window, cx);
    }))
}

/// Read-only saved-rules panel shown beside the editor on wide windows.
pub(super) fn context(app: &ProxyFilterApp, page: &model::Page, cx: &App) -> Div {
    let selected = app.rule.as_ref().and_then(|draft| draft.original_id());
    // Evaluation positions come from the core ordering, not raw priority.
    // Keys are owned so the config guard drops before the panel is built.
    let (positions, nodes, groups, default_action) = {
        let cfg = app.core.config.read();
        let pos: std::collections::HashMap<String, usize> =
            proxyfilter_core::evaluation_order(&cfg.rules)
                .iter()
                .enumerate()
                .map(|(pos, &i)| (cfg.rules[i].id.clone(), pos + 1))
                .collect();
        (
            pos,
            cfg.proxies.clone(),
            cfg.proxy_groups.clone(),
            cfg.default_action.clone(),
        )
    };
    let default_action_text = model::action_with_groups(&default_action, &nodes, &groups);
    card(cx)
        .gap_1()
        .child(
            div()
                .font_semibold()
                .child(crate::i18n::rules::saved_rules()),
        )
        .child(hint(page.summary(app.rule_filter, selected), cx).mb_1())
        .children(page.rules.iter().map(|rule| {
            let active = selected == Some(rule.id.as_str());
            let action = model::action_with_groups(&rule.action, &nodes, &groups);
            h_flex()
                .h(tokens::TABLE_ROW_H)
                .rounded(ROW_RADIUS)
                .px_2()
                .gap_2()
                .items_center()
                .text_size(tokens::TABLE_TEXT)
                .when(!rule.enabled, |row| row.opacity(0.55))
                .when(active, |row| {
                    row.bg(cx.theme().primary.opacity(0.12))
                        .text_color(cx.theme().foreground)
                })
                .child(
                    div()
                        .w(px(26.))
                        .flex_shrink_0()
                        .text_size(tokens::CAPTION)
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            positions
                                .get(rule.id.as_str())
                                .map_or_else(String::new, |p| p.to_string()),
                        ),
                )
                .child(div().flex_1().min_w_0().truncate().child(rule.name.clone()))
                .child(
                    div()
                        .max_w(px(120.))
                        .flex_shrink_0()
                        .truncate()
                        .text_size(tokens::CAPTION)
                        .text_color(cx.theme().muted_foreground)
                        .child(if rule.enabled {
                            action
                        } else {
                            tr::disabled().to_string()
                        }),
                )
        }))
        .child(
            v_flex()
                .mt_1()
                .pt_2()
                .border_t_1()
                .border_color(cx.theme().border)
                .rounded(ROW_RADIUS)
                .px_2()
                .py_1()
                .gap_0p5()
                .bg(cx.theme().muted.opacity(0.28))
                .child(
                    div()
                        .text_size(BODY)
                        .font_medium()
                        .truncate()
                        .child(format!("{} · {}", tr::default(), tr::default_rule_title())),
                )
                .child(hint(default_action_text, cx).truncate()),
        )
}

/// Presses on a control must not reach a row's mouse-down select handler.
/// The wrapper is the control's ancestor, so its handler runs first during
/// bubble dispatch and `stop_propagation` shields the row.
pub(super) fn shielded(child: impl IntoElement) -> Div {
    div()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(child)
}

/// Enable switch for the dense table rows; wrapped by the caller in
/// `shielded` so toggling never selects the row.
pub(super) fn enable_control_small(row: &RuleRow, cx: &Context<ProxyFilterApp>) -> Div {
    enable_switch(row, true, cx)
}

fn enable_switch(row: &RuleRow, small: bool, cx: &Context<ProxyFilterApp>) -> Div {
    let id = row.id.clone();
    let toggle = Switch::new(format!("rule-enabled-{id}"))
        .checked(row.enabled)
        .accessibility_label(crate::i18n::rules::enable_rule(&row.name))
        .when(small, |s| s.xsmall())
        .on_change(cx.listener(move |this, value, window, cx| {
            if this.rule.is_some() {
                return;
            }
            let rid = id.clone();
            let enabled = *value;
            this.change_config(
                crate::i18n::rules::updated(),
                window,
                cx,
                move |cfg| {
                    if let Some(target) = cfg.rules.iter_mut().find(|r| r.id == rid) {
                        target.enabled = enabled;
                    }
                },
                |_, _, _, _| {},
            );
            cx.notify();
        }));
    shielded(toggle)
}

/// Small proportional bar beside the hit count; the busiest rule fills it.
pub(super) fn hit_bar(ratio: f32, cx: &App) -> Div {
    h_flex()
        .h(px(4.))
        .w_full()
        .rounded_full()
        .bg(cx.theme().border)
        // Clip the fill: `relative` sizes against the track, and rounding can
        // push a 1.0 fill a fraction past it.
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(gpui_kit::relative(ratio.clamp(0.0, 1.0)))
                .rounded_full()
                .bg(cx.theme().link),
        )
}
