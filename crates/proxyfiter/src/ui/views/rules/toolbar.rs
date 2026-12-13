//! List toolbar: row actions + reorder on the first line, search and the
//! status/protocol chips on the second, count range and paging on the third.
//! Button availability comes from `nav_state::disabled_reason`, shared with
//! the in-row arrows so both always agree.
mod filters;
mod template;

use super::nav_state::{self, ActionState, RowAction};
use super::rows::RuleRow;
use super::{actions, filter, processes};
use crate::ui::{
    components::{card, hint},
    controls::pager_sized,
    ProxyFiterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, Disableable, IconName, Sizable,
};
use gpui_kit::*;
use proxyfiter_core::{Move, RuleAction};

pub(super) fn render(
    app: &ProxyFiterApp,
    all: &[RuleRow],
    page_index: usize,
    cx: &Context<ProxyFiterApp>,
) -> Div {
    let draft = app.rule.is_some();
    let screen = &app.rule_screen;
    let search = screen.search.text(cx);
    let total = all.len();
    let selected = all
        .iter()
        .find(|r| screen.selected.as_deref() == Some(r.id.as_str()));
    let state = ActionState::for_selection(
        app,
        selected.map(|r| r.position.saturating_sub(1)),
        app.core.config.read().rules.len(),
        &search,
    );
    let sel_id = selected.map(|r| r.id.clone());

    // ---- Row 1: page actions left, preview + process read right. ----
    let add = if draft {
        Button::new("resume-rule")
            .small()
            .primary()
            .label("继续编辑")
            .on_click(cx.listener(|this, _, _, cx| {
                this.show_rule_editor(true);
                cx.notify();
            }))
    } else {
        Button::new("new-rule")
            .small()
            .primary()
            .icon(IconName::Plus)
            .label("添加")
            .on_click(cx.listener(|this, _, w, cx| {
                this.begin_rule(None, String::new(), RuleAction::Block, w, cx)
            }))
    };
    // Clone/edit/remove share one availability decision with the row arrows.
    let mut row_actions = h_flex().items_center().gap_1().child(add);
    for (label, action) in [
        ("克隆", RowAction::Clone),
        ("编辑", RowAction::Edit),
        ("移除", RowAction::Remove),
    ] {
        let reason = nav_state::disabled_reason(&state, action);
        row_actions = match (&sel_id, reason) {
            (Some(id), None) => {
                let button = match action {
                    RowAction::Clone => actions::clone_rule_button(id, "tb", cx),
                    RowAction::Edit => actions::edit_rule_button(id, "tb", cx),
                    _ => actions::remove_rule_button(id, "tb", cx),
                };
                row_actions.child(button)
            }
            _ => row_actions.child(actions::disabled_rule_button(
                label,
                "tb",
                reason.unwrap_or("请先选中一条规则"),
            )),
        };
    }
    let reorder = [
        ("top", "置顶", RowAction::Top, Move::Top, "移到最前"),
        ("up", "上移", RowAction::Up, Move::Up, "上移一位"),
        ("down", "下移", RowAction::Down, Move::Down, "下移一位"),
        (
            "bottom",
            "置底",
            RowAction::Bottom,
            Move::Bottom,
            "移到最后",
        ),
    ]
    .into_iter()
    .fold(
        h_flex().items_center().gap_1(),
        |row, (key, label, action, how, tip)| {
            let reason = nav_state::disabled_reason(&state, action);
            let rid = sel_id.clone().unwrap_or_default();
            row.child(
                Button::new(format!("reorder-{key}"))
                    .small()
                    .outline()
                    .label(label)
                    .disabled(reason.is_some())
                    .tooltip(reason.unwrap_or(tip))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.reorder_rule(&rid, how, cx);
                    })),
            )
        },
    );
    let preview = Button::new("toggle-rule-preview")
        .small()
        .outline()
        .label(if screen.preview {
            "收起试算"
        } else {
            "规则试算"
        })
        .on_click(cx.listener(|this, _, _, cx| {
            this.rule_screen.preview = !this.rule_screen.preview;
            this.confirm = None;
            cx.notify();
        }));
    let first_line = h_flex()
        .items_center()
        .justify_between()
        .gap_2()
        .flex_wrap()
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(row_actions)
                .child(reorder),
        )
        .child(
            h_flex()
                .items_center()
                .gap_1()
                .child(template::menu(app, cx))
                .child(preview)
                .child(processes::read_button(app, cx)),
        );

    // ---- Row 3: visible range + pager. ----
    let page_size = filter::page_size(app.rule_screen.style);
    let first = if total == 0 {
        0
    } else {
        page_index * page_size + 1
    };
    let last = (page_index * page_size + page_size).min(total);
    let third_line = h_flex()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(hint(format!("共 {total} 条 · 显示 {first}–{last}"), cx))
        .child(pager_sized(
            "rules",
            total,
            page_index,
            page_size,
            |app, index| {
                app.rule_page = index;
                app.confirm = None;
                app.rule_screen.selected = None;
            },
            cx,
        ));

    let mut panel = card(cx)
        .gap_2()
        .child(first_line)
        .child(filters::row(app, cx))
        .child(third_line);
    if let Some(strip) = actions::delete_confirm_strip(app, cx) {
        panel = panel.child(strip);
    }
    panel
}
