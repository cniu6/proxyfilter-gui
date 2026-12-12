//! Rule and default-action editors share the same available egress list.
use crate::ui::{
    components::{card, hint, section_header},
    controls::{interface_toggle, pager, PAGE_SIZE},
    fields::choice,
    rule_draft::RuleDraft,
    ProxyFiterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, v_flex, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::{RuleAction, TransportProtocol};

pub(super) fn render(app: &ProxyFiterApp, draft: &RuleDraft, cx: &Context<ProxyFiterApp>) -> Div {
    let title = if draft.is_default {
        "默认动作"
    } else {
        "规则编辑"
    };
    let subtitle = if draft.is_default {
        "未命中其他规则时执行。"
    } else {
        "每栏多项用英文分号分隔；栏内满足任意一个即可，各栏须同时满足。"
    };
    card(cx)
        .child(section_header(title, subtitle, None, cx))
        .when(!draft.is_default, |page| page.child(conditions(draft, cx)))
        .child(actions(app, draft, cx))
        .child(
            h_flex()
                .gap_2()
                .child(
                    Button::new("save-rule")
                        .primary()
                        .small()
                        .label("保存并应用")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.save_rule(cx);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("cancel-rule")
                        .outline()
                        .small()
                        .label("放弃编辑")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.rule = None;
                            cx.notify();
                        })),
                ),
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
                .child(draft.name.render("名称", cx))
                .child(draft.priority.render("优先级", cx)),
        )
        .child(
            h_flex()
                .gap_2()
                .child(draft.processes.render("应用", cx))
                .child(draft.domains.render("目标域名", cx)),
        )
        .child(
            h_flex()
                .gap_2()
                .child(draft.cidrs.render("目标网段", cx))
                .child(draft.ports.render("目标端口", cx)),
        )
        .child(
            h_flex()
                .gap_2()
                .items_center()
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
            "初次匹配只使用客户端提供的信息。域名经代理时不会为网段规则另外查询 IP。",
            cx,
        ))
}

fn actions(app: &ProxyFiterApp, draft: &RuleDraft, cx: &Context<ProxyFiterApp>) -> Div {
    let (count, nodes) = {
        let cfg = app.core.config.read();
        let count = cfg.proxies.len();
        let start = draft.targets_page.min(count.saturating_sub(1) / PAGE_SIZE) * PAGE_SIZE;
        let nodes = cfg
            .proxies
            .iter()
            .skip(start)
            .take(PAGE_SIZE)
            .map(|node| {
                (
                    format!("代理 · {}", node.name),
                    RuleAction::Proxy(node.id.clone()),
                )
            })
            .collect::<Vec<_>>();
        (count, nodes)
    };
    let targets = [
        ("阻断".to_owned(), RuleAction::Block),
        ("直连".to_owned(), RuleAction::Direct),
    ]
    .into_iter()
    .chain(nodes)
    .chain(app.interfaces.iter().filter(|n| n.is_up).map(|n| {
        (
            format!("网卡 · {}", n.friendly_name),
            RuleAction::DirectNic(n.id.clone()),
        )
    }));
    v_flex()
        .gap_2()
        .child(div().text_sm().child(format!(
            "当前动作 · {}",
            match &draft.action {
                RuleAction::DirectNic(_) if app.interfaces.is_empty() => "指定网卡直连".to_owned(),
                other => other.summary(),
            }
        )))
        .child(
            h_flex()
                .gap_2()
                .flex_wrap()
                .child(interface_toggle(app, cx))
                .children(targets.enumerate().map(|(i, (label, action))| {
                    choice(("rule-target", i), label, action == draft.action).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if let Some(d) = &mut this.rule {
                                d.action.clone_from(&action);
                            }
                            cx.notify();
                        },
                    ))
                })),
        )
        .when(count == 0, |page| {
            page.child(hint(
                "暂无上游。可前往“代理节点”添加，返回时保留本次编辑。",
                cx,
            ))
        })
        .when(count > PAGE_SIZE, |page| {
            page.child(pager(
                "targets",
                count,
                draft.targets_page,
                |app, index| {
                    if let Some(d) = &mut app.rule {
                        d.targets_page = index;
                    }
                },
                cx,
            ))
        })
}
