//! Compact style: one borderless card of 28px single-line rows — `#n`,
//! switch, name, summary, action text and the ▲▼ pair per `columns.rs`.
//! Rows are separated by 1px lines instead of zebra striping, and the
//! default-action row stays pinned at the bottom.
use crate::i18n::rules::list as tr;
mod model;
mod row;

use super::super::rows::{self, ActionKind, RuleRow};
use super::columns::{cell_box, Col};
use super::compact_columns::{COMPACT, COMPACT_NARROW};
use crate::ui::components::{card, hint};
use crate::ui::widgets::pill::action_accent;
use crate::ui::ProxyFiterApp;
use gpui_kit::component::{h_flex, theme::ActiveTheme, v_flex, StyledExt};
use gpui_kit::*;

pub(super) fn render(app: &ProxyFiterApp, rows: &[RuleRow], cx: &Context<ProxyFiterApp>) -> Div {
    // Same hit source as the other styles: the last offline preview's rule id.
    let hit_id = app
        .tester
        .result
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .map(|r| r.rule_id.as_str());
    // Copy everything the rows need, then drop the guard before building the
    // row tree: a queued config writer would deadlock a recursive read here.
    let (total, empty, kind, label) = {
        let cfg = app.core.config.read();
        let (kind, label) =
            rows::describe_action_with_groups(&cfg.default_action, &cfg.proxies, &cfg.proxy_groups);
        (cfg.rules.len(), cfg.rules.is_empty(), kind, label)
    };
    let cols: &[Col] = if app.compact { COMPACT_NARROW } else { COMPACT };
    let theme = cx.theme().clone();

    // No inner scroller: the page shell is the only scroll container.
    let card = card(cx).overflow_hidden();
    let mut body = v_flex();
    for (index, rule) in rows.iter().enumerate() {
        if index > 0 {
            body = body.child(div().h(px(1.)).w_full().bg(theme.border));
        }
        body = body.child(row::render(
            app,
            rule,
            cols,
            hit_id == Some(rule.id.as_str()),
            total,
            cx,
        ));
    }
    if rows.is_empty() {
        body = body.child(div().p_4().child(hint(
            if empty {
                tr::no_rules_yet()
            } else {
                tr::no_matching_rules()
            },
            cx,
        )));
    }
    body = body.child(default_row(cols, &kind, &label, cx));
    card.child(body)
}

/// Pinned fallback row on the same column grid; 「更改…」 takes the reorder
/// slot and the action renders as the same dot + text label as data rows.
fn default_row(cols: &[Col], kind: &ActionKind, label: &str, cx: &Context<ProxyFiterApp>) -> Div {
    use super::super::actions::edit_default_action;
    let theme = cx.theme().clone();
    let accent = action_accent(*kind, cx);
    let mut el = h_flex()
        .w_full()
        .items_center()
        .gap_2()
        .px_3()
        .py_1()
        .border_t_1()
        .border_color(theme.border)
        .bg(theme.muted.opacity(0.3));
    for col in cols {
        match col.key {
            "enable" => continue,
            "pos" => {
                el = el.child(
                    div()
                        .w(px(84.))
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .truncate()
                        .child(tr::default()),
                );
                continue;
            }
            _ => {}
        }
        let inner = match col.key {
            "name" => div()
                .text_sm()
                .font_semibold()
                .truncate()
                .child(tr::unmatched())
                .into_any_element(),
            "summary" => div().into_any_element(),
            "action" => h_flex()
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
                        .child(label.to_owned()),
                )
                .into_any_element(),
            "reorder" => edit_default_action(cx).into_any_element(),
            _ => div().into_any_element(),
        };
        el = el.child(cell_box(col.kind).child(inner));
    }
    el
}
