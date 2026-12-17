//! The rules table on `widgets::dense_table`: every rule in evaluation
//! order in one virtual list (no pages), a pen on every row including the
//! pinned fallback row, drag-to-reorder, and a summary footer.
mod cells;

pub(super) use cells::preview_cell;

use super::super::actions::open_default_editor;
use super::super::filter;
use super::super::rows::{self, RuleRow};
use super::attach_rule_drag;
use crate::i18n::rules::list as tr;
use crate::ui::widgets::dense_table::{self as dt, Col};
use crate::ui::ProxyFilterApp;
use gpui_kit::base::ElementExt;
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
    (Field::Name, Col::grow_by(186., 2.2)),
    (Field::Apps, Col::grow_by(126., 1.3)),
    (Field::Hosts, Col::grow_by(98., 1.05)),
    (Field::Ports, Col::grow_by(48., 0.45)),
    (Field::Proto, Col::fixed(68.)),
    (Field::Action, Col::grow_by(108., 1.15)),
    (Field::Hits, Col::fixed(78.).end()),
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

/// The rows the table shows: every user rule plus the built-in Default rule
/// at its actual evaluation position, after status/protocol/search filtering.
pub(in crate::ui::views::rules) fn visible(app: &ProxyFilterApp, cx: &App) -> Vec<RuleRow> {
    let cfg = app.core.config.read();
    let hits = app.core.rule_engine.hit_snapshot();
    let default_hits = app.core.rule_engine.default_hit_count();
    let search = app.rule_screen.search.text(cx);
    let nics = app
        .interfaces
        .as_deref()
        .map(rows::nic_names)
        .unwrap_or_default();
    filter::visible_rows_with_default(
        &cfg,
        app.rule_filter,
        app.rule_screen.proto,
        &search,
        &hits,
        default_hits,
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
            cfg.rules.len() + 1,
            cfg.rules.iter().filter(|r| r.enabled).count() + usize::from(cfg.default_rule_enabled),
        )
    };
    let labels = cols
        .iter()
        .map(|(field, _)| dt::label(header(*field)))
        .collect();
    let widths: Vec<Col> = cols.iter().map(|(_, col)| *col).collect();
    let table_width = app.rule_screen.table_width.clone();
    let frame = dt::frame(cx).min_h(px(160.)).child(
        dt::header(&widths, labels, cx)
            .on_prepaint(move |bounds, _, _| table_width.set(bounds.size.width)),
    );
    let frame = if rows.is_empty() {
        frame.child(dt::empty(
            tr::no_matching_rules(),
            crate::i18n::rules::no_matches_hint(),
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
    frame.child(dt::footer(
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
    let selected = app.rule_batch.is_selected(&row.id)
        || app.rule_screen.selected.as_deref() == Some(row.id.as_str());
    let hit = if row.is_default {
        hit_id(app) == Some("default")
    } else {
        hit_id(app) == Some(row.id.as_str())
    };
    let search = app.rule_screen.search.text(cx);
    let reorder_ok = filter::reorder_enabled(app.rule_filter, app.rule_screen.proto, &search);
    let can_drag = reorder_ok && app.rule.is_none();
    let id = row.id.clone();
    let is_default = row.is_default;
    let theme = cx.theme();
    let success = theme.success;
    let default_tint = theme.muted.opacity(0.22);
    let click_id = id.clone();
    let el = dt::row(
        SharedString::from(format!("rule-row-{}", row.id)),
        selected,
        !row.enabled,
        cx,
    )
    .tab_index(0)
    .role(if is_default {
        Role::Button
    } else {
        Role::CheckBox
    })
    .when(!is_default, |el| {
        el.aria_toggled(if app.rule_batch.is_selected(&row.id) {
            Toggled::True
        } else {
            Toggled::False
        })
    })
    .focus_visible(|style| style.border_1().border_color(cx.theme().primary))
    .aria_label(format!(
        "{} · {} · {}",
        row.position, row.name, row.action.label
    ))
    .aria_description(tr::count_times(row.hit_count))
    .aria_selected(selected)
    .cursor_pointer()
    .when(is_default && !selected && !hit, |r| r.bg(default_tint))
    .when(hit && !selected, |r| r.bg(success.opacity(0.12)))
    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
        if this.rule.is_some() {
            return;
        }
        if event.click_count() == 2 {
            if is_default {
                open_default_editor(this, window, cx);
            } else {
                let rule = this
                    .core
                    .config
                    .read()
                    .rules
                    .iter()
                    .find(|r| r.id == click_id)
                    .cloned();
                if let Some(rule) = rule {
                    this.edit_rule(rule, window, cx);
                }
            }
        } else {
            if !is_default {
                let rows = visible(this, cx);
                let ids = super::super::batch_bar::visible_ids(&rows);
                if !ids.contains(&click_id.as_str()) {
                    return;
                }
                let revision = this.rule_revision();
                this.rule_batch
                    .toggle(&click_id, event.modifiers().shift, &ids, revision);
            }
            this.rule_screen.selected = if is_default || this.rule_batch.is_selected(&click_id) {
                Some(click_id.clone())
            } else {
                None
            };
            this.confirm = None;
            cx.notify();
        }
    }));
    let key_id = id.clone();
    let el = el.on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
        let primary_mod =
            event.keystroke.modifiers.secondary(cx) || event.keystroke.modifiers.control;
        let intent = super::super::batch::row_key(
            &event.keystroke.key,
            primary_mod,
            event.keystroke.modifiers.shift,
        );
        if intent != super::super::batch::RowKey::None {
            this.rule_row_key(&key_id, intent, window, cx);
            cx.stop_propagation();
            window.prevent_default();
        }
    }));
    let width = app.rule_screen.table_width.get();
    let mut el = attach_rule_drag(el, row, can_drag, app.compact, width, cx);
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
