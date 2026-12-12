//! Saved-policy preview, bounded rule list and explicit draft editing.
mod editor;
mod processes;

use crate::ui::{
    components::{card, hint, section_header, subcard},
    controls::{deletion, pager, PAGE_SIZE},
    fields::choice,
    Confirm, ProxyFiterApp, RuleFilter,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    v_flex, IconName, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::{RoutingRule, RuleAction, TransportProtocol};
use std::cmp::Reverse;

pub(crate) fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> Div {
    if let Some(draft) = &app.rule {
        return editor::render(app, draft, cx);
    }
    let (default, count, rules) = {
        let cfg = app.core.config.read();
        let mut matched = cfg
            .rules
            .iter()
            .filter(|r| match app.rule_filter {
                RuleFilter::All => true,
                RuleFilter::Direct => r.action == RuleAction::Direct,
                RuleFilter::Proxy => matches!(
                    r.action,
                    RuleAction::Proxy(_) | RuleAction::AdaptiveGroup { .. }
                ),
                RuleFilter::DirectNic => matches!(r.action, RuleAction::DirectNic(_)),
                RuleFilter::Block => r.action == RuleAction::Block,
            })
            .collect::<Vec<_>>();
        matched.sort_by_key(|r| Reverse(r.priority));
        let count = matched.len();
        (
            cfg.default_action.clone(),
            count,
            matched
                .into_iter()
                .skip(app.rule_page * PAGE_SIZE)
                .take(PAGE_SIZE)
                .cloned()
                .collect::<Vec<_>>(),
        )
    };
    let hits = app.core.rule_engine.hit_snapshot();
    let add = Button::new("new-rule")
        .small()
        .primary()
        .icon(IconName::Plus)
        .label("新建规则")
        .on_click(cx.listener(|this, _, w, cx| {
            this.begin_rule(None, String::new(), RuleAction::Block, w, cx)
        }));
    let filters = [
        (RuleFilter::All, "全部"),
        (RuleFilter::Direct, "直连"),
        (RuleFilter::Proxy, "代理"),
        (RuleFilter::DirectNic, "网卡"),
        (RuleFilter::Block, "阻断"),
    ];
    let head = card(cx)
        .child(section_header(
            "规则列表",
            "优先级从高到低，命中首条即停止。相同优先级按配置顺序。",
            Some(add.into_any_element()),
            cx,
        ))
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .flex_wrap()
                .child(hint(format!("未命中时 · {}", default.summary()), cx))
                .child(
                    Button::new("default-action")
                        .small()
                        .outline()
                        .label("编辑默认动作")
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.begin_rule(None, String::new(), default.clone(), w, cx);
                            if let Some(draft) = &mut this.rule {
                                draft.is_default = true;
                            }
                        })),
                ),
        )
        .child(
            h_flex()
                .gap_1()
                .flex_wrap()
                .children(filters.into_iter().enumerate().map(|(i, (filter, label))| {
                    choice(("filter-rule", i), label, app.rule_filter == filter).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.rule_filter = filter;
                            this.rule_page = 0;
                            this.confirm = None;
                            cx.notify();
                        }),
                    )
                })),
        )
        .when(count == 0, |page| {
            page.child(hint(
                "此分类暂无规则。可新建规则，或从下方进程列表选择应用。",
                cx,
            ))
        })
        .when(count > PAGE_SIZE, |page| {
            page.child(pager(
                "rules",
                count,
                app.rule_page,
                |app, i| app.rule_page = i,
                cx,
            ))
        });
    v_flex()
        .gap_2()
        .child(head)
        .children(rules.into_iter().enumerate().map(|(i, rule)| {
            let count = hits.get(&rule.id).copied().unwrap_or_default();
            row(app, i, rule, count, cx)
        }))
        .child(preview(app, cx))
        .child(processes::render(app, cx))
}

fn row(
    app: &ProxyFiterApp,
    i: usize,
    rule: RoutingRule,
    hits: u64,
    cx: &Context<ProxyFiterApp>,
) -> Div {
    let id = rule.id.clone();
    let delete = deletion(app, Confirm::DeleteRule(id.clone()), i, cx);
    let conditions = [&rule.processes, &rule.domains, &rule.cidrs, &rule.ports]
        .into_iter()
        .filter(|v| !v.is_empty())
        .map(|v| v.join(", "))
        .collect::<Vec<_>>()
        .join(" · ");
    subcard(cx)
        .child(
            v_flex()
                .gap_1()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_sm()
                        .child(format!("P{}  {}", rule.priority, rule.name)),
                )
                .child(hint(format!("{}  {conditions}", rule.protocol.label()), cx))
                .child(hint(
                    format!("{} · 已命中 {hits} 次", rule.action.summary()),
                    cx,
                )),
        )
        .child(
            h_flex()
                .items_center()
                .gap_1()
                .child(
                    Switch::new(("enabled", i))
                        .checked(rule.enabled)
                        .on_change(cx.listener(move |this, value, _, cx| {
                            this.change_config("已更新规则状态", |cfg| {
                                if let Some(target) = cfg.rules.iter_mut().find(|r| r.id == id) {
                                    target.enabled = *value;
                                }
                            });
                            cx.notify();
                        })),
                )
                .child(
                    Button::new(("edit-rule", i))
                        .small()
                        .outline()
                        .label("编辑")
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.begin_rule(
                                Some(rule.clone()),
                                String::new(),
                                rule.action.clone(),
                                w,
                                cx,
                            )
                        })),
                )
                .child(delete),
        )
}

fn preview(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Div {
    let test = &app.tester;
    card(cx)
        .child(section_header(
            "规则试算",
            "使用已保存的规则。不解析域名，不执行转发或防护检查。",
            None,
            cx,
        ))
        .child(
            h_flex()
                .gap_2()
                .child(test.process.render("进程名或路径", cx))
                .child(test.target.render("目标地址", cx))
                .child(test.port.render("目标端口", cx)),
        )
        .child(
            h_flex()
                .gap_2()
                .children(
                    [TransportProtocol::Tcp, TransportProtocol::Udp]
                        .into_iter()
                        .enumerate()
                        .map(|(i, p)| {
                            choice(("test-proto", i), p.label(), test.protocol == p).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.tester.protocol = p;
                                    cx.notify();
                                }),
                            )
                        }),
                )
                .child(
                    Button::new("test-route")
                        .primary()
                        .small()
                        .label("试算匹配")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.preview_rule(cx);
                            cx.notify();
                        })),
                ),
        )
        .when_some(test.result.clone(), |page, result| {
            page.child(div().text_sm().child(result))
        })
}
