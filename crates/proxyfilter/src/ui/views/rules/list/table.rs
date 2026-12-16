//! The rules table on `widgets::dense_table`: every rule in evaluation
//! order in one virtual list (no pages), a pen on every row including the
//! pinned fallback row, drag-to-reorder, and a summary footer.
mod cells;

use super::super::filter;
use super::super::nav_state::DEFAULT_RULE_ID;
use super::super::rows::{self, RuleRow};
use super::attach_rule_drag;
use crate::i18n::rules::list as tr;
use crate::ui::widgets::dense_table::{self as dt, Col};
use crate::ui::ProxyFilterApp;
use gpui_kit::component::theme::ActiveTheme;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Which cell a column holds; the wide and narrow layouts pick from these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Field {
    Position,
    Name,
    Apps,
    Hosts,
    Ports,
    Proto,
    Action,
    Hits,
    Edit,
    Enable,
}

const WIDE: [(Field, Col); 10] = [
    (Field::Position, Col::fixed(58.)),
    (Field::Name, Col::grow_by(132., 1.45)),
    (Field::Apps, Col::grow_by(152., 1.65)),
    (Field::Hosts, Col::grow_by(112., 1.25)),
    (Field::Ports, Col::grow_by(56., 0.5)),
    (Field::Proto, Col::fixed(60.)),
    (Field::Action, Col::grow_by(118., 1.3)),
    (Field::Hits, Col::fixed(92.).end()),
    (Field::Edit, Col::fixed(88.).end()),
    (Field::Enable, Col::fixed(50.).end()),
];

const NARROW: [(Field, Col); 6] = [
    (Field::Position, Col::fixed(58.)),
    (Field::Name, Col::grow_by(120., 1.4)),
    (Field::Action, Col::grow_by(110., 1.2)),
    (Field::Hits, Col::fixed(84.).end()),
    (Field::Edit, Col::fixed(88.).end()),
    (Field::Enable, Col::fixed(50.).end()),
];

pub(super) fn columns(compact: bool) -> &'static [(Field, Col)] {
    if compact {
        &NARROW
    } else {
        &WIDE
    }
}

/// The rows the table shows: every rule after the status, protocol and
/// search filters, in evaluation order.
pub(in crate::ui::views::rules) fn visible(app: &ProxyFilterApp, cx: &App) -> Vec<RuleRow> {
    let cfg = app.core.config.read();
    let hits = app.core.rule_engine.hit_snapshot();
    let search = app.rule_screen.search.text(cx);
    let nics = app
        .interfaces
        .as_deref()
        .map(rows::nic_names)
        .unwrap_or_default();
    filter::visible_rows_with_groups(
        &cfg.rules,
        &cfg.proxies,
        &cfg.proxy_groups,
        app.rule_filter,
        app.rule_screen.proto,
        &search,
        &hits,
        &nics,
    )
}

pub(in crate::ui::views::rules) fn render(
    app: &ProxyFilterApp,
    rows: &[RuleRow],
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let cols = columns(app.compact);
    let (total, enabled) = {
        let cfg = app.core.config.read();
        (
            cfg.rules.len(),
            cfg.rules.iter().filter(|r| r.enabled).count(),
        )
    };
    let labels = cols
        .iter()
        .map(|(field, _)| dt::label(header(*field)))
        .collect();
    let widths: Vec<Col> = cols.iter().map(|(_, col)| *col).collect();
    let frame = dt::frame(cx).child(dt::header(&widths, labels, cx));
    let frame = if rows.is_empty() && total > 0 {
        frame.child(dt::empty(
            tr::no_matching_rules(),
            crate::i18n::rules::no_matches_hint(),
            None,
            cx,
        ))
    } else if rows.is_empty() {
        frame.child(dt::empty(
            crate::i18n::rules::empty_hero_title(),
            crate::i18n::rules::empty_hero_subtitle(),
            None,
            cx,
        ))
    } else {
        frame.child(dt::body(
            "rule-rows",
            rows.len(),
            &app.rule_screen.scroll,
            cx,
            move |this, range, _, cx| {
                let rows = visible(this, cx);
                range
                    .filter_map(|ix| rows.get(ix))
                    .map(|row| row_el(this, row, total, cx).into_any_element())
                    .collect()
            },
        ))
    };
    let search = app.rule_screen.search.text(cx);
    let reorder_ok = filter::reorder_enabled(app.rule_filter, app.rule_screen.proto, &search)
        && app.rule.is_none();
    frame
        .child(cells::default_row(
            app,
            cols,
            hit_id(app) == Some("default"),
            cx,
        ))
        .child(dt::footer(
            tr::enabled_of_total(enabled, total),
            if reorder_ok && total > 1 {
                crate::i18n::rules::drag_order_hint()
            } else {
                tr::order_hint()
            },
            cx,
        ))
}

fn header(field: Field) -> &'static str {
    match field {
        Field::Position => "#",
        Field::Name => tr::name(),
        Field::Apps => tr::applications(),
        Field::Hosts => tr::target_host(),
        Field::Ports => tr::port(),
        Field::Proto => tr::protocol(),
        Field::Action => tr::action(),
        Field::Hits => tr::hits(),
        Field::Edit => "",
        Field::Enable => tr::col_enabled(),
    }
}

/// The preview's matched rule ("default" = the fallback row).
fn hit_id(app: &ProxyFilterApp) -> Option<&str> {
    app.tester
        .result
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .map(|r| r.rule_id.as_str())
}

fn row_el(
    app: &ProxyFilterApp,
    row: &RuleRow,
    total: usize,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let selected = app.rule_screen.selected.as_deref() == Some(row.id.as_str());
    let hit = hit_id(app) == Some(row.id.as_str());
    let search = app.rule_screen.search.text(cx);
    let reorder_ok = filter::reorder_enabled(app.rule_filter, app.rule_screen.proto, &search);
    let can_drag = reorder_ok && app.rule.is_none();
    let id = row.id.clone();
    let success = cx.theme().success;
    let el = dt::row(
        SharedString::from(format!("rule-row-{}", row.id)),
        selected,
        !row.enabled,
        cx,
    )
    .cursor_pointer()
    .when(hit && !selected, |r| r.bg(success.opacity(0.12)))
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
    );
    let mut el = attach_rule_drag(el, row, can_drag, cx);
    let state = cells::Ctx {
        hit,
        can_drag,
        reorder_ok,
        draft: app.rule.is_some(),
        total,
    };
    for (field, col) in columns(app.compact) {
        el = el.child(dt::cell(*col).child(cells::cell(row, *field, state, cx)));
    }
    el
}

/// Whether the fallback row is the selected one.
pub(super) fn default_selected(app: &ProxyFilterApp) -> bool {
    app.rule_screen.selected.as_deref() == Some(DEFAULT_RULE_ID)
}
