//! Quick bar above the rules list: switch the active profile and the core
//! engine, edit the default action and pick the list style without leaving
//! the page. Menu contents are snapshotted at render time; clicks reach the
//! app through a weak entity handle.
mod engine;
mod profile;
mod save;

use super::actions;
use super::rows;
use super::style::RuleStyle;
use crate::i18n::rules::bar as tr;
use crate::ui::widgets::pill::action_pill;
use crate::ui::widgets::segmented::segmented;
use crate::ui::{components::card, components::vertical_rule, ProxyFiterApp};
use gpui_kit::component::{h_flex, theme::ActiveTheme, v_flex, Disableable};
use gpui_kit::*;

pub(super) fn render(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Div {
    let mut column = v_flex().gap_1().child(
        card(cx)
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .child(profile::group(app, cx))
            // `self_stretch` keeps the 1px rule tall inside this `items_center`
            // row; everywhere else it already sits in `items_stretch` parents.
            .child(vertical_rule(cx).self_stretch())
            .child(engine::group(app, cx))
            .child(vertical_rule(cx).self_stretch())
            .child(default_group(app, cx))
            .child(vertical_rule(cx).self_stretch())
            .child(style_group(app, cx)),
    );
    if let Some(strip) = engine::stop_strip(app, cx) {
        column = column.child(strip);
    }
    if let Some(form) = save::render(app, cx) {
        column = column.child(form);
    }
    column
}

fn default_group(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Div {
    let (kind, label) = {
        let cfg = app.core.config.read();
        rows::describe_action_with_groups(&cfg.default_action, &cfg.proxies, &cfg.proxy_groups)
    };
    h_flex()
        .items_center()
        .gap_1()
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(tr::unmatched_arrow()),
        )
        .child(action_pill(kind, label, cx))
        .child(actions::edit_default_action(cx).disabled(app.rule.is_some()))
}

fn style_group(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Div {
    let options: Vec<(RuleStyle, &'static str)> = RuleStyle::ALL
        .iter()
        .map(|style| (*style, style.label()))
        .collect();
    segmented(
        "rule-style",
        &options,
        app.rule_screen.style,
        |this, style, _, _| this.set_rule_style(style),
        cx,
    )
}
