//! Compact style: one borderless card of 28px single-line rows — `#n`,
//! switch, name, summary, action text and the ▲▼ pair per `columns.rs`.
//! Rows are separated by 1px lines instead of zebra striping, and the
//! default-action row stays pinned at the bottom.
use crate::i18n::rules::list as tr;
mod model;
mod row;

use super::super::nav_state::DEFAULT_RULE_ID;
use super::super::rows::{self, ActionKind, RuleRow};
use super::columns::{cell_box, Col};
use super::compact_columns::{COMPACT, COMPACT_NARROW};
use super::shielded;
use crate::ui::components::hint;
use crate::ui::widgets::data_table;
use crate::ui::widgets::pill::action_accent;
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{
    h_flex, switch::Switch, theme::ActiveTheme, v_flex, Disableable, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

pub(super) fn render(app: &ProxyFilterApp, rows: &[RuleRow], cx: &Context<ProxyFilterApp>) -> Div {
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

    // Unified flush table container shared with Classic & Connections tables.
    let mut table = data_table::table_card(cx);
    let mut header = data_table::table_header(cx).py_1p5();
    for col in cols {
        header = header.child(cell_box(col.kind).child(if (col.header)().is_empty() {
            div()
        } else {
            div().truncate().child((col.header)())
        }));
    }
    table = table.child(header);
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
    if !empty && rows.is_empty() {
        body = body.child(div().p_4().child(hint(tr::no_matching_rules(), cx)));
    }
    body = body.child(default_row(app, cols, &kind, &label, cx));
    table.child(body)
}

/// Pinned fallback row on the same column grid; 「更改…」 takes the reorder
/// slot and the action renders as the same dot + text label as data rows.
fn default_row(
    app: &ProxyFilterApp,
    cols: &[Col],
    kind: &ActionKind,
    label: &str,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    use super::super::actions::{edit_default_action, open_default_editor};
    let theme = cx.theme().clone();
    let accent = action_accent(*kind, cx);
    let selected = app.rule_screen.selected.as_deref() == Some(DEFAULT_RULE_ID);
    let mut el = h_flex()
        .id("compact-row-default")
        .w_full()
        .items_center()
        .gap_2()
        .px_3()
        .py_1()
        .border_t_1()
        .border_color(theme.border)
        .bg(if selected {
            theme.sidebar_accent
        } else {
            theme.muted.opacity(0.3)
        })
        .when(!selected, |r| r.hover(|s| s.bg(theme.muted.opacity(0.55))))
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                if event.click_count == 2 {
                    open_default_editor(this, window, cx);
                } else {
                    this.rule_screen.selected = Some(DEFAULT_RULE_ID.to_owned());
                    this.confirm = None;
                    cx.notify();
                }
            }),
        )
        .child(data_table::row_rail(selected, theme.primary));
    for col in cols {
        let inner = match col.key {
            "enable" => h_flex()
                .w_full()
                .items_center()
                .justify_end()
                .child(shielded(
                    Switch::new("compact-default-enabled")
                        .xsmall()
                        .checked(true)
                        .disabled(true)
                        .tooltip(tr::default_immutable()),
                ))
                .into_any_element(),
            "pos" => div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .truncate()
                .child(tr::default())
                .into_any_element(),
            "name" => div()
                .text_sm()
                .font_semibold()
                .truncate()
                .child(tr::default_rule_title())
                .into_any_element(),
            "summary" => hint(tr::all_connections_all(), cx).into_any_element(),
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
            "reorder" => shielded(edit_default_action(cx)).into_any_element(),
            _ => div().into_any_element(),
        };
        el = el.child(cell_box(col.kind).child(inner));
    }
    el
}
