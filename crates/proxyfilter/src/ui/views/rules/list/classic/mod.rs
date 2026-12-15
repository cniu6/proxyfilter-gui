//! Dense Proxifier-style table: the header and every row read the shared
//! column list from `columns.rs`, rows carry zebra striping, a selection
//! rail, a hit outline and a pinned default-action row at the bottom.
use crate::i18n::rules::list as tr;
mod cells;
mod row;

use super::super::rows::{self, RuleRow};
use super::columns::{cell_box, Col, NARROW, WIDE};
use crate::ui::components::hint;
use crate::ui::widgets::data_table;
use crate::ui::ProxyFilterApp;
use gpui_kit::component::v_flex;
use gpui_kit::*;

pub(super) fn render(app: &ProxyFilterApp, rows: &[RuleRow], cx: &Context<ProxyFilterApp>) -> Div {
    // The preview's matched rule id highlights exactly one row ("default" =
    // the fallback row, which has no RuleRow of its own).
    let hit_id = app
        .tester
        .result
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .map(|r| r.rule_id.as_str());
    let hit_default = hit_id == Some("default");
    // Copy everything the rows need, then drop the guard before building the
    // row tree: a queued config writer would deadlock a recursive read here.
    let (total, empty, kind, label) = {
        let cfg = app.core.config.read();
        let (kind, label) =
            rows::describe_action_with_groups(&cfg.default_action, &cfg.proxies, &cfg.proxy_groups);
        (cfg.rules.len(), cfg.rules.is_empty(), kind, label)
    };
    let compact = app.compact;
    let cols: &[Col] = if compact { NARROW } else { WIDE };

    // Unified flush table container shared with Connections so header tint,
    // zebra striping, dividers and 3px rails stay 100% consistent globally.
    let mut table = data_table::table_card(cx);
    if !compact {
        table = table.child(header(cols, cx));
    }
    let mut body = v_flex();
    for (index, row) in rows.iter().enumerate() {
        let hit = hit_id == Some(row.id.as_str());
        body = body.child(row::render(app, row, index, hit, total, compact, cx));
    }
    if !empty && rows.is_empty() {
        body = body.child(div().p_4().child(hint(tr::no_matching_rules(), cx)));
    }
    // Default-action row pinned below the rules, selectable & editable but never removable.
    body = body.child(cells::default_row(
        app,
        cols,
        &kind,
        &label,
        hit_default,
        cx,
    ));
    table.child(body)
}

/// Column header aligned with the rows through the same `columns` list and
/// the same 3px selection-rail spacer.
fn header(cols: &[Col], cx: &App) -> Div {
    let mut line = data_table::table_header(cx);
    for col in cols {
        line = line.child(cell_box(col.kind).child(if (col.header)().is_empty() {
            div()
        } else {
            div().truncate().child((col.header)())
        }));
    }
    line
}
