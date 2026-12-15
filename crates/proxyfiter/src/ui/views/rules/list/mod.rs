//! One renderer per `RuleStyle`; rows and operations are shared so a new
//! style only needs to lay out the same `RuleRow` data differently.
use crate::i18n::rules::list as tr;
mod cards;
mod classic;
mod columns;
mod compact;
mod compact_columns;
mod flow;

use super::{model, rows::RuleRow, RuleStyle};
use crate::ui::{
    components::{card, hint},
    tokens::ROW_RADIUS,
    ProxyFiterApp,
};
use gpui_kit::component::{h_flex, switch::Switch, theme::ActiveTheme, v_flex, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

pub(super) fn render(app: &ProxyFiterApp, rows: &[RuleRow], cx: &Context<ProxyFiterApp>) -> Div {
    match app.rule_screen.style {
        RuleStyle::Classic => classic::render(app, rows, cx),
        RuleStyle::Cards => cards::render(app, rows, cx),
        RuleStyle::Compact => compact::render(app, rows, cx),
        RuleStyle::Flow => flow::render(app, rows, cx),
    }
}

/// Read-only saved-rules panel shown beside the editor on wide windows.
pub(super) fn context(app: &ProxyFiterApp, page: &model::Page, cx: &App) -> Div {
    let selected = app.rule.as_ref().and_then(|draft| draft.original_id());
    // Evaluation positions come from the core ordering, not raw priority.
    // Keys are owned so the config guard drops before the panel is built.
    let (positions, nodes, groups) = {
        let cfg = app.core.config.read();
        let pos: std::collections::HashMap<String, usize> =
            proxyfiter_core::evaluation_order(&cfg.rules)
                .iter()
                .enumerate()
                .map(|(pos, &i)| (cfg.rules[i].id.clone(), pos + 1))
                .collect();
        (pos, cfg.proxies.clone(), cfg.proxy_groups.clone())
    };
    card(cx)
        .gap_1()
        .child(
            div()
                .font_semibold()
                .child(crate::i18n::rules::saved_rules()),
        )
        .child(hint(page.summary(app.rule_filter, selected), cx).mb_1())
        .when(page.rules.is_empty(), |panel| {
            panel.child(hint(crate::i18n::rules::no_rules_title(), cx))
        })
        .children(page.rules.iter().map(|rule| {
            let active = selected == Some(rule.id.as_str());
            v_flex()
                .rounded(ROW_RADIUS)
                .px_2()
                .py_1()
                .gap_1()
                .when(active, |row| {
                    row.bg(cx.theme().sidebar_accent)
                        .text_color(cx.theme().sidebar_accent_foreground)
                })
                .child(
                    div()
                        .text_sm()
                        .font_medium()
                        .truncate()
                        .text_ellipsis_middle()
                        .child(match positions.get(rule.id.as_str()) {
                            Some(position) => format!("#{}  {}", position, rule.name),
                            None => rule.name.clone(),
                        }),
                )
                .child(
                    hint(
                        tr::enabled_state_action(
                            if rule.enabled {
                                tr::enabled()
                            } else {
                                tr::disabled()
                            },
                            model::action_with_groups(&rule.action, &nodes, &groups),
                        ),
                        cx,
                    )
                    .truncate()
                    .when(active, |text| {
                        text.text_color(cx.theme().sidebar_accent_foreground)
                    }),
                )
        }))
}

/// Presses on a control must not reach a row's mouse-down select handler.
/// The wrapper is the control's ancestor, so its handler runs first during
/// bubble dispatch and `stop_propagation` shields the row.
pub(super) fn shielded(child: impl IntoElement) -> Div {
    div()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(child)
}

/// Enable switch shared by every list style; wrapped in `shielded` so
/// toggling never selects the row.
pub(super) fn enable_control(row: &RuleRow, cx: &Context<ProxyFiterApp>) -> Div {
    enable_switch(row, false, cx)
}

/// XSmall variant for the 28px compact rows.
pub(super) fn enable_control_small(row: &RuleRow, cx: &Context<ProxyFiterApp>) -> Div {
    enable_switch(row, true, cx)
}

fn enable_switch(row: &RuleRow, small: bool, cx: &Context<ProxyFiterApp>) -> Div {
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

/// Small proportional bar under each row; width comes from `hit_ratio`.
pub(super) fn hit_bar(ratio: f32, cx: &App) -> Div {
    h_flex()
        .h(px(3.))
        .w_full()
        .rounded_full()
        .bg(cx.theme().muted)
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
