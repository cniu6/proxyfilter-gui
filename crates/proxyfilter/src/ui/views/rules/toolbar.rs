//! List toolbar: the page's tools with, for a selected rule, the actions its
//! row doesn't carry (clone, remove, top, bottom); below them the status,
//! protocol and group filters. The search is in the title bar, copying and
//! pasting rules in the page's "more" menu. Editing lives on every row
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
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, Disableable, IconName,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{Move, RuleAction};

pub(super) fn render(app: &ProxyFilterApp, all: &[RuleRow], cx: &Context<ProxyFilterApp>) -> Div {
    let draft = app.rules_locked(cx);
    let screen = &app.rule_screen;
    let search = screen.search.text(cx);
    let is_default_selected = screen.selected.as_deref() == Some(DEFAULT_RULE_ID);
    let selected = all
        .iter()
        .find(|r| screen.selected.as_deref() == Some(r.id.as_str()));
    let state = ActionState::for_selection(
        app,
        cx,
        selected.map(|r| r.position.saturating_sub(1)),
        app.core.config.read().rules.len() + 1,
        &search,
    );
    let sel_id = selected.map(|r| r.id.clone());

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
    // The details and the batch strip carry the actions for a selected rule;
    // the toolbar only fills in for whichever of the two is not on screen.
    let idle = super::batch_bar::is_idle(app);
    let bare = !super::detail::wanted(app);
    let mut picked = h_flex().items_center().gap_1();
    for (label, action) in [
        (a_tr::clone(), RowAction::Clone),
        (a_tr::remove(), RowAction::Remove),
    ]
    .into_iter()
    .filter(|_| bare)
    {
        let reason = nav_state::disabled_reason_for(&state, is_default_selected, action);
        picked = match (reason, &sel_id) {
            (None, Some(id)) => picked.child(match action {
                RowAction::Clone => actions::clone_rule_button(id, "tb", cx),
                _ => actions::remove_rule_button(id, "tb", cx),
            }),
            (reason, _) => picked.child(actions::disabled_rule_button(
                label,
                "tb",
                reason.unwrap_or(tr::select_rule()),
            )),
        };
    }
    let picked = [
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
    .filter(|_| idle)
    .fold(picked, |row, (key, label, action, how, tip)| {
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
    });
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
    h_flex()
        .items_center()
        .gap_2()
        .flex_wrap()
        .when(sel_id.is_some() && (idle || bare), |row| row.child(picked))
        .child(preview)
        .child(template::menu(app, cx))
        .child(processes::open_button(
            super::proc_modal::ProcModalTarget::QuickCreate,
            app.small_toolbar(),
            cx,
        ))
        .child(add)
}

/// The line under it: what the list is narrowed to, and "select all" at its
/// end until something is selected.
pub(super) fn filters(app: &ProxyFilterApp, all: &[RuleRow], cx: &Context<ProxyFilterApp>) -> Div {
    filters::row(app, cx).when(super::batch_bar::is_idle(app), |row| {
        row.child(super::batch_bar::select_all_button(app, all, cx))
    })
}
