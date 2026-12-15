//! The editor never replaces another draft. Leaving for the saved list is
//! reversible; the form is one card of sections plus a repeated save bar.
mod action;
mod apps;
mod basic;
mod chips;
mod hosts;
mod plan;
mod ports;

use self::plan::Section;
use super::model::Page;
use crate::i18n::rule_editor as tr;
use crate::ui::{
    components::{card, hint},
    rule_draft::{PlaceChoice, RuleDraft},
    Confirm, ProxyFilterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, IconName, Sizable, StyledExt,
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
        .small()
        .primary()
        .label(tr::save_apply())
        .on_click(cx.listener(|this, _, window, cx| {
            this.confirm = None;
            this.save_rule(window, cx);
            cx.notify();
        }))
}

fn discard_button(id: &'static str, cx: &Context<ProxyFilterApp>) -> Button {
    Button::new(id)
        .small()
        .outline()
        .label(tr::discard())
        .on_click(cx.listener(|this, _, _, cx| {
            this.confirm = Some(Confirm::DiscardRule);
            cx.notify();
        }))
}

fn top_bar(app: &ProxyFilterApp, draft: &RuleDraft, cx: &Context<ProxyFilterApp>) -> Div {
    let back_label: SharedString = if app.compact {
        tr::back_list_compact().into()
    } else {
        tr::back_list().into()
    };
    h_flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_2()
        .child(
            v_flex()
                .min_w_0()
                .child(div().font_semibold().truncate().child(title(draft, cx)))
                .child(hint(subtitle(draft), cx)),
        )
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(
                    Button::new("pause-rule")
                        .small()
                        .outline()
                        .icon(IconName::ArrowLeft)
                        .label(back_label)
                        .tooltip(tr::keep_draft())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_rule_editor(false);
                            cx.notify();
                        })),
                )
                .child(discard_button("cancel-rule", cx))
                .child(save_button("save-rule", cx)),
        )
}

fn confirm_discard(cx: &Context<ProxyFilterApp>) -> Div {
    h_flex()
        .gap_2()
        .items_center()
        .flex_wrap()
        .child(hint(tr::discard_warning(), cx))
        .child(
            Button::new("keep-rule")
                .small()
                .outline()
                .label(tr::continue_edit())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm = None;
                    cx.notify();
                })),
        )
        .child(
            Button::new("discard-rule")
                .small()
                .danger()
                .label(tr::confirm_discard())
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.confirm == Some(Confirm::DiscardRule) {
                        this.close_rule_editor();
                        this.message(tr::discarded());
                        cx.notify();
                    }
                })),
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
        Section::Apps => apps::render(app, draft, cx),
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
    if app.compact {
        panel = panel.child(hint(
            tr::draft_back(page.summary(app.rule_filter, draft.original_id())),
            cx,
        ));
    }
    if app.confirm == Some(Confirm::DiscardRule) {
        panel = panel.child(confirm_discard(cx));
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
            .child(discard_button("cancel-rule-bottom", cx))
            .child(save_button("save-rule-bottom", cx)),
    )
}
