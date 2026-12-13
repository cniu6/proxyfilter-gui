//! Use the immutable rule ID for every interaction, even after resorting the list.
use super::model::{action, Page};
use crate::i18n::rules as tr;
use crate::ui::{
    components::{card, hint},
    controls::deletion,
    tokens::ROW_RADIUS,
    Confirm, ProxyFiterApp,
};
use gpui_kit::component::{
    button::Button, h_flex, switch::Switch, theme::ActiveTheme, v_flex, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::RoutingRule;
use std::collections::HashMap;

fn heading(rule: &RoutingRule) -> Div {
    div()
        .text_sm()
        .font_medium()
        .truncate()
        .text_ellipsis_middle()
        .child(format!("P{}  {}", rule.priority, rule.name))
}

pub(super) fn context(app: &ProxyFiterApp, page: &Page, cx: &App) -> Div {
    let selected = app.rule.as_ref().and_then(|draft| draft.original_id());
    card(cx)
        .gap_1()
        .child(div().font_semibold().child(tr::saved_rules()))
        .child(hint(page.summary(app.rule_filter, selected), cx).mb_1())
        .when(page.rules.is_empty(), |panel| {
            panel.child(hint(tr::no_rules_title(), cx))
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
                .child(heading(rule))
                .child(
                    hint(
                        format!(
                            "{} · {}",
                            if rule.enabled {
                                tr::enabled()
                            } else {
                                tr::disabled()
                            },
                            action(&rule.action)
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

pub(super) fn rows(
    app: &ProxyFiterApp,
    rules: Vec<RoutingRule>,
    hits: HashMap<String, u64>,
    cx: &Context<ProxyFiterApp>,
) -> Div {
    card(cx)
        .py_1()
        .gap_0()
        .children(rules.into_iter().enumerate().map(|(i, rule)| {
            let count = hits.get(&rule.id).copied().unwrap_or_default();
            let expanded = app.rule_screen.expanded.as_ref() == Some(&rule.id);
            let selected =
                app.rule.as_ref().and_then(|draft| draft.original_id()) == Some(rule.id.as_str());
            let id = rule.id.clone();
            let panel = v_flex().py_2().gap_2().when(i > 0, |row| {
                row.border_t_1().border_color(cx.theme().border)
            });
            let text = v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(heading(&rule))
                .child(
                    hint(
                        format!(
                            "{} · {} · {} {count}",
                            rule.protocol.label(),
                            action(&rule.action),
                            tr::count_unit()
                        ),
                        cx,
                    )
                    .truncate(),
                );
            let more = Button::new(format!("rule-more-{id}"))
                .small()
                .outline()
                .label(if expanded {
                    tr::collapse()
                } else {
                    tr::show_conditions()
                })
                .toggled(expanded)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.rule_screen.expanded = (!expanded).then(|| id.clone());
                    this.confirm = None;
                    cx.notify();
                }));
            let mut row = h_flex().items_center().gap_2().child(text).child(more);
            let more = expanded.then(|| conditions(&rule, cx));
            if app.rule.is_none() {
                row = row.child(operations(app, rule, i, cx));
            } else {
                row = row.child(hint(
                    if selected {
                        tr::editor_saved()
                    } else if rule.enabled {
                        tr::enabled()
                    } else {
                        tr::disabled()
                    },
                    cx,
                ));
            }
            panel
                .child(row)
                .when_some(more, |p, details| p.child(details))
        }))
}

fn conditions(rule: &RoutingRule, cx: &App) -> Div {
    let fields = [
        (tr::process(), &rule.processes),
        (tr::domain(), &rule.domains),
        (tr::cidr(), &rule.cidrs),
        (tr::port(), &rule.ports),
    ];
    v_flex()
        .bg(cx.theme().muted)
        .p_2()
        .rounded(ROW_RADIUS)
        .gap_1()
        .child(div().text_sm().child(rule.name.clone()))
        .child(hint(
            tr::protocol_action(
                crate::i18n::common::transport(rule.protocol),
                action(&rule.action),
            ),
            cx,
        ))
        .children(fields.into_iter().map(|(label, values)| {
            let value = if values.is_empty() {
                tr::any().into()
            } else {
                values.join("; ")
            };
            hint(format!("{label} · {value}"), cx)
        }))
}

fn operations(
    app: &ProxyFiterApp,
    rule: RoutingRule,
    index: usize,
    cx: &Context<ProxyFiterApp>,
) -> Div {
    let id = rule.id.clone();
    let toggle = Switch::new(format!("rule-enabled-{id}"))
        .checked(rule.enabled)
        .accessibility_label(tr::enable_rule(&rule.name))
        .on_change(cx.listener(move |this, value, _, cx| {
            if this.rule.is_some() {
                return;
            }
            this.change_config(tr::updated(), |cfg| {
                if let Some(target) = cfg.rules.iter_mut().find(|r| r.id == id) {
                    target.enabled = *value;
                }
            });
            cx.notify();
        }));
    let remove = deletion(app, Confirm::DeleteRule(rule.id.clone()), index, cx);
    let edit = Button::new(format!("edit-rule-{}", rule.id))
        .small()
        .outline()
        .label(tr::edit())
        .on_click(cx.listener(move |this, _, w, cx| {
            this.begin_rule(
                Some(rule.clone()),
                String::new(),
                rule.action.clone(),
                w,
                cx,
            )
        }));
    h_flex()
        .items_center()
        .gap_2()
        .child(toggle)
        .child(edit)
        .child(remove)
}
