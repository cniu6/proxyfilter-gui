//! Shared interaction patterns for long lists and confirmations.
use super::{components::hint, Confirm, ProxyFiterApp};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

pub(super) const PAGE_SIZE: usize = 12;

/// Render a bounded page so a large profile doesn't create thousands of GPUI inputs.
pub(super) fn pager(
    label: &'static str,
    total: usize,
    index: usize,
    set: fn(&mut ProxyFiterApp, usize),
    cx: &Context<ProxyFiterApp>,
) -> Div {
    let pages = total.div_ceil(PAGE_SIZE).max(1);
    let index = index.min(pages - 1);
    h_flex()
        .items_center()
        .gap_2()
        .child(hint(
            format!("{total} 项 · 第 {} / {pages} 页", index + 1),
            cx,
        ))
        .when(index > 0, |row| {
            row.child(
                Button::new((label, 0usize))
                    .small()
                    .outline()
                    .label("上一页")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        set(this, index - 1);
                        cx.notify();
                    })),
            )
        })
        .when(index + 1 < pages, |row| {
            row.child(
                Button::new((label, 1usize))
                    .small()
                    .outline()
                    .label("下一页")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        set(this, index + 1);
                        cx.notify();
                    })),
            )
        })
}

/// A second, distinct button prevents a repeated click deleting another row.
pub(super) fn deletion(
    app: &ProxyFiterApp,
    item: Confirm,
    index: usize,
    cx: &Context<ProxyFiterApp>,
) -> Div {
    if app.confirm.as_ref() != Some(&item) {
        return h_flex().child(
            Button::new(("request-delete", index))
                .small()
                .ghost()
                .label("删除")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.confirm = Some(item.clone());
                    cx.notify();
                })),
        );
    }
    h_flex()
        .gap_1()
        .child(
            Button::new("delete-confirm")
                .small()
                .danger()
                .label("确认删除")
                .on_click(cx.listener(move |this, _, _, cx| {
                    let ok = match &item {
                        Confirm::DeleteNode(id) => this.change_config("节点已删除", |cfg| {
                            cfg.proxies.retain(|n| &n.id != id)
                        }),
                        Confirm::DeleteRule(id) => this.change_config("规则已删除", |cfg| {
                            cfg.rules.retain(|r| &r.id != id)
                        }),
                        _ => false,
                    };
                    if ok {
                        this.rule_page = 0;
                        this.node_page = 0;
                    }
                    cx.notify();
                })),
        )
        .child(
            Button::new("delete-cancel")
                .small()
                .outline()
                .label("取消")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm = None;
                    cx.notify();
                })),
        )
}
