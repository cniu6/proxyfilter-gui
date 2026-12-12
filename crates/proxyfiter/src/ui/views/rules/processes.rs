//! Read-only process picker. Picking an app merely opens a draft.
use crate::ui::{
    components::{card, section_header},
    controls::{pager, PAGE_SIZE},
    ProxyFiterApp,
};
use gpui_kit::component::{button::Button, h_flex, IconName, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::RuleAction;
use proxyfiter_engine::list_running_processes;

pub(super) fn render(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Div {
    let refresh = Button::new("enumerate-processes")
        .small()
        .outline()
        .icon(IconName::RefreshCw)
        .label("读取进程")
        .on_click(cx.listener(|this, _, _, cx| {
            let task = cx
                .background_executor()
                .spawn(async { list_running_processes() });
            cx.spawn(async move |this, cx| {
                let processes = task.await;
                let _ = this.update(cx, |app, cx| {
                    app.processes = processes;
                    app.process_page = 0;
                    app.message(if app.processes.is_empty() {
                        "未读取到可选进程，请手动填写进程名。"
                    } else {
                        "进程列表已更新。"
                    });
                    cx.notify();
                });
            })
            .detach();
            this.message("正在读取本机进程…");
            cx.notify();
        }));
    card(cx)
        .child(section_header(
            "从进程新建规则",
            "选择名称后再设定动作。仅对接入 Mixed 且能识别来源的连接生效。",
            Some(refresh.into_any_element()),
            cx,
        ))
        .when(!app.processes.is_empty(), |page| {
            page.child(pager(
                "processes",
                app.processes.len(),
                app.process_page,
                |app, i| app.process_page = i,
                cx,
            ))
        })
        .child(
            h_flex().gap_2().flex_wrap().children(
                app.processes
                    .iter()
                    .skip(app.process_page * PAGE_SIZE)
                    .take(PAGE_SIZE)
                    .enumerate()
                    .map(|(i, process)| {
                        let name = process.name.clone();
                        Button::new(("process", i))
                            .small()
                            .outline()
                            .label(format!("{} · {}", name, process.pid))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.begin_rule(None, name.clone(), RuleAction::Block, w, cx)
                            }))
                    }),
            ),
        )
}
