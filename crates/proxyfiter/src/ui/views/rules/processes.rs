//! Explicit local read. Only a user-selected basename becomes part of a draft.
use super::picker::{Batch, MAX_CHOICES};
use crate::ui::{
    components::{card, hint, section_header},
    controls::{pager, PAGE_SIZE},
    NavTab, ProxyFiterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, Disableable, IconName, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::RuleAction;
use proxyfiter_engine::list_running_processes;

fn refresh(this: &mut ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) {
    if this.active_tab != NavTab::Rules || this.rule.is_some() {
        return;
    }
    let Some(request) = this.rule_screen.picker.begin() else {
        return;
    };
    let task = cx.background_executor().spawn(async {
        // Drop all paths and core metadata before returning to the UI thread.
        Batch::collect(
            list_running_processes()
                .into_iter()
                .map(|p| (p.name, p.pid)),
        )
    });
    cx.spawn(async move |this, cx| {
        let batch = task.await;
        let _ = this.update(cx, |app, cx| {
            let on_list = app.active_tab == NavTab::Rules && app.rule.is_none();
            app.rule_screen.picker.finish(request, on_list, batch);
            if on_list {
                cx.notify();
            }
        });
    })
    .detach();
    cx.notify();
}

pub(super) fn render(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Div {
    let picker = &app.rule_screen.picker;
    let read = Button::new("enumerate-processes")
        .small()
        .outline()
        .icon(IconName::RefreshCw)
        .label(match (picker.busy(), picker.visible()) {
            (true, true) => "读取中…",
            (true, false) => "等待上次读取结束…",
            (false, true) => "重新读取",
            _ => "读取进程",
        })
        .disabled(picker.busy())
        .on_click(cx.listener(|this, _, _, cx| refresh(this, cx)));
    let controls = h_flex().gap_2().child(read).when(picker.visible(), |row| {
        row.child(
            Button::new("close-process-picker")
                .small()
                .ghost()
                .label("收起并清空")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.rule_screen.picker.dismiss();
                    cx.notify();
                })),
        )
    });
    let panel = card(cx).child(section_header(
        "从进程新建规则",
        "按名称匹配已识别的进程，PID 仅供辨认。开始编辑或离页时清空列表。",
        Some(controls.into_any_element()),
        cx,
    ));
    let Some(batch) = picker.batch.as_ref() else {
        return panel;
    };
    let panel = panel.when(batch.omitted > 0, |panel| {
        panel.child(hint(
            format!(
                "已略过 {} 项。仅列出可安全填入的进程名，最多保留 {MAX_CHOICES} 项。",
                batch.omitted
            ),
            cx,
        ))
    });
    if batch.items.is_empty() {
        return panel.child(hint("暂无可选进程。可用“新建规则”手动填写条件。", cx));
    }
    let generation = picker.generation;
    let choices = batch
        .items
        .iter()
        .enumerate()
        .skip(picker.page * PAGE_SIZE)
        .take(PAGE_SIZE);
    panel
        .child(pager(
            "processes",
            batch.items.len(),
            picker.page,
            |app, i| app.rule_screen.picker.page = i,
            cx,
        ))
        .child(
            h_flex()
                .gap_2()
                .flex_wrap()
                .children(choices.map(|(index, (name, pid))| {
                    let label = format!("{name} · PID {pid}");
                    Button::new(("process", *pid as usize))
                        .small()
                        .outline()
                        .max_w(px(248.))
                        .label(label.clone())
                        .tooltip(label)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if let Some(name) = this.rule_screen.picker.selected(generation, index)
                            {
                                this.begin_rule(None, name, RuleAction::Block, w, cx);
                            }
                        }))
                })),
        )
}
