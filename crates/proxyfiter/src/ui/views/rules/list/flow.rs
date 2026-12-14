//! Flow style: rules as numbered nodes on a 2px rail, each feeding a card
//! that spells out its condition in one sentence and its action as pills.
//! A dashed endpoint card catches whatever no rule matched, and the last
//! preview result dims the evaluated-and-missed prefix of the rail.
use crate::i18n::rules::list as tr;
mod card;
mod item;
mod model;

use super::super::filter;
use super::super::nav_state::ActionState;
use super::super::rows::{self, RuleRow};
use crate::ui::components::{card as ui_card, hint};
use crate::ui::ProxyFiterApp;
use gpui_kit::component::v_flex;
use gpui_kit::*;
use proxyfiter_core::evaluation_order;

pub(super) fn render(app: &ProxyFiterApp, rows: &[RuleRow], cx: &Context<ProxyFiterApp>) -> Div {
    let hit_id = app
        .tester
        .result
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .map(|r| r.rule_id.clone());
    // Copy everything the render needs — hit position, totals and the
    // default action — then drop the config guard before building nodes.
    let (hit_pos, hit_default, total, empty, def_kind, def_label) = {
        let cfg = app.core.config.read();
        let order = evaluation_order(&cfg.rules);
        let (hit_pos, hit_default) = match hit_id.as_deref() {
            Some("default") => (None, true),
            Some(id) => (
                order
                    .iter()
                    .position(|&i| cfg.rules[i].id == id)
                    .map(|pos| pos + 1),
                false,
            ),
            None => (None, false),
        };
        let (kind, label) = rows::describe_action(&cfg.default_action, &cfg.proxies);
        (
            hit_pos,
            hit_default,
            cfg.rules.len(),
            cfg.rules.is_empty(),
            kind,
            label,
        )
    };
    let has_hit = hit_pos.is_some() || hit_default;
    let positions: Vec<usize> = rows.iter().map(|row| row.position).collect();
    let marks = model::node_marks(&positions, hit_pos, hit_default);
    let search = app.rule_screen.search.text(cx);
    let reorder_ok = filter::reorder_enabled(app.rule_filter, app.rule_screen.proto, &search);
    let draft = app.rule.is_some();
    let compact = app.compact;

    let mut body = v_flex();
    for (index, row) in rows.iter().enumerate() {
        // In-node arrows act on this row directly: it always counts as
        // "selected", exactly like the other list styles.
        let state = ActionState {
            selected: true,
            draft,
            reorder_ok,
            first: row.position <= 1,
            last: row.position >= total,
        };
        let selected = app.rule_screen.selected.as_deref() == Some(row.id.as_str());
        body = body.child(item::item(row, marks[index], state, selected, compact, cx));
        if index + 1 < rows.len() {
            body = body.child(item::connector(marks[index], has_hit, compact, cx));
        }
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
    } else if let Some(&last) = marks.last() {
        body = body.child(item::connector(last, has_hit, compact, cx));
    }
    body = body.child(item::endpoint(
        &def_kind,
        &def_label,
        hit_default,
        compact,
        cx,
    ));
    ui_card(cx).child(body)
}
