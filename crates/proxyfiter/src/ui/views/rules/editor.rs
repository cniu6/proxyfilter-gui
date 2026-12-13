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
use crate::ui::{
    components::{card, hint},
    rule_draft::{PlaceChoice, RuleDraft},
    Confirm, ProxyFiterApp,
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
        return "默认动作".to_owned();
    }
    let name = draft.name.text(cx);
    let suffix = if name.is_empty() {
        String::new()
    } else {
        format!(" · {name}")
    };
    if draft.original_id().is_none() {
        format!("新建规则{suffix}")
    } else if matches!(draft.place, PlaceChoice::After(_)) {
        format!("克隆规则{suffix}")
    } else {
        format!("编辑规则{suffix}")
    }
}

fn subtitle(draft: &RuleDraft) -> &'static str {
    if draft.is_default {
        "没有规则命中时执行此动作"
    } else if draft.original_id().is_none() {
        "新建规则 · 选择插入位置"
    } else if matches!(draft.place, PlaceChoice::After(_)) {
        "副本 · 保存后作为新规则插入"
    } else {
        "保存不改变规则位置"
    }
}

fn save_button(id: &'static str, cx: &Context<ProxyFiterApp>) -> Button {
    Button::new(id)
        .small()
        .primary()
        .label("保存并应用")
        .on_click(cx.listener(|this, _, _, cx| {
            this.confirm = None;
            this.save_rule(cx);
            cx.notify();
        }))
}

fn discard_button(id: &'static str, cx: &Context<ProxyFiterApp>) -> Button {
    Button::new(id)
        .small()
        .ghost()
        .label("放弃编辑")
        .on_click(cx.listener(|this, _, _, cx| {
            this.confirm = Some(Confirm::DiscardRule);
            cx.notify();
        }))
}

fn top_bar(app: &ProxyFiterApp, draft: &RuleDraft, cx: &Context<ProxyFiterApp>) -> Div {
    let back_label: SharedString = if app.compact {
        "返回列表（保留草稿）".into()
    } else {
        "返回列表".into()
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
                        .tooltip("收起并保留草稿")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_rule_editor(false);
                            cx.notify();
                        })),
                )
                .child(discard_button("cancel-rule", cx))
                .child(save_button("save-rule", cx)),
        )
}

fn confirm_discard(cx: &Context<ProxyFiterApp>) -> Div {
    h_flex()
        .gap_2()
        .items_center()
        .flex_wrap()
        .child(hint("放弃后无法恢复未保存内容。", cx))
        .child(
            Button::new("keep-rule")
                .small()
                .outline()
                .label("继续编辑")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm = None;
                    cx.notify();
                })),
        )
        .child(
            Button::new("discard-rule")
                .small()
                .danger()
                .label("确认放弃")
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.confirm == Some(Confirm::DiscardRule) {
                        this.close_rule_editor();
                        this.message("已放弃草稿，已保存的规则不变。");
                        cx.notify();
                    }
                })),
        )
}

fn divider(cx: &App) -> Div {
    div().border_t_1().border_color(cx.theme().border)
}

fn section_view(
    app: &ProxyFiterApp,
    draft: &RuleDraft,
    section: Section,
    cx: &Context<ProxyFiterApp>,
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
    app: &ProxyFiterApp,
    draft: &RuleDraft,
    page: &Page,
    cx: &Context<ProxyFiterApp>,
) -> Div {
    let mut panel = card(cx).child(top_bar(app, draft, cx));
    if app.compact {
        panel = panel.child(hint(
            format!(
                "{} · 返回列表保留草稿",
                page.summary(app.rule_filter, draft.original_id())
            ),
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
