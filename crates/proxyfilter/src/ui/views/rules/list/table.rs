//! The rules table on `widgets::dense_table`: every rule in evaluation
//! order in one virtual list (no pages), a pen on every row including the
//! pinned fallback row, drag-to-reorder, and a summary footer.
mod cells;

pub(super) use cells::preview_cell;

use super::super::actions::open_default_editor;
use super::super::rows::{self, ActionKind, RuleRow};
use super::super::{action_popover, batch_popovers, filter};
use super::attach_rule_drag;
use crate::i18n::rules as rules_tr;
use crate::i18n::rules::list as tr;
use crate::ui::widgets::chips::short_term;
use crate::ui::widgets::{
    columns::{self, Column, Head, Natural, Shown, Table},
    control::ControlExt,
    dashed_group::{self, Edge},
    dense_table::{self as dt, Col},
    hold::pointer_watch,
    pill::POSITION_W,
    reorder,
};
use crate::ui::{tokens::TABLE_HEADER_H, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::base::ElementExt;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    theme::ActiveTheme,
    Disableable, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::borrow::Cow;
use std::collections::HashMap;
use std::rc::Rc;

/// Which cell a column holds; the the layout picks from these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui::views::rules) enum Field {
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

/// The table's name in the preferences file.
pub(in crate::ui) const KEY: &str = "rules";

const fn column(key: &'static str, col: Col, drop: u8) -> Column {
    Column { key, col, drop }
}

const COLUMNS: [(Field, Column); 10] = [
    (Field::Position, column("position", Col::fixed(58.), 0)),
    (Field::Name, column("name", Col::grow_by(128., 2.), 0)),
    (Field::Apps, column("apps", Col::grow_by(100., 1.1), 3)),
    // An address chip such as "IP 100.64.0.5" stays readable.
    (Field::Hosts, column("hosts", Col::grow_by(118., 1.3), 2)),
    (Field::Ports, column("ports", Col::grow_by(56., 0.45), 5)),
    (Field::Proto, column("proto", Col::fixed(68.), 6)),
    (Field::Action, column("action", Col::grow_by(156., 1.15), 0)),
    // The usage bar plus a four-digit count.
    (Field::Hits, column("hits", Col::fixed(90.).end(), 4)),
    (Field::Edit, column("edit", Col::fixed(40.).end(), 0)),
    (Field::Enable, column("enable", Col::fixed(50.).end(), 0)),
];

/// The width the columns share: the page without the details panel and the
/// dashed group insets.
fn room(app: &ProxyFilterApp) -> f32 {
    let panel = super::super::details_room(app);
    f32::from(app.content_w - panel - dashed_group::table_inset() * 2.) - columns::FRAME
}

/// The columns there is room for, sized to what `natural` says they show and
/// to the widths the user dragged.
fn columns(app: &ProxyFilterApp, natural: &Natural) -> Vec<(Field, Shown)> {
    columns::fit(
        KEY,
        &COLUMNS.map(|(_, c)| c),
        &app.desk.tables,
        room(app),
        natural,
    )
    .into_iter()
    .filter_map(|shown| {
        let (field, _) = COLUMNS.iter().find(|(_, c)| c.key == shown.key)?;
        Some((*field, shown))
    })
    .collect()
}

/// What the columns need to show `rows` whole.
fn natural(rows: &[RuleRow], cx: &App) -> Natural {
    let mut natural = Natural::new();
    let titles = COLUMNS.iter().map(|(field, c)| (c.key, header(*field)));
    columns::titles(&mut natural, cx, titles);
    // A tag or a note beside the name takes room of its own.
    columns::content(
        &mut natural,
        cx,
        "name",
        rows.iter().map(|r| {
            let mut text = r.name.clone();
            for tag in r.tags.iter().take(2) {
                text.push_str(tag);
                text.push_str("    ");
            }
            Cow::Owned(text)
        }),
        44.,
    );
    // The first chip, its frame and icon, and the "+N" badge after it.
    let app_words = |term: &String| match short_term(term) {
        (name, Some(folder)) => format!("{name}  {folder}"),
        (name, None) => name.to_owned(),
    };
    let chip = |first: Option<&str>, count: usize| {
        let more = if count > 1 { "  +999" } else { "" };
        Cow::Owned(format!("{}{more}", first.unwrap_or_default()))
    };
    columns::content(
        &mut natural,
        cx,
        "apps",
        rows.iter().map(|r| {
            let first = r.apps.first().map(app_words);
            chip(first.as_deref(), r.apps.len())
        }),
        36.,
    );
    columns::content(
        &mut natural,
        cx,
        "hosts",
        rows.iter()
            .map(|r| chip(r.hosts.first().map(|h| h.text.as_str()), r.hosts.len())),
        80.,
    );
    columns::content(
        &mut natural,
        cx,
        "ports",
        rows.iter().map(|r| Cow::Owned(r.ports.join("; "))),
        0.,
    );
    columns::content(
        &mut natural,
        cx,
        "action",
        rows.iter().map(|r| Cow::Owned(cells::action_text(r))),
        68.,
    );
    natural
}

/// The rows the table shows: every user rule plus the built-in Default rule
/// at its actual evaluation position, after status/protocol/search filtering.
pub(in crate::ui::views::rules) fn visible(app: &ProxyFilterApp, cx: &App) -> Vec<RuleRow> {
    let cfg = app.core.config.read();
    let live_hits;
    let (hits, default_hits) = match app.rules_frozen_hits.as_ref() {
        Some((hits, default_hits)) => (hits, *default_hits),
        None => {
            live_hits = app.core.rule_engine.hit_snapshot();
            (&live_hits, app.core.rule_engine.default_hit_count())
        }
    };
    let search = app.rule_screen.search.text(cx);
    let nics = app
        .interfaces
        .as_deref()
        .map(rows::all_nic_names)
        .unwrap_or_default();
    filter::visible_rows_with_extra(
        &cfg,
        app.rule_filter,
        app.rule_group_filter.as_deref(),
        filter::ExtraFilters {
            target: app.rule_screen.target_filter.as_deref(),
            tag: app.rule_screen.tag_filter.as_deref(),
        },
        app.rule_screen.proto,
        &search,
        hits,
        default_hits,
        &nics,
    )
}

#[derive(Clone)]
struct GroupHeaderInfo {
    name: String,
    member_ids: Vec<String>,
    all_group_ids: Vec<String>,
    after_id: String,
    all_enabled: bool,
    common_action: Option<(ActionKind, String)>,
}

#[derive(Clone)]
enum ListItem {
    GroupHeader(GroupHeaderInfo),
    Rule { row: Box<RuleRow>, edge: Edge },
}

/// Group contiguous rules that share the same `group` name into dashed boxes
/// without ever altering evaluation order. Each header also tracks every
/// visible member of its group so split groups select and batch-edit cleanly.
fn group_entries(rows: Vec<RuleRow>) -> Vec<ListItem> {
    let mut group_ids: HashMap<String, Vec<String>> = HashMap::new();
    let mut group_enabled: HashMap<String, bool> = HashMap::new();
    let mut group_action: HashMap<String, Option<(ActionKind, String)>> = HashMap::new();
    for row in &rows {
        if let Some(name) = &row.group {
            group_ids
                .entry(name.clone())
                .or_default()
                .push(row.id.clone());
            *group_enabled.entry(name.clone()).or_insert(true) &= row.enabled;
            let sig = (row.action.kind, row.action.label.clone());
            group_action
                .entry(name.clone())
                .and_modify(|slot| {
                    if slot.as_ref() != Some(&sig) {
                        *slot = None;
                    }
                })
                .or_insert(Some(sig));
        }
    }
    let mut out = Vec::with_capacity(rows.len());
    let mut i = 0;
    while i < rows.len() {
        if let Some(group_name) = rows[i].group.clone() {
            let start = i;
            while i < rows.len() && rows[i].group.as_deref() == Some(group_name.as_str()) {
                i += 1;
            }
            let member_ids: Vec<String> = rows[start..i].iter().map(|r| r.id.clone()).collect();
            let after_id = member_ids.last().cloned().unwrap_or_default();
            let all_group_ids = group_ids.get(&group_name).cloned().unwrap_or_default();
            let all_enabled = group_enabled.get(&group_name).copied().unwrap_or(false);
            let common_action = group_action.get(&group_name).cloned().flatten();
            out.push(ListItem::GroupHeader(GroupHeaderInfo {
                name: group_name,
                member_ids,
                all_group_ids,
                after_id,
                all_enabled,
                common_action,
            }));
            let run_len = i - start;
            for (offset, row) in rows[start..i].iter().cloned().enumerate() {
                let edge = if offset + 1 == run_len {
                    Edge::Last
                } else {
                    Edge::Middle
                };
                out.push(ListItem::Rule {
                    row: Box::new(row),
                    edge,
                });
            }
        } else {
            out.push(ListItem::Rule {
                row: Box::new(rows[i].clone()),
                edge: Edge::None,
            });
            i += 1;
        }
    }
    out
}

pub(in crate::ui::views::rules) fn item_index_of(rows: Vec<RuleRow>, id: &str) -> Option<usize> {
    group_entries(rows).iter().position(|item| match item {
        ListItem::Rule { row, .. } => row.id == id,
        ListItem::GroupHeader(_) => false,
    })
}

pub(in crate::ui::views::rules) fn render(
    app: &ProxyFilterApp,
    rows: &[RuleRow],
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let natural = natural(rows, cx);
    let cols = columns(app, &natural);
    let needed = columns::span(&widths_of(&cols)) + columns::FRAME;
    let room = room(app) + columns::FRAME;
    let inset = f32::from(dashed_group::table_inset()) * 2.;
    let (total, enabled) = {
        let cfg = app.core.config.read();
        (
            cfg.rules.len() + 1,
            cfg.rules.iter().filter(|r| r.enabled).count() + usize::from(cfg.default_rule_enabled),
        )
    };
    let search = app.rule_screen.search.text(cx);
    let extra = filter::ExtraFilters {
        target: app.rule_screen.target_filter.as_deref(),
        tag: app.rule_screen.tag_filter.as_deref(),
    };
    let filtered = filter::has_active_filter(
        app.rule_filter,
        app.rule_group_filter.as_deref(),
        extra,
        app.rule_screen.proto,
        &search,
    );
    let reorder_ok = !filtered && !app.rules_locked(cx);
    let heads = cols
        .iter()
        .map(|(field, _)| Head {
            // "#" stands over the number, not over the grip before it.
            over: (*field == Field::Position).then(|| {
                let lead = if reorder_ok {
                    reorder::GRIP_SPAN
                } else {
                    px(0.)
                };
                (lead, POSITION_W)
            }),
            ..Head::new(header(*field))
        })
        .collect();
    let widths = widths_of(&cols);
    let all = COLUMNS.map(|(field, c)| (c, header(field).into())).into();
    let layout = Table::new(KEY, all, &app.desk.tables);
    let table_width = app.rule_screen.table_width.clone();
    let items = group_entries(rows.to_vec());
    let header_el = div().px(dashed_group::table_inset()).child(
        columns::band(&layout, &widths, heads, TABLE_HEADER_H, &natural, app, cx)
            .on_prepaint(move |bounds, _, _| table_width.set(bounds.size.width)),
    );
    let frame = dt::frame(cx).min_h(px(160.));
    let across = app.desk.across(KEY);
    let frame = if items.is_empty() {
        frame.child(dt::sideways(
            "rules-across",
            (needed + inset, room + inset),
            &across,
            None,
            TABLE_HEADER_H,
            header_el,
            dt::empty(
                tr::no_matching_rules(),
                crate::i18n::rules::no_matches_hint(),
                None,
                cx,
            ),
        ))
    } else {
        let count = items.len();
        let cols = Rc::new(cols);
        let rows = dt::rows(
            "rule-rows",
            count,
            &app.rule_screen.scroll,
            cx,
            move |this, range, _, cx| {
                let items = group_entries(visible(this, cx));
                range
                    .filter_map(|ix| items.get(ix).map(|item| (ix, item)))
                    .map(|(ix, item)| match item {
                        ListItem::GroupHeader(info) => {
                            group_header_el(this, ix, info, cx).into_any_element()
                        }
                        ListItem::Rule { row, edge } => {
                            let inner = row_el(this, row, &cols, cx);
                            dashed_group::wrap(*edge, cx.theme().primary, inner).into_any_element()
                        }
                    })
                    .collect()
            },
        );
        frame.child(dt::sideways(
            "rules-across",
            (needed + inset, room + inset),
            &across,
            Some(&app.rule_screen.scroll),
            TABLE_HEADER_H,
            header_el,
            rows,
        ))
    };
    let footer_left = if filtered {
        format!(
            "{} · {}",
            tr::filtered_of_total(rows.len(), total),
            tr::enabled_of_total(enabled, total)
        )
    } else {
        tr::enabled_of_total(enabled, total)
    };
    let weak = cx.weak_entity();
    let watch = pointer_watch(app.rules_hovered, move |inside, cx| {
        let _ = weak.update(cx, |this, cx| {
            this.hover_rules(inside);
            cx.notify();
        });
    });
    frame
        .child(dashed_group::align_footer(dt::footer(
            footer_left,
            if reorder_ok && total > 1 {
                crate::i18n::rules::drag_order_hint()
            } else {
                tr::order_hint()
            },
            cx,
        )))
        .child(watch)
}

fn group_header_el(
    app: &ProxyFilterApp,
    ix: usize,
    info: &GroupHeaderInfo,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let theme = cx.theme();
    let accent = theme.primary;
    let search = app.rule_screen.search.text(cx);
    let reorder_ok = filter::reorder_enabled_with(
        app.rule_filter,
        app.rule_group_filter.as_deref(),
        filter::ExtraFilters {
            target: app.rule_screen.target_filter.as_deref(),
            tag: app.rule_screen.tag_filter.as_deref(),
        },
        app.rule_screen.proto,
        &search,
    ) && !app.rules_locked(cx);
    let all_selected = !info.all_group_ids.is_empty()
        && info
            .all_group_ids
            .iter()
            .all(|id| app.rule_batch.is_selected(id));
    let is_split = info.member_ids.len() < info.all_group_ids.len();
    let is_filtered_to = app.rule_group_filter.as_deref() == Some(info.name.as_str());

    let toggle_select_ids = info.all_group_ids.clone();
    let select_btn = super::shielded(
        Button::new(format!("rule-group-select-{ix}"))
            .dense()
            .when(all_selected, |b| b.primary())
            .when(!all_selected, |b| b.ghost())
            .text_label(if all_selected {
                tr::group_selected()
            } else {
                tr::select_group()
            })
            .disabled(app.rules_locked(cx))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.rule.is_some() {
                    return;
                }
                let revision = this.rule_revision();
                let refs: Vec<&str> = toggle_select_ids.iter().map(String::as_str).collect();
                if all_selected {
                    this.rule_batch.clear_visible(&refs);
                } else {
                    this.rule_batch.select_visible(&refs, revision);
                }
                cx.notify();
            })),
    );

    let (action_kind, action_label) = info.common_action.clone().unwrap_or_else(|| {
        (
            ActionKind::Adaptive,
            rules_tr::group_mixed_action().to_owned(),
        )
    });
    let action_pop = super::shielded(
        action_popover::pill_trigger(
            app,
            format!("rule-group-action-{ix}"),
            action_kind,
            action_label,
            rules_tr::group_action_tooltip(),
            action_popover::PopoverSlot::Group,
            action_popover::PopoverTarget::Group {
                header_ix: ix,
                name: info.name.clone(),
                ids: info.all_group_ids.clone(),
            },
            app.rules_locked(cx),
            cx,
        )
        .max_w(px(160.)),
    );

    let toggle_ids = info.all_group_ids.clone();
    let group_switch = super::shielded(
        Switch::new(format!("rule-group-enabled-{ix}"))
            .checked(info.all_enabled)
            .xsmall()
            .disabled(app.rules_locked(cx))
            .tooltip(rules_tr::group_toggle_all())
            .accessibility_label(format!("{} · {}", info.name, rules_tr::group_toggle_all()))
            .on_change(cx.listener(move |this, val, window, cx| {
                this.group_set_enabled(toggle_ids.clone(), *val, window, cx);
            })),
    );

    let filter_name = info.name.clone();
    let filter_btn = super::shielded(
        dt::icon_action(
            SharedString::from(format!("rule-group-filter-{ix}")),
            AssetIcon::Funnel,
            if is_filtered_to {
                rules_tr::group_filter_clear()
            } else {
                rules_tr::group_filter_only()
            },
        )
        .when(is_filtered_to, |b| b.primary())
        .disabled(app.rules_locked(cx))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.rule_group_filter = if is_filtered_to {
                None
            } else {
                Some(filter_name.clone())
            };
            this.rule_screen.popover = None;
            this.rule_screen.scroll_to_top();
            this.sync_rule_selection(cx);
            cx.notify();
        })),
    );

    let manage_btn = super::shielded(batch_popovers::group_manage_trigger(
        app,
        ix,
        info.name.clone(),
        dt::icon_action(
            SharedString::from(format!("rule-group-manage-{ix}")),
            AssetIcon::SquarePen,
            rules_tr::group_manage_tooltip(),
        )
        .disabled(app.rules_locked(cx)),
        app.rules_locked(cx),
        cx,
    ));

    let mut trailing = h_flex().items_center().gap_1().flex_shrink_0();
    if is_split {
        trailing = trailing.child(dt::muted(
            rules_tr::group_split_hint(info.member_ids.len(), info.all_group_ids.len()),
            cx,
        ));
    }
    trailing = trailing
        .child(action_pop)
        .child(select_btn)
        .child(filter_btn)
        .child(manage_btn)
        .child(group_switch);

    let header_click_ids = info.all_group_ids.clone();
    let drop_group = info.name.clone();
    let drop_after = info.after_id.clone();
    let header = dashed_group::header_row(
        SharedString::from(format!("rule-group-header-{ix}-{}", info.name)),
        AssetIcon::Layers,
        info.name.clone(),
        info.all_group_ids.len(),
        accent,
        Some(trailing.into_any_element()),
        cx,
    )
    .cursor_pointer()
    .when(all_selected, |el| el.bg(accent.opacity(0.18)))
    .on_click(cx.listener(move |this, _, _, cx| {
        if this.rule.is_some() {
            return;
        }
        let revision = this.rule_revision();
        let refs: Vec<&str> = header_click_ids.iter().map(String::as_str).collect();
        if all_selected {
            this.rule_batch.clear_visible(&refs);
        } else {
            this.rule_batch.select_visible(&refs, revision);
        }
        cx.notify();
    }))
    .when(reorder_ok, |el| {
        el.drag_over::<super::DragRule>(move |style, _, _, cx| {
            style
                .border_2()
                .border_color(cx.theme().primary)
                .bg(cx.theme().primary.opacity(0.14))
        })
        .on_drop::<super::DragRule>(cx.listener(
            move |this, dragged: &super::DragRule, window, cx| {
                this.drop_rule_into_group(&dragged.id, &drop_group, &drop_after, window, cx);
            },
        ))
    });
    dashed_group::wrap(Edge::First, accent, header)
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

fn widths_of(cols: &[(Field, Shown)]) -> Vec<Shown> {
    cols.iter().map(|(_, shown)| *shown).collect()
}

fn row_el(
    app: &ProxyFilterApp,
    row: &RuleRow,
    cols: &[(Field, Shown)],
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
    let reorder_ok = filter::reorder_enabled_with(
        app.rule_filter,
        app.rule_group_filter.as_deref(),
        filter::ExtraFilters {
            target: app.rule_screen.target_filter.as_deref(),
            tag: app.rule_screen.tag_filter.as_deref(),
        },
        app.rule_screen.proto,
        &search,
    );
    let can_drag = reorder_ok && !app.rules_locked(cx);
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
            if this.rule_screen.selected.is_some() {
                this.ensure_interfaces_loaded(cx);
            }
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
    let mut el = attach_rule_drag(el, row, can_drag, cols.to_vec(), width, app, cx);
    let state = cells::Ctx {
        hit,
        can_drag,
        draft: app.rules_locked(cx),
    };
    for &(field, shown) in cols {
        el = el.child(dt::cell(shown.col).child(cells::cell(app, row, field, state, cx)));
    }
    el
}

#[cfg(test)]
mod tests {
    use super::{group_entries, rows, Edge, ListItem};
    use proxyfilter_core::{RoutingRule, RuleAction, TransportProtocol};
    use std::collections::HashMap;

    fn sample(id: &str, priority: i32, group: Option<&str>) -> RoutingRule {
        RoutingRule {
            id: id.into(),
            name: id.into(),
            enabled: true,
            priority,
            processes: vec![],
            domains: vec![format!("{id}.example.test")],
            cidrs: vec![],
            ports: vec![],
            protocol: TransportProtocol::Any,
            action: RuleAction::Direct,
            via_nic: None,
            nic_missing_policy: Default::default(),
            udp_action: None,
            udp_egress: None,
            match_any_host: false,
            group: group.map(str::to_owned),
            tags: vec![],
            hit_count: 0,
        }
    }

    #[test]
    fn group_entries_wraps_contiguous_runs_without_reordering() {
        let rules = vec![
            sample("a1", 40, Some("AI")),
            sample("a2", 30, Some("AI")),
            sample("mid", 20, None),
            sample("a3", 10, Some("AI")),
        ];
        let order: Vec<usize> = (0..rules.len()).collect();
        let rows = rows::build_rows(&rules, &order, &[], &HashMap::new(), &HashMap::new());
        let items = group_entries(rows);
        assert_eq!(items.len(), 6);
        assert!(
            matches!(&items[0], ListItem::GroupHeader(info) if info.name == "AI" && info.member_ids == ["a1", "a2"] && info.all_group_ids == ["a1", "a2", "a3"])
        );
        assert!(matches!(&items[1], ListItem::Rule { row, edge: Edge::Middle } if row.id == "a1"));
        assert!(matches!(&items[2], ListItem::Rule { row, edge: Edge::Last } if row.id == "a2"));
        assert!(matches!(&items[3], ListItem::Rule { row, edge: Edge::None } if row.id == "mid"));
        assert!(
            matches!(&items[4], ListItem::GroupHeader(info) if info.name == "AI" && info.member_ids == ["a3"] && info.all_group_ids == ["a1", "a2", "a3"])
        );
        assert!(matches!(&items[5], ListItem::Rule { row, edge: Edge::Last } if row.id == "a3"));
    }

    #[test]
    fn repro_item_index_of_accounts_for_group_headers() {
        let rules = vec![
            sample("a1", 40, Some("AI")),
            sample("a2", 30, Some("AI")),
            sample("mid", 20, None),
            sample("a3", 10, Some("AI")),
        ];
        let order: Vec<usize> = (0..rules.len()).collect();
        let rows = rows::build_rows(&rules, &order, &[], &HashMap::new(), &HashMap::new());
        assert_eq!(super::item_index_of(rows.clone(), "a1"), Some(1));
        assert_eq!(super::item_index_of(rows.clone(), "mid"), Some(3));
        assert_eq!(super::item_index_of(rows.clone(), "a3"), Some(5));
        assert_eq!(super::item_index_of(rows, "missing"), None);
    }
}
