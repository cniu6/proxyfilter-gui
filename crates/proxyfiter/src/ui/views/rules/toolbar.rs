//! List toolbar: row actions + reorder on the first line, search and the
//! status/protocol chips on the second, count range and paging on the third.
//! Button availability comes from `nav_state::disabled_reason`, shared with
//! the in-row arrows so both always agree.
mod filters;
pub(super) mod template;

use super::nav_state::{self, ActionState, RowAction};
use super::rows::RuleRow;
use super::{actions, filter, processes};
use crate::i18n::rules as rules_tr;
use crate::i18n::rules::{actions as a_tr, list as tr};
use crate::ui::{
    components::{card, hint},
    controls::pager_sized,
    ProxyFiterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, Disableable, IconName, Sizable,
};
use gpui_kit::*;
use proxyfiter_core::{Move, RuleAction};

pub(super) fn render(
    app: &ProxyFiterApp,
    all: &[RuleRow],
    page_index: usize,
    cx: &Context<ProxyFiterApp>,
) -> Div {
    let draft = app.rule.is_some();
    let screen = &app.rule_screen;
    let search = screen.search.text(cx);
    let total = all.len();
    let selected = all
        .iter()
        .find(|r| screen.selected.as_deref() == Some(r.id.as_str()));
    let state = ActionState::for_selection(
        app,
        selected.map(|r| r.position.saturating_sub(1)),
        app.core.config.read().rules.len(),
        &search,
    );
    let sel_id = selected.map(|r| r.id.clone());

    // ---- Row 1: page actions left, preview + process read right. ----
    let add = if draft {
        Button::new("resume-rule")
            .small()
            .primary()
            .label(rules_tr::resume())
            .on_click(cx.listener(|this, _, _, cx| {
                this.show_rule_editor(true);
                cx.notify();
            }))
    } else {
        Button::new("new-rule")
            .small()
            .primary()
            .icon(IconName::Plus)
            .label(rules_tr::add_rule())
            .on_click(cx.listener(|this, _, w, cx| {
                this.begin_rule(None, String::new(), RuleAction::Block, w, cx)
            }))
    };
    // Clone/edit/remove share one availability decision with the row arrows.
    let mut row_actions = h_flex().items_center().gap_1().child(add);
    for (label, action) in [
        (a_tr::clone(), RowAction::Clone),
        (a_tr::edit(), RowAction::Edit),
        (a_tr::remove(), RowAction::Remove),
    ] {
        let reason = nav_state::disabled_reason(&state, action);
        row_actions = match (&sel_id, reason) {
            (Some(id), None) => {
                let button = match action {
                    RowAction::Clone => actions::clone_rule_button(id, "tb", cx),
                    RowAction::Edit => actions::edit_rule_button(id, "tb", cx),
                    _ => actions::remove_rule_button(id, "tb", cx),
                };
                row_actions.child(button)
            }
            _ => row_actions.child(actions::disabled_rule_button(
                label,
                "tb",
                reason.unwrap_or(tr::select_rule()),
            )),
        };
    }
    let reorder = [
        (
            "top",
            crate::i18n::rules::editor::top(),
            RowAction::Top,
            Move::Top,
            rules_tr::move_top(),
        ),
        ("up", tr::up(), RowAction::Up, Move::Up, tr::up_one()),
        (
            "down",
            tr::down(),
            RowAction::Down,
            Move::Down,
            tr::down_one(),
        ),
        (
            "bottom",
            crate::i18n::rules::editor::bottom(),
            RowAction::Bottom,
            Move::Bottom,
            rules_tr::move_bottom(),
        ),
    ]
    .into_iter()
    .fold(
        h_flex().items_center().gap_1(),
        |row, (key, label, action, how, tip)| {
            let reason = nav_state::disabled_reason(&state, action);
            let rid = sel_id.clone().unwrap_or_default();
            row.child(
                Button::new(format!("reorder-{key}"))
                    .small()
                    .outline()
                    .label(label)
                    .disabled(reason.is_some())
                    .tooltip(reason.unwrap_or(tip))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.reorder_rule(&rid, how, window, cx);
                    })),
            )
        },
    );
    let preview = Button::new("toggle-rule-preview")
        .small()
        .outline()
        .label(if screen.preview {
            rules_tr::hide_preview()
        } else {
            rules_tr::show_preview()
        })
        .on_click(cx.listener(|this, _, _, cx| {
            this.rule_screen.preview = !this.rule_screen.preview;
            this.confirm = None;
            cx.notify();
        }));
    let first_line = h_flex()
        .items_center()
        .justify_between()
        .gap_2()
        .flex_wrap()
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(row_actions)
                .child(reorder),
        )
        .child(
            h_flex()
                .items_center()
                .gap_1()
                .child(template::menu(app, cx))
                .child(preview)
                .child(processes::read_button_for(
                    app,
                    super::proc_modal::ProcModalTarget::QuickCreate,
                    cx,
                )),
        );

    // ---- Row 3: visible range + pager. ----
    let page_size = filter::page_size(app.rule_screen.style);
    let first = if total == 0 {
        0
    } else {
        page_index * page_size + 1
    };
    let last = (page_index * page_size + page_size).min(total);
    let third_line = h_flex()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(hint(rules_tr::rule_count_range(first, last), cx))
        .child(pager_sized(
            "rules",
            total,
            page_index,
            page_size,
            |app, index| {
                app.rule_page = index;
                app.confirm = None;
                app.rule_screen.selected = None;
            },
            cx,
        ));

    let mut panel = card(cx)
        .gap_2()
        .child(first_line)
        .child(filters::row(app, cx))
        .child(third_line);
    if let Some(strip) = actions::delete_confirm_strip(app, cx) {
        panel = panel.child(strip);
    }
    panel
}
