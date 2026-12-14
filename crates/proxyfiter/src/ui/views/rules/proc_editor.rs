//! Editor-side process panel: the same batch as the list page, but rows are
//! checkbox multi-selects and 【加入应用程序】 appends filenames to the
//! draft's apps field through the shared `;` codec (duplicates skipped).
use super::pickers::proc_rows;
use super::processes::{close_button, omitted_hint, proc_view, search_input};
use crate::i18n::rules::pickers as tr;
use crate::ui::{components::hint, controls::pager, ProxyFiterApp};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    h_flex,
    theme::ActiveTheme,
    v_flex, Disableable, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Returns `None` while the picker is closed; a busy read shows 读取中.
pub(super) fn editor_panel(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Option<Div> {
    let picker = &app.rule_screen.picker;
    if !picker.visible() {
        return None;
    }
    let controls = h_flex()
        .gap_2()
        .child(close_button("close-process-editor", cx));
    let mut panel = v_flex()
        .gap_2()
        .p_2()
        .rounded(px(6.))
        .border_1()
        .border_color(cx.theme().border)
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(hint(tr::add_from_processes(), cx).font_medium())
                .child(controls),
        );
    let Some(batch) = picker.batch.as_ref() else {
        return Some(panel.child(hint(tr::reading_processes(), cx)));
    };
    panel = panel.when_some(omitted_hint(app, cx), |panel, hint| panel.child(hint));
    if batch.items.is_empty() {
        return Some(panel.child(hint(tr::no_processes_available(), cx)));
    }
    let view = proc_view(app, cx);
    let rows = if view.total == 0 {
        panel = panel.child(hint(tr::no_matching_processes(), cx));
        Vec::new()
    } else {
        panel = panel.child(
            h_flex()
                .items_center()
                .gap_2()
                .child(search_input(app))
                .child(pager(
                    "processes-editor",
                    view.total,
                    picker.page,
                    |app, i| app.rule_screen.picker.page = i,
                    cx,
                )),
        );
        view.rows
    };
    let checked = picker.checked.len();
    Some(
        panel
            .children(rows.iter().map(|row| editor_row(app, row, cx)))
            .child(
                h_flex().items_center().justify_end().gap_2().child(
                    Button::new("proc-apply")
                        .small()
                        .primary()
                        .label(tr::added_apps(checked))
                        .disabled(checked == 0)
                        .on_click(cx.listener(|this, _, window, cx| {
                            let names = this.rule_screen.picker.checked.clone();
                            let count = names.len();
                            let mut ok = true;
                            if let Some(draft) = &this.rule {
                                ok = draft.apps.append_terms(&names, window, cx);
                            }
                            if ok {
                                this.message(tr::appended_processes(count));
                            } else {
                                this.error(tr::invalid_app_condition());
                            }
                            cx.notify();
                        })),
                ),
            ),
    )
}

fn editor_row(app: &ProxyFiterApp, row: &proc_rows::ProcRow, cx: &Context<ProxyFiterApp>) -> Div {
    let name = row.name.clone();
    let checked = app.rule_screen.picker.checked.iter().any(|n| n == &name);
    let entity = cx.entity().downgrade();
    let theme = cx.theme();
    let mut line = h_flex()
        .w_full()
        .items_center()
        .gap_2()
        .child(
            Checkbox::new(format!("proc-check-{}", row.name))
                .checked(checked)
                .on_change(move |value, _, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        if *value {
                            this.rule_screen.picker.checked.push(name.clone());
                        } else if let Some(at) = this
                            .rule_screen
                            .picker
                            .checked
                            .iter()
                            .position(|n| n == &name)
                        {
                            this.rule_screen.picker.checked.remove(at);
                        }
                        cx.notify();
                    });
                }),
        )
        .child(div().flex_1().min_w_0().truncate().child(row.name.clone()));
    if row.pids.len() > 1 {
        line = line.child(hint(format!("×{}", row.pids.len()), cx));
    } else {
        line = line.child(hint(format!("PID {}", row.pids[0]), cx));
    }
    if row.proxy_core {
        line = line.child(
            div()
                .text_xs()
                .px_1()
                .rounded(px(4.))
                .border_1()
                .border_color(theme.border)
                .text_color(theme.muted_foreground)
                .child(crate::i18n::rules::editor::proxy_core()),
        );
    }
    line
}
