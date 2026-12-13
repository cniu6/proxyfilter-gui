//! The editor never replaces another draft. Leaving for the saved list is reversible.
use super::{actions, model::Page};
use crate::ui::{
    components::{card, hint},
    fields::choice,
    rule_draft::RuleDraft,
    Confirm, ProxyFiterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::TransportProtocol;

pub(super) fn render(
    app: &ProxyFiterApp,
    draft: &RuleDraft,
    page: &Page,
    cx: &Context<ProxyFiterApp>,
) -> Div {
    let title = if draft.is_default {
        "默认动作"
    } else if draft.original_id().is_some() {
        "编辑规则"
    } else {
        "新建规则"
    };
    let controls = h_flex()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(
            Button::new("pause-rule")
                .small()
                .outline()
                .icon(IconName::ArrowLeft)
                .label("返回列表")
                .tooltip("收起并保留草稿")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.show_rule_editor(false);
                    cx.notify();
                })),
        )
        .child(
            Button::new("cancel-rule")
                .small()
                .ghost()
                .label("放弃编辑")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm = Some(Confirm::DiscardRule);
                    cx.notify();
                })),
        )
        .child(
            Button::new("save-rule")
                .small()
                .primary()
                .label("保存并应用")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm = None;
                    this.save_rule(cx);
                    cx.notify();
                })),
        );
    let header = h_flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_2()
        .child(div().font_semibold().child(title))
        .child(controls);
    card(cx)
        .child(header)
        .when(app.compact, |panel| {
            panel.child(hint(
                format!("{} · 返回列表保留草稿", page.summary(app.rule_filter)),
                cx,
            ))
        })
        .when(app.confirm == Some(Confirm::DiscardRule), |panel| {
            panel.child(confirm_discard(cx))
        })
        .when(!draft.is_default, |panel| {
            panel.child(conditions(draft, cx))
        })
        .when(draft.is_default, |panel| {
            panel.child(hint("没有规则匹配时执行此动作。仅在保存成功后生效。", cx))
        })
        .child(
            v_flex()
                .border_t_1()
                .border_color(cx.theme().border)
                .pt_3()
                .gap_2()
                .child(div().font_semibold().child("转发动作"))
                .child(actions::render(app, draft, cx)),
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

fn conditions(draft: &RuleDraft, cx: &Context<ProxyFiterApp>) -> Div {
    let protocols = [
        TransportProtocol::Any,
        TransportProtocol::Tcp,
        TransportProtocol::Udp,
    ];
    v_flex()
        .gap_2()
        .child(
            h_flex()
                .gap_2()
                .child(draft.name.render("规则名称", cx))
                .child(draft.priority.render("优先级 · 数值越大越优先", cx)),
        )
        .child(div().font_semibold().pt_1().child("匹配条件"))
        .child(hint(
            "同栏多项用英文分号分隔，满足任一项即可；不同栏需同时满足。",
            cx,
        ))
        .child(
            h_flex()
                .gap_2()
                .child(draft.processes.render("应用 · 名称或路径", cx))
                .child(draft.domains.render("目标域名", cx)),
        )
        .child(
            h_flex()
                .gap_2()
                .child(draft.cidrs.render("目标网段 · CIDR", cx))
                .child(draft.ports.render("目标端口", cx)),
        )
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .flex_wrap()
                .child(hint("协议", cx))
                .children(protocols.into_iter().enumerate().map(|(i, p)| {
                    choice(("edit-proto", i), p.label(), draft.protocol == p).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if let Some(d) = &mut this.rule {
                                d.protocol = p;
                            }
                            cx.notify();
                        },
                    ))
                }))
                .when(!protocols.contains(&draft.protocol), |row| {
                    row.child(hint(format!("保留原值：{}", draft.protocol.label()), cx))
                }),
        )
        .child(hint(
            "来源未识别时不能命中应用条件。域名经代理时不为网段规则另查 IP。",
            cx,
        ))
}
