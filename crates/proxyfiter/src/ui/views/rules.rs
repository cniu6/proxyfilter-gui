use crate::ui::components::{card, section_header, subcard};
use crate::ui::{ProxyFiterApp, RuleFilter};
use gpui_kit::component::{
    Sizable, StyledExt,
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    tag::Tag,
    theme::ActiveTheme,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::RuleAction;

pub fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> impl IntoElement {
    let theme = cx.theme();
    let hits = app.core.rule_engine.hit_snapshot();
    let rules: Vec<_> = app
        .core
        .config
        .read()
        .rules
        .iter()
        .filter(|r| match app.rule_filter {
            RuleFilter::All => true,
            RuleFilter::Proxy => {
                matches!(r.action, RuleAction::Proxy(_) | RuleAction::AdaptiveGroup { .. })
            }
            RuleFilter::DirectNic => matches!(r.action, RuleAction::DirectNic(_) | RuleAction::Direct),
            RuleFilter::Block => matches!(r.action, RuleAction::Block),
        })
        .cloned()
        .collect();

    let toolbar = subcard(cx)
        .child(
            h_flex().gap_2().children(
                [
                    (RuleFilter::All, "全部规则"),
                    (RuleFilter::Proxy, "代理分流"),
                    (RuleFilter::DirectNic, "直连/指定网卡"),
                    (RuleFilter::Block, "阻断"),
                ]
                .into_iter()
                .enumerate()
                .map(|(idx, (f, label))| {
                    let btn = Button::new(("rfilter", idx))
                        .small()
                        .label(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.rule_filter = f;
                            cx.notify();
                        }));
                    if app.rule_filter == f {
                        btn.primary()
                    } else {
                        btn.outline()
                    }
                }),
            ),
        )
        .child(
            Button::new("btn-add-rule")
                .primary()
                .small()
                .label("+ 添加自适应 AI 规则")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.add_quick_rule();
                    cx.notify();
                })),
        );

    let rule_rows = rules.into_iter().enumerate().map(|(idx, rule)| {
        let id_up = rule.id.clone();
        let id_dn = rule.id.clone();
        let id_act = rule.id.clone();
        let id_del = rule.id.clone();
        let id_sw = rule.id.clone();
        let hit_count = hits.get(&rule.id).copied().unwrap_or(rule.hit_count);
        let proc_text = if rule.processes.is_empty() {
            "全部进程".to_string()
        } else {
            rule.processes.join(", ")
        };
        let target_text = if !rule.domains.is_empty() {
            format!("域名: {}", rule.domains.join(", "))
        } else if !rule.cidrs.is_empty() {
            format!("网段: {}", rule.cidrs.join(", "))
        } else {
            "全部目标地址".to_string()
        };

        subcard(cx)
            .child(
                v_flex()
                    .flex_1()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(Tag::secondary().small().child(format!("P{}", rule.priority)))
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .child(rule.name.clone()),
                            )
                            .child(Tag::info().small().outline().child(rule.protocol.label()))
                            .when(rule.anti_cheat_safe, |this| {
                                this.child(Tag::success().small().outline().child("反作弊安全"))
                            })
                            .when_some(rule.preferred_engine, |this, eng| {
                                this.child(Tag::warning().small().outline().child(eng.short_name()))
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "进程: {proc_text}   |   {target_text}   |   命中 {hit_count} 次"
                            )),
                    ),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(
                        Button::new(("rule-up", idx))
                            .outline()
                            .small()
                            .label("↑")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.bump_rule_priority(&id_up, 50);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(("rule-dn", idx))
                            .outline()
                            .small()
                            .label("↓")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.bump_rule_priority(&id_dn, -50);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(("rule-act", idx))
                            .secondary()
                            .small()
                            .label(rule.action.summary())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.cycle_rule_action(&id_act);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(("rule-del", idx))
                            .danger()
                            .outline()
                            .small()
                            .label("删")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.delete_rule(&id_del);
                                cx.notify();
                            })),
                    )
                    .child(
                        Switch::new(("rule-sw", idx))
                            .checked(rule.enabled)
                            .on_change(cx.listener(move |this, checked, _, cx| {
                                this.toggle_rule(&id_sw, *checked);
                                cx.notify();
                            })),
                    ),
            )
    });

    let proc_picker = card(cx)
        .child(section_header(
            format!(
                "本机正在运行的进程（Win32 扫描 {} 个，一键绑定分流）",
                app.processes.len()
            ),
            "自动高亮检测到的代理内核进程（已被 LoopGuard 自动免疫防死循环）",
            Some(
                Button::new("btn-scan-procs")
                    .outline()
                    .small()
                    .label("刷新运行进程")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.refresh_processes();
                        cx.notify();
                    }))
                    .into_any_element(),
            ),
            cx,
        ))
        .children(app.processes.iter().take(10).enumerate().map(|(idx, p)| {
            let p1 = p.name.clone();
            let p2 = p.name.clone();
            h_flex()
                .px_3()
                .py_2()
                .rounded(crate::ui::tokens::ROW_RADIUS)
                .bg(theme.background)
                .border_1()
                .border_color(theme.border.opacity(0.6))
                .items_center()
                .justify_between()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .text_color(theme.foreground)
                                .child(format!("{} (PID {})", p.name, p.pid)),
                        )
                        .when(p.is_proxy_core, |t| {
                            t.child(Tag::success().small().child("代理内核 · 自动防环回"))
                        }),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new(("proc-proxy", idx))
                                .secondary()
                                .small()
                                .label("+ 走代理")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.add_rule_for_process(&p1, false);
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new(("proc-nic", idx))
                                .outline()
                                .small()
                                .label("+ 网卡直连")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.add_rule_for_process(&p2, true);
                                    cx.notify();
                                })),
                        ),
                )
        }));

    v_flex()
        .gap_3()
        .child(toolbar)
        .children(rule_rows)
        .child(proc_picker)
}
