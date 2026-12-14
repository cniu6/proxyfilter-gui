//! Dense Proxifier-style table: the header and every row read the shared
//! column list from `columns.rs`, rows carry zebra striping, a selection
//! rail, a hit outline and a pinned default-action row at the bottom.
use crate::i18n::rules::list as tr;
mod cells;
mod row;

use super::super::rows::{self, RuleRow};
use super::columns::{cell_box, Col, NARROW, WIDE};
use crate::ui::components::{card, hint};
use crate::ui::ProxyFiterApp;
use gpui_kit::component::{h_flex, theme::ActiveTheme, v_flex};
use gpui_kit::*;

pub(super) fn render(app: &ProxyFiterApp, rows: &[RuleRow], cx: &Context<ProxyFiterApp>) -> Div {
    // The preview's matched rule id highlights exactly one row ("default" =
    // the fallback row, which has no RuleRow of its own).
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
        let (kind, label) = rows::describe_action(&cfg.default_action, &cfg.proxies);
        (cfg.rules.len(), cfg.rules.is_empty(), kind, label)
    };
    let compact = app.compact;
    let cols: &[Col] = if compact { NARROW } else { WIDE };

    // No inner scroller: the page shell is the only scroll container, so rows
    // flow at natural height and the whole page scrolls together. The card
    // keeps overflow_hidden only to clip zebra rows to the rounded corners.
    let mut card = card(cx).overflow_hidden();
    if !compact {
        card = card.child(header(cols, cx));
    }
    let mut body = v_flex();
    for (index, row) in rows.iter().enumerate() {
        let hit = hit_id == Some(row.id.as_str());
        body = body.child(row::render(app, row, index, hit, total, compact, cx));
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
    // Default-action row pinned below the rules, never selectable/reorderable.
    body = body.child(cells::default_row(cols, &kind, &label, cx));
    card.child(body)
}

/// Column header aligned with the rows through the same `columns` list and
/// the same 3px selection-rail spacer.
fn header(cols: &[Col], cx: &App) -> Div {
    let theme = cx.theme().clone();
    let mut line = h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .text_xs()
        .text_color(theme.muted_foreground)
        // Matches the 3px rail every data row reserves for its selection bar.
        .child(div().w(px(3.)).flex_shrink_0());
    for col in cols {
        line = line.child(cell_box(col.kind).child(if (col.header)().is_empty() {
            div()
        } else {
            div().truncate().child((col.header)())
        }));
    }
    // Data rows reserve a 1px border on every side; mirror that box here so
    // header and row content share the same horizontal inset. The separator
    // is a bottom border on the line because border color cannot differ per
    // side — the outer border stays fully transparent like the rows'.
    v_flex()
        .border_1()
        .border_color(theme.border.opacity(0.))
        .child(line.border_b_1().border_color(theme.border))
}
