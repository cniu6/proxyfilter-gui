//! The editor never replaces another draft. Leaving for the saved list is
//! reversible; the form is one card of sections plus a repeated save bar.
mod action;
pub(super) mod apps;
mod basic;
mod chips;
pub(super) mod hosts;
mod plan;
pub(super) mod ports;

use self::plan::Section;
use super::model::Page;
use crate::i18n::{common, rule_editor as tr};
use crate::ui::widgets::control::ControlExt;
use crate::ui::{
    components::{card, hint},
    rule_draft::{PlaceChoice, RuleDraft},
    ProxyFilterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, IconName, StyledExt,
};
use gpui_kit::*;

fn title(draft: &RuleDraft, cx: &App) -> String {
    if draft.is_default {
        return tr::default_title().to_owned();
    }
    let name = draft.name.text(cx);
    let suffix = if name.is_empty() {
        String::new()
    } else {
        format!(" · {name}")
    };
    if draft.original_id().is_none() {
        tr::new_title_with_name(suffix)
    } else if matches!(draft.place, PlaceChoice::After(_)) {
        tr::clone_title_with_name(suffix)
    } else {
        tr::edit_title_with_name(suffix)
    }
}

fn subtitle(draft: &RuleDraft) -> String {
    if draft.is_default {
        tr::default_subtitle().to_owned()
    } else if draft.original_id().is_none() {
        tr::new_subtitle().to_owned()
    } else if matches!(draft.place, PlaceChoice::After(_)) {
        tr::clone_subtitle().to_owned()
    } else {
        tr::edit_subtitle().to_owned()
    }
}

fn save_button(id: &'static str, cx: &Context<ProxyFilterApp>) -> Button {
    Button::new(id)
        .primary()
        .text_label(tr::save_apply())
        .on_click(cx.listener(|this, _, window, cx| {
            this.confirm = None;
            this.save_rule(window, cx);
            cx.notify();
        }))
}

fn cancel_button(id: &'static str, cx: &Context<ProxyFilterApp>) -> Button {
    Button::new(id)
        .text_label(common::cancel())
        .on_click(cx.listener(|this, _, _, cx| {
            this.request_close_rule_editor(cx);
        }))
}

fn close_icon_button(cx: &Context<ProxyFilterApp>) -> Button {
    Button::new("close-rule-editor")
        .ghost()
        .icon(IconName::Close)
        .accessibility_label(common::close())
        .tooltip(common::close())
        .on_click(cx.listener(|this, _, _, cx| {
            this.request_close_rule_editor(cx);
        }))
}

fn top_bar(app: &ProxyFilterApp, draft: &RuleDraft, cx: &Context<ProxyFilterApp>) -> Div {
    h_flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .flex_1()
                .child(
                    Button::new("pause-rule")
                        .ghost()
                        .icon(IconName::ArrowLeft)
                        .accessibility_label(tr::back_list())
                        .tooltip(if app.rule_holds_work(cx) {
                            tr::keep_draft()
                        } else {
                            tr::back_list()
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.leave_rule_editor(cx);
                        })),
                )
                .child(
                    v_flex()
                        .min_w_0()
                        .flex_1()
                        .child(div().font_semibold().truncate().child(title(draft, cx)))
                        .child(hint(subtitle(draft), cx)),
                ),
        )
        .child(
            h_flex()
                .items_center()
                .gap_1p5()
                .flex_shrink_0()
                .child(save_button("save-rule", cx))
                .child(close_icon_button(cx)),
        )
}

fn divider(cx: &App) -> Div {
    div().border_t_1().border_color(cx.theme().border)
}

fn section_view(
    app: &ProxyFilterApp,
    draft: &RuleDraft,
    section: Section,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    match section {
        Section::Basic => basic::render(app, draft, cx),
        Section::Apps => apps::render(draft, cx),
        Section::Hosts => hosts::render(app, draft, cx),
        Section::Ports => ports::render(draft, cx),
        Section::Action => action::render(app, draft, cx),
    }
}

pub(super) fn render(
    app: &ProxyFilterApp,
    draft: &RuleDraft,
    page: &Page,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let mut panel = card(cx).child(top_bar(app, draft, cx));
    let reminded = app.rule_screen.reminders != app.rule_screen.reminders_seen;
    if reminded && app.rule_holds_work(cx) {
        panel = panel.child(super::draft_bar::in_editor(app, cx));
    }
    if app.compact {
        panel = panel.child(hint(
            tr::draft_back(page.summary(app.rule_filter, app.saved_original(draft))),
            cx,
        ));
    }
    for section in plan::sections(draft.is_default) {
        panel = panel
            .child(divider(cx))
            .child(section_view(app, draft, *section, cx));
    }
    // A repeated save bar keeps submit reachable at the bottom of long forms.
    panel.child(divider(cx)).child(
        h_flex()
            .items_center()
            .justify_end()
            .gap_2()
            .child(cancel_button("cancel-rule-bottom", cx))
            .child(save_button("save-rule-bottom", cx)),
    )
}
