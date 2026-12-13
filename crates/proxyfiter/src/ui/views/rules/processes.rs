//! Explicit local read. The list page keeps single-click 「用它新建规则」;
//! inside the editor the same batch becomes a checkbox multi-select that
//! appends filenames to the draft's apps field. Only basenames ever leave
//! the background read — paths and core flags are display hints at most.
use super::picker::{Batch, MAX_CHOICES};
use super::pickers::proc_rows;
use crate::ui::{
    components::{card, hint, section_header},
    controls::{pager, PAGE_SIZE},
    NavTab, ProxyFiterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    input::Input,
    v_flex, Disableable, IconName, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::RuleAction;
use proxyfiter_engine::list_running_processes;

fn refresh(this: &mut ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) {
    if this.active_tab != NavTab::Rules {
        return;
    }
    let Some(request) = this.rule_screen.picker.begin() else {
        return;
    };
    let task = cx.background_executor().spawn(async {
        // Keep the core hint; paths still never reach the UI thread.
        Batch::collect_flagged(
            list_running_processes()
                .into_iter()
                .map(|p| (p.name, p.pid, p.is_proxy_core)),
        )
    });
    cx.spawn(async move |this, cx| {
        let batch = task.await;
        let _ = this.update(cx, |app, cx| {
            let relevant = app.active_tab == NavTab::Rules;
            app.rule_screen.picker.finish(request, relevant, batch);
            if relevant {
                cx.notify();
            }
        });
    })
    .detach();
    cx.notify();
}

/// The explicit-read button is shared by the list toolbar and the editor's
/// ② section; the two never render at the same time so the id is unique.
pub(super) fn read_button(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Button {
    let picker = &app.rule_screen.picker;
    Button::new("enumerate-processes")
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
        .on_click(cx.listener(|this, _, _, cx| refresh(this, cx)))
}

pub(super) fn close_button(id: &'static str, cx: &Context<ProxyFiterApp>) -> Button {
    Button::new(id)
        .small()
        .ghost()
        .label("收起并清空")
        .on_click(cx.listener(|this, _, _, cx| {
            this.rule_screen.picker.dismiss();
            cx.notify();
        }))
}

pub(super) fn search_input(app: &ProxyFiterApp) -> Div {
    v_flex().flex_1().min_w(px(160.)).child(
        Input::new(&app.rule_screen.proc_search.entity())
            .small()
            .aria_label("搜索进程名"),
    )
}

pub(super) fn proc_view(app: &ProxyFiterApp, cx: &App) -> proc_rows::ProcView {
    let picker = &app.rule_screen.picker;
    let Some(batch) = picker.batch.as_ref() else {
        return proc_rows::ProcView {
            total: 0,
            rows: Vec::new(),
        };
    };
    proc_rows::view(
        &batch.items,
        &app.rule_screen.proc_search.text(cx),
        picker.page * PAGE_SIZE,
        PAGE_SIZE,
    )
}

pub(super) fn omitted_hint(app: &ProxyFiterApp, cx: &App) -> Option<Div> {
    let omitted = app.rule_screen.picker.batch.as_ref()?.omitted;
    (omitted > 0).then(|| {
        hint(
            format!("已略过 {omitted} 项。仅列出可安全填入的进程名，最多保留 {MAX_CHOICES} 项。"),
            cx,
        )
    })
}

fn row_label(row: &proc_rows::ProcRow) -> String {
    let count = row.pids.len();
    if count > 1 {
        format!("{} ×{count}", row.name)
    } else {
        format!("{} · PID {}", row.name, row.pids[0])
    }
}

/// List page card: aggregated rows, single click creates a Block draft.
pub(super) fn render(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Div {
    let picker = &app.rule_screen.picker;
    let controls = h_flex().gap_2().when(picker.visible(), |row| {
        row.child(close_button("close-process-picker", cx))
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
    let panel = panel.when_some(omitted_hint(app, cx), |panel, hint| panel.child(hint));
    if batch.items.is_empty() {
        return panel.child(hint("暂无可选进程。可用“新建规则”手动填写条件。", cx));
    }
    let view = proc_view(app, cx);
    if view.total == 0 {
        return panel.child(hint("没有匹配的进程名。", cx));
    }
    let generation = picker.generation;
    panel
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .child(search_input(app))
                .child(pager(
                    "processes",
                    view.total,
                    picker.page,
                    |app, i| app.rule_screen.picker.page = i,
                    cx,
                )),
        )
        .child(
            h_flex()
                .gap_2()
                .flex_wrap()
                .children(view.rows.iter().map(|row| {
                    let name = row.name.clone();
                    let label = row_label(row);
                    Button::new(("process", row.pids[0] as usize))
                        .small()
                        .outline()
                        .max_w(px(248.))
                        .label(label.clone())
                        .tooltip(label)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if this.rule_screen.picker.generation == generation {
                                this.begin_rule(None, name.clone(), RuleAction::Block, w, cx);
                            }
                        }))
                })),
        )
}
