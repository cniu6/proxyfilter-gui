//! The rules list: one dense, virtual table (`table.rs`) plus the shared
//! drag grip, drag payload, enable switch and the editor's side panel.
use crate::i18n::rules::list as tr;
mod table;

pub(super) use table::{item_index_of, render, visible, KEY};

use super::{model, rows::RuleRow};
use crate::ui::widgets::{columns::Shown, dense_table as dt, reorder};
use crate::ui::{
    components::{card, hint},
    tokens::{self, ROW_RADIUS},
    ProxyFilterApp,
};
use gpui_kit::component::{h_flex, switch::Switch, theme::ActiveTheme, v_flex, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

pub(super) use crate::ui::widgets::reorder::grip as drag_grip;

#[derive(Clone)]
pub(super) struct DragRule {
    pub id: String,
    pub row: RuleRow,
    /// Whether the grabbed row is one of several selected ones, which all move.
    pub picked: bool,
    pub cols: Vec<(table::Field, Shown)>,
    pub width: Pixels,
}

struct DraggedRuleView {
    /// Every row that moves, in evaluation order.
    rows: Vec<RuleRow>,
    cols: Vec<(table::Field, Shown)>,
    width: Pixels,
}

impl Render for DraggedRuleView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let inner_width = if self.width > px(160.) {
            self.width
        } else {
            px(860.)
        };
        let mut list = v_flex();
        for row in self.rows.iter().take(reorder::PREVIEW_ROWS) {
            let mut inner = h_flex()
                .w(inner_width)
                .h(tokens::TABLE_ROW_H)
                .items_center()
                .text_size(tokens::TABLE_TEXT)
                .text_color(if row.enabled {
                    theme.foreground
                } else {
                    theme.muted_foreground
                })
                .child(dt::rail(true, theme.primary));
            for (field, shown) in &self.cols {
                inner =
                    inner.child(dt::cell(shown.col).child(table::preview_cell(row, *field, cx)));
            }
            list = list.child(inner);
        }
        // The preview is as wide as the table, so it hangs below the pointer:
        // the drop line on the hovered row's bottom edge stays in view.
        div().pt(tokens::TABLE_ROW_H * 1.5).child(
            reorder::preview_frame(cx)
                .child(list.children(reorder::preview_rest(self.rows.len(), cx))),
        )
    }
}

/// The rows a drag of `grabbed` carries: the whole selection when the grabbed
/// row is one of several selected, as `reorder_rule_to` moves them.
fn carried(app: &ProxyFilterApp, grabbed: &DragRule, cx: &App) -> Vec<RuleRow> {
    if !grabbed.picked {
        return vec![grabbed.row.clone()];
    }
    visible(app, cx)
        .into_iter()
        .filter(|row| !row.is_default && app.rule_batch.is_selected(&row.id))
        .collect()
}

/// Attach intuitive drag-and-drop priority reordering to any rule row when unfiltered.
pub(super) fn attach_rule_drag(
    el: Stateful<Div>,
    row: &RuleRow,
    reorder_ok: bool,
    cols: Vec<(table::Field, Shown)>,
    width: Pixels,
    app: &ProxyFilterApp,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    if !reorder_ok {
        return el;
    }
    let picked = app.rule_batch.len() > 1 && app.rule_batch.is_selected(&row.id);
    let fallback_last = row.is_default && row.position == app.core.config.read().rules.len() + 1;
    let payload = DragRule {
        id: row.id.clone(),
        row: row.clone(),
        picked,
        cols,
        width,
    };
    let drop_target_id = row.id.clone();
    let top_target_id = row.id.clone();
    let line_id = row.id.clone();
    let target_position = row.position;
    let handle = cx.entity();
    let el = el
        .on_drag(payload, move |drag, _, _, cx| {
            let rows = carried(handle.read(cx), drag, cx);
            cx.new(|_| DraggedRuleView {
                rows,
                cols: drag.cols.clone(),
                width: drag.width,
            })
        })
        .drag_over::<DragRule>(move |style, dragged, _, cx| {
            // Dropping a selection onto one of its own rows moves nothing.
            if dragged.picked && picked {
                return style;
            }
            reorder::drop_style(style, dragged.row.position, target_position, cx)
        })
        .on_drop::<DragRule>(cx.listener(move |this, dragged: &DragRule, window, cx| {
            this.reorder_rule_to(&dragged.id, &drop_target_id, false, window, cx);
        }));
    reorder::drop_zones::<DragRule>(
        el,
        target_position == 1,
        move |dragged| {
            if dragged.id == line_id || (dragged.picked && picked) {
                None
            } else if dragged.picked && fallback_last {
                // A selection never goes below a trailing fallback.
                Some(reorder::Line::Above)
            } else {
                Some(reorder::Line::Below)
            }
        },
        cx.listener(move |this, dragged: &DragRule, window, cx| {
            this.reorder_rule_to(&dragged.id, &top_target_id, true, window, cx);
        }),
    )
}

/// Read-only saved-rules panel shown beside the editor on wide windows.
pub(super) fn context(
    app: &ProxyFilterApp,
    page: &model::Page,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let selected = app
        .rule
        .as_ref()
        .and_then(|draft| app.saved_original(draft));
    let editing_default = app.rule.as_ref().is_some_and(|draft| draft.is_default);
    // Unified evaluation order places Default at its true rank alongside user rules.
    let (entries, nodes, groups, chains, default_action, default_enabled) = {
        let cfg = app.core.config.read();
        let order =
            proxyfilter_core::evaluation_order_with_default(&cfg.rules, cfg.default_rule_priority);
        let filtered_ids: std::collections::HashSet<&str> =
            page.rules.iter().map(|r| r.id.as_str()).collect();
        let mut items: Vec<(usize, Option<proxyfilter_core::RoutingRule>)> = Vec::new();
        for (pos, entry) in order.into_iter().enumerate() {
            match entry {
                proxyfilter_core::OrderEntry::Rule(i) => {
                    if let Some(r) = cfg.rules.get(i) {
                        if filtered_ids.contains(r.id.as_str()) {
                            items.push((pos + 1, Some(r.clone())));
                        }
                    }
                }
                proxyfilter_core::OrderEntry::Default => {
                    items.push((pos + 1, None));
                }
            }
        }
        (
            items,
            cfg.proxies.clone(),
            cfg.proxy_groups.clone(),
            cfg.proxy_chains.clone(),
            cfg.default_action.clone(),
            cfg.default_rule_enabled,
        )
    };
    let default_action_text = model::action_with_groups(&default_action, &nodes, &groups, &chains);
    let shown_total = entries.len();
    card(cx)
        .gap_1()
        .child(
            div()
                .font_semibold()
                .child(crate::i18n::rules::saved_rules()),
        )
        .child(
            hint(
                page.summary_with_total(app.rule_filter, selected, shown_total),
                cx,
            )
            .mb_1(),
        )
        .children(entries.into_iter().map(|(pos, maybe_rule)| {
            if let Some(rule) = maybe_rule {
                let active = selected == Some(rule.id.as_str());
                let action = model::action_with_groups(&rule.action, &nodes, &groups, &chains);
                let id = rule.id.clone();
                side_row(SharedString::from(format!("side-rule-{id}")), id, cx)
                    .when(!rule.enabled, |row| row.opacity(0.55))
                    .when(active, |row| {
                        row.bg(cx.theme().primary.opacity(0.12))
                            .text_color(cx.theme().foreground)
                    })
                    .child(
                        div()
                            .w(px(26.))
                            .flex_shrink_0()
                            .text_size(tokens::CAPTION)
                            .text_color(cx.theme().muted_foreground)
                            .child(pos.to_string()),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(rule.name))
                    .child(
                        div()
                            .max_w(px(120.))
                            .flex_shrink_0()
                            .truncate()
                            .text_size(tokens::CAPTION)
                            .text_color(cx.theme().muted_foreground)
                            .child(if rule.enabled {
                                action
                            } else {
                                tr::disabled().to_string()
                            }),
                    )
            } else {
                let id = proxyfilter_core::DEFAULT_RULE_ID.to_owned();
                side_row("side-rule-default".into(), id, cx)
                    .bg(if editing_default {
                        cx.theme().primary.opacity(0.12)
                    } else {
                        cx.theme().muted.opacity(0.28)
                    })
                    .when(!default_enabled, |row| row.opacity(0.55))
                    .child(
                        div()
                            .w(px(26.))
                            .flex_shrink_0()
                            .text_size(tokens::CAPTION)
                            .text_color(cx.theme().muted_foreground)
                            .child(pos.to_string()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_medium()
                            .truncate()
                            .child(format!("{} · {}", tr::default(), tr::default_rule_title())),
                    )
                    .child(
                        div()
                            .max_w(px(120.))
                            .flex_shrink_0()
                            .truncate()
                            .text_size(tokens::CAPTION)
                            .text_color(cx.theme().muted_foreground)
                            .child(if default_enabled {
                                default_action_text.clone()
                            } else {
                                tr::disabled().to_string()
                            }),
                    )
            }
        }))
}

/// One row of the saved list beside the editor; clicking it opens that rule.
fn side_row(element: SharedString, id: String, cx: &Context<ProxyFilterApp>) -> Stateful<Div> {
    let hover = cx.theme().primary.opacity(0.07);
    h_flex()
        .id(element)
        .role(Role::Button)
        .tab_index(0)
        .h(tokens::TABLE_ROW_H)
        .flex_shrink_0()
        .rounded(ROW_RADIUS)
        .px_2()
        .gap_2()
        .items_center()
        .text_size(tokens::TABLE_TEXT)
        .cursor_pointer()
        .hover(move |row| row.bg(hover))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.open_beside_editor(&id, window, cx);
        }))
}

/// Presses on a control must not reach a row's mouse-down select handler.
/// The wrapper is the control's ancestor, so its handler runs first during
/// bubble dispatch and `stop_propagation` shields the row.
pub(super) use crate::ui::widgets::reorder::shield as shielded;

/// Enable switch for the dense table rows; wrapped by the caller in
/// `shielded` so toggling never selects the row.
pub(super) fn enable_control_small(row: &RuleRow, cx: &Context<ProxyFilterApp>) -> Div {
    enable_switch(row, true, cx)
}

fn enable_switch(row: &RuleRow, small: bool, cx: &Context<ProxyFilterApp>) -> Div {
    let id = row.id.clone();
    let is_default = row.is_default;
    let toggle = Switch::new(format!("rule-enabled-{id}"))
        .checked(row.enabled)
        .accessibility_label(crate::i18n::rules::enable_rule(&row.name))
        .when(small, |s| s.xsmall())
        .on_change(cx.listener(move |this, value, window, cx| {
            if this.rule.is_some() {
                return;
            }
            let rid = id.clone();
            let enabled = *value;
            this.change_config(
                crate::i18n::rules::updated(),
                window,
                cx,
                move |cfg| {
                    if is_default {
                        cfg.default_rule_enabled = enabled;
                    } else if let Some(target) = cfg.rules.iter_mut().find(|r| r.id == rid) {
                        target.enabled = enabled;
                    }
                },
                |_, _, _| {},
            );
            cx.notify();
        }));
    shielded(toggle)
}

/// Small proportional bar beside the hit count; the busiest rule fills it.
pub(super) fn hit_bar(ratio: f32, cx: &App) -> Div {
    h_flex()
        .h(px(4.))
        .w_full()
        .rounded_full()
        .bg(cx.theme().border)
        // Clip the fill: `relative` sizes against the track, and rounding can
        // push a 1.0 fill a fraction past it.
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(gpui_kit::relative(ratio.clamp(0.0, 1.0)))
                .rounded_full()
                .bg(cx.theme().link),
        )
}
