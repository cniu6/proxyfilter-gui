//! List toolbar: add, the selection actions the rows don't carry (clone,
//! remove, top, bottom) and the page tools on the first line; search and the
//! status/protocol/group chips on the second. Editing lives on every row
//! (pen) and reordering uses drag-and-drop grips or Ctrl+Up/Down. Availability
//! comes from `nav_state::disabled_reason`.
mod filters;
pub(super) mod template;

use super::nav_state::{self, ActionState, RowAction, DEFAULT_RULE_ID};
use super::rows::RuleRow;
use super::{actions, processes};
use crate::i18n::rules as rules_tr;
use crate::i18n::rules::{actions as a_tr, list as tr};
use crate::ui::widgets::control::ControlExt;
use crate::ui::{components::card, ProxyFilterApp};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, Disableable, IconName,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{Move, RuleAction};

pub(super) fn render(app: &ProxyFilterApp, all: &[RuleRow], cx: &Context<ProxyFilterApp>) -> Div {
    let draft = app.rule.is_some();
    let screen = &app.rule_screen;
    let search = screen.search.text(cx);
    let is_default_selected = screen.selected.as_deref() == Some(DEFAULT_RULE_ID);
    let selected = all
        .iter()
        .find(|r| screen.selected.as_deref() == Some(r.id.as_str()));
    let state = ActionState::for_selection(
        app,
        selected.map(|r| r.position.saturating_sub(1)),
        app.core.config.read().rules.len() + 1,
        &search,
    );
    let sel_id = selected.map(|r| r.id.clone());

    // ---- Row 1: page actions left, preview + process read right. ----
    let add = if draft {
        Button::new("resume-rule")
            .primary()
            .text_label(rules_tr::resume())
            .on_click(cx.listener(|this, _, _, cx| {
                this.show_rule_editor(true);
                cx.notify();
            }))
    } else {
        Button::new("new-rule")
            .primary()
            .icon(IconName::Plus)
            .text_label(rules_tr::add_rule())
            .on_click(cx.listener(|this, _, w, cx| {
                this.begin_rule(None, String::new(), RuleAction::Direct, w, cx);
            }))
    };
    // Clone/remove share one availability decision with the row arrows.
    let mut row_actions = h_flex().items_center().gap_1().child(add);
    for (label, action) in [
        (a_tr::clone(), RowAction::Clone),
        (a_tr::remove(), RowAction::Remove),
    ] {
        let reason = nav_state::disabled_reason_for(&state, is_default_selected, action);
        row_actions = if reason.is_some() {
            row_actions.child(actions::disabled_rule_button(
                label,
                "tb",
                reason.unwrap_or(tr::select_rule()),
            ))
        } else if let Some(id) = &sel_id {
            let button = match action {
                RowAction::Clone => actions::clone_rule_button(id, "tb", cx),
                _ => actions::remove_rule_button(id, "tb", cx),
            };
            row_actions.child(button)
        } else {
            row_actions.child(actions::disabled_rule_button(
                label,
                "tb",
                tr::select_rule(),
            ))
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
            let reason = nav_state::disabled_reason_for(&state, is_default_selected, action);
            let rid = sel_id.clone().unwrap_or_default();
            row.child(
                Button::new(format!("reorder-{key}"))
                    .text_label(label)
                    .disabled(reason.is_some())
                    .tooltip(reason.unwrap_or(tip))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.reorder_rule(&rid, how, window, cx);
                    })),
            )
        },
    );
    let preview = Button::new("toggle-rule-preview")
        .text_label(if screen.preview {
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
                .child(reorder)
                .when(super::batch_bar::is_idle(app), |row| {
                    row.child(super::batch_bar::select_all_button(all, cx))
                }),
        )
        .child(
            h_flex()
                .items_center()
                .gap_1()
                .flex_wrap()
                .child(
                    Button::new("rules-copy-export")
                        .icon(IconName::Copy)
                        .text_label(crate::i18n::batch_io::copy_export())
                        .on_click(cx.listener(|this, _, _, cx| {
                            crate::ui::views::batch_io::request_copy(
                                this,
                                crate::ui::views::batch_io::BatchIoKind::Rules,
                                cx,
                            );
                        })),
                )
                .child(
                    Button::new("rules-paste-import")
                        .text_label(crate::i18n::batch_io::paste_import())
                        .on_click(cx.listener(|this, _, window, cx| {
                            crate::ui::views::batch_io::open(
                                this,
                                crate::ui::views::batch_io::BatchIoKind::Rules,
                                window,
                                cx,
                            );
                        })),
                )
                .child(template::menu(app, cx))
                .child(preview)
                .child(processes::read_button_for(
                    app,
                    super::proc_modal::ProcModalTarget::QuickCreate,
                    cx,
                )),
        );

    card(cx)
        .flex_shrink_0()
        .gap_2()
        .child(first_line)
        .child(filters::row(app, cx))
}
