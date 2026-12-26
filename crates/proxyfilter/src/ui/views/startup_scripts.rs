//! Startup scripts management page under the Tools tab.
mod state;

use crate::core::startup_scripts::{ScriptRunResult, ScriptShell, StartupScript, MAX_SCRIPTS};
use crate::i18n::startup_scripts as tr;
use crate::ui::components::{card, hint, horizontal_rule, section_header, setting_switch_row};
use crate::ui::palette;
use crate::ui::tokens::{BODY, CAPTION, ROW_RADIUS};
use crate::ui::widgets::control::{self, refresh_button, ControlExt};
use crate::ui::widgets::pill::{position_badge, semantic_badge, tag_pill, TagTone};
use crate::ui::widgets::prose::prose;
use crate::ui::widgets::reorder;
use crate::ui::widgets::segmented::segmented_wrap;
use crate::ui::{Confirm, NavTab, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    input::Editor,
    scroll::ScrollableElement,
    switch::Switch,
    theme::ActiveTheme,
    v_flex, Disableable, Icon, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

pub(in crate::ui) use state::State;

fn shell_label(shell: ScriptShell) -> &'static str {
    match shell {
        ScriptShell::Auto => tr::shell_auto(),
        ScriptShell::PowerShell => tr::shell_powershell(),
        ScriptShell::Cmd => tr::shell_cmd(),
        ScriptShell::Sh => tr::shell_sh(),
        ScriptShell::Bash => tr::shell_bash(),
    }
}

fn platform_privilege_note() -> &'static str {
    if crate::core::os_is("windows") {
        tr::privilege_windows()
    } else if crate::core::os_is("macos") {
        tr::privilege_macos()
    } else {
        tr::privilege_linux()
    }
}

fn result_badge(result: &ScriptRunResult, cx: &App) -> Div {
    let theme = cx.theme();
    if result.timed_out {
        semantic_badge(tr::last_timeout(result.duration_ms), theme.warning, cx)
    } else if result.error.is_some() {
        semantic_badge(tr::last_error(), theme.danger, cx)
    } else if let Some(code) = result.exit_code {
        let color = if code == 0 {
            theme.success
        } else {
            theme.danger
        };
        semantic_badge(tr::last_ok(code, result.duration_ms), color, cx)
    } else {
        semantic_badge(tr::last_error(), theme.danger, cx)
    }
}

pub(in crate::ui) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let mut page = v_flex()
        .w_full()
        .min_w_0()
        .gap_3()
        .child(boot_status_card(app, cx))
        .child(master_switch_card(app, cx))
        .child(scripts_list_card(app, cx));

    if let Some(draft) = &app.startup_scripts.draft {
        page = page.child(editor_card(app, draft, cx));
    }
    if let Some(run) = &app.startup_scripts.test_run {
        page = page.child(output_card(run, cx));
    }
    page
}

fn boot_status_card(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let theme = cx.theme();
    let boot_on = app.startup_scripts.boot_enabled;
    let desktop_on = app.autostart;
    let (badge_text, badge_color, detail_text, icon) = if boot_on {
        (
            tr::boot_enabled_badge(),
            theme.success,
            tr::boot_enabled_detail(),
            AssetIcon::ShieldCheck,
        )
    } else if desktop_on {
        (
            tr::boot_desktop_only_badge(),
            theme.warning,
            tr::boot_desktop_only_detail(),
            AssetIcon::ShieldAlert,
        )
    } else {
        (
            tr::boot_disabled_badge(),
            theme.muted_foreground,
            tr::boot_disabled_detail(),
            AssetIcon::ShieldAlert,
        )
    };

    let mut actions = h_flex().flex_wrap().items_center().gap_2();
    if !boot_on {
        actions = actions.child(
            Button::new("startup-scripts-enable-boot")
                .primary()
                .icon(AssetIcon::ShieldCheck)
                .text_label(tr::enable_boot_service())
                .disabled(app.service_pending)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.set_boot_start(true, window, cx);
                })),
        );
    }
    actions = actions.child(
        Button::new("startup-scripts-open-settings")
            .icon(AssetIcon::Settings)
            .text_label(tr::open_settings())
            .on_click(cx.listener(|this, _, _, cx| {
                this.navigate(NavTab::Settings);
                cx.notify();
            })),
    );

    card(cx)
        .gap_2()
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap_2()
                .child(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .child(Icon::new(icon).with_size(px(16.)).text_color(badge_color))
                        .child(
                            div()
                                .text_size(BODY)
                                .font_semibold()
                                .text_color(theme.foreground)
                                .child(tr::boot_card_title()),
                        )
                        .child(semantic_badge(badge_text, badge_color, cx)),
                )
                .child(actions),
        )
        .child(hint(detail_text, cx))
        .child(hint(platform_privilege_note(), cx))
        .when(
            boot_on && app.startup_scripts.boot_pending_changes,
            |this| this.child(pending_row(app, cx)),
        )
}

/// The service runs the copies made at install; offer to make them again.
fn pending_row(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let theme = cx.theme();
    // Windows asks for administrator rights itself; elsewhere a standard
    // session copies the command.
    let command = (!crate::core::os_is("windows") && !app.elevated)
        .then(|| crate::service::manual_install_command(&app.core.data_dir))
        .flatten();
    let action = match command {
        Some(command) => Button::new("startup-scripts-copy-apply")
            .icon(AssetIcon::Copy)
            .text_label(crate::i18n::settings::service_copy_command())
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(command.clone()));
                this.message(crate::i18n::settings::service_command_copied());
                cx.notify();
            })),
        None => Button::new("startup-scripts-apply")
            .icon(AssetIcon::ShieldCheck)
            .text_label(tr::boot_apply())
            .disabled(app.service_pending)
            .on_click(cx.listener(|this, _, window, cx| {
                this.enable_boot_service(window, cx);
            })),
    };
    h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w(px(200.))
                .text_size(CAPTION)
                .text_color(theme.warning)
                .child(prose(tr::boot_apply_hint())),
        )
        .child(action)
}

fn master_switch_card(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let entity = cx.entity().downgrade();
    card(cx).child(setting_switch_row(
        "startup-scripts-master",
        tr::master_title(),
        tr::master_detail(),
        app.startup_scripts.config.enabled,
        move |checked, _, cx| {
            let checked = *checked;
            let _ = entity.update(cx, |this, cx| {
                this.toggle_startup_scripts_master(checked, cx);
            });
        },
        cx,
    ))
}

fn scripts_list_card(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let theme = cx.theme();
    let cfg = &app.startup_scripts.config;
    let count_badge = tag_pill(
        tr::scripts_count(cfg.items.len(), MAX_SCRIPTS),
        TagTone::Neutral,
        cx,
    );
    let busy = app.startup_scripts.saving || app.startup_scripts.loading;

    let toolbar = h_flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(count_badge)
        .child(refresh_button(
            "startup-scripts-reload-spin",
            Button::new("startup-scripts-reload")
                .icon(AssetIcon::RefreshCw)
                .tooltip(tr::reload())
                .accessibility_label(tr::reload())
                .disabled(busy),
            cx.listener(|this, _, _, cx| this.reload_startup_scripts(cx)),
            AssetIcon::RefreshCw,
            busy,
            cx,
        ))
        .child(
            Button::new("startup-scripts-add")
                .primary()
                .icon(IconName::Plus)
                .text_label(tr::add_script())
                .disabled(busy || cfg.items.len() >= MAX_SCRIPTS)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_new_startup_script(window, cx);
                })),
        );

    let mut container = card(cx).gap_2p5().child(section_header(
        tr::scripts_title(),
        tr::page_subtitle(),
        Some(toolbar.into_any_element()),
        cx,
    ));

    if let Some(err) = &app.startup_scripts.load_error {
        container = container.child(
            div()
                .text_size(CAPTION)
                .text_color(theme.danger)
                .child(prose(err.clone())),
        );
    }

    if cfg.items.is_empty() {
        container = container.child(empty_state(cx));
    } else {
        let total = cfg.items.len();
        if total > 1 {
            container = container.child(reorder::reorder_hint(
                crate::i18n::common::drag_reorder(),
                cx,
            ));
        }
        let rows = v_flex().w_full().min_w_0().gap_2().children(
            cfg.items
                .iter()
                .enumerate()
                .map(|(idx, item)| script_row(app, item, idx, total, cx)),
        );
        container = container.child(rows);
    }
    container
}

fn empty_state(cx: &mut Context<ProxyFilterApp>) -> Div {
    let theme = cx.theme();
    v_flex()
        .w_full()
        .min_w_0()
        .py_6()
        .px_4()
        .items_center()
        .justify_center()
        .gap_2()
        .rounded(ROW_RADIUS)
        .bg(palette::track(cx))
        .border_1()
        .border_color(theme.border)
        .child(
            Icon::new(AssetIcon::SquareTerminal)
                .with_size(px(28.))
                .text_color(theme.muted_foreground),
        )
        .child(
            div()
                .text_size(BODY)
                .font_medium()
                .text_color(theme.foreground)
                .child(tr::empty_title()),
        )
        .child(div().max_w(px(420.)).child(hint(tr::empty_hint(), cx)))
        .child(
            Button::new("startup-scripts-empty-add")
                .primary()
                .icon(IconName::Plus)
                .text_label(tr::add_script())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_new_startup_script(window, cx);
                })),
        )
}

fn script_row(
    app: &ProxyFilterApp,
    script: &StartupScript,
    index: usize,
    total: usize,
    cx: &mut Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let theme = cx.theme();
    let id = script.id.clone();
    let busy = app.startup_scripts.saving || app.startup_scripts.loading;
    let is_running = app.startup_scripts.is_running_script(&id);
    let any_running = app.startup_scripts.any_test_running();
    let last_result = app.startup_scripts.last_result_for(&id);
    let entity = cx.entity().downgrade();
    let toggle_id = id.clone();

    let info = v_flex()
        .flex_1()
        .min_w(px(180.))
        .gap_1()
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(BODY)
                        .font_medium()
                        .text_color(if script.enabled {
                            theme.foreground
                        } else {
                            theme.muted_foreground
                        })
                        .child(script.name.clone()),
                )
                .child(tag_pill(shell_label(script.shell), TagTone::Accent, cx))
                .when(!script.enabled, |row| {
                    row.child(tag_pill(tr::status_disabled(), TagTone::Neutral, cx))
                })
                .when_some(last_result.as_ref(), |row, res| {
                    row.child(result_badge(res, cx))
                }),
        )
        .child(hint(
            tr::meta_summary(script.delay_secs, script.timeout_secs),
            cx,
        ));

    let id_run = id.clone();
    let id_edit = id.clone();
    let id_del = id.clone();

    let controls = reorder::shield(
        h_flex()
            .flex_wrap()
            .flex_shrink_0()
            .items_center()
            .gap_1()
            .child(
                Button::new(("startup-script-run", index))
                    .dense()
                    .icon(AssetIcon::Play)
                    .text_label(if is_running {
                        tr::running()
                    } else {
                        tr::test_run()
                    })
                    .disabled(any_running)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.test_run_startup_script_item(id_run.clone(), cx);
                    })),
            )
            .child(
                Button::new(("startup-script-edit", index))
                    .dense()
                    .ghost()
                    .icon(AssetIcon::SquarePen)
                    .tooltip(tr::edit())
                    .accessibility_label(tr::edit())
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_edit_startup_script(id_edit.clone(), window, cx);
                    })),
            )
            .child(
                Button::new(("startup-script-delete", index))
                    .dense()
                    .ghost()
                    .icon(AssetIcon::Trash)
                    .tooltip(tr::delete())
                    .accessibility_label(tr::delete())
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.confirm = Some(Confirm::DeleteStartupScript(id_del.clone()));
                        cx.notify();
                    })),
            ),
    );

    let kb_reorder_hint = format!(
        "{} · Ctrl+↑ {}, Ctrl+↓ {}",
        crate::i18n::common::drag_reorder(),
        tr::move_up(),
        tr::move_down()
    );
    let can_reorder = total > 1 && !busy;
    let row = h_flex()
        .id(("startup-script-row", index))
        .tab_index(0)
        .focus_visible(|s| s.border_1().border_color(theme.ring))
        .when(total > 1, |el| el.aria_description(kb_reorder_hint))
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
            if this.startup_scripts.saving || this.startup_scripts.loading {
                return;
            }
            let Some(step) = reorder::step_from(event, cx) else {
                return;
            };
            let len = this.startup_scripts.config.items.len();
            let target = match step {
                reorder::Step::Up if index > 0 => Some(index - 1),
                reorder::Step::Down if index + 1 < len => Some(index + 1),
                _ => None,
            };
            if let Some(to) = target {
                this.reorder_startup_script(index, to, cx);
                cx.stop_propagation();
            }
        }))
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2p5()
        .p_2p5()
        .rounded(ROW_RADIUS)
        .bg(palette::track(cx))
        .border_1()
        .border_color(theme.border)
        .child(
            h_flex()
                .flex_1()
                .min_w(px(220.))
                .items_center()
                .gap_2()
                .when(total > 1, |r| r.child(reorder::grip(cx)))
                .child(position_badge(index + 1, cx))
                .child(reorder::shield(
                    Switch::new(("startup-script-toggle", index))
                        .accessibility_label(tr::toggle_script_label(&script.name))
                        .checked(script.enabled)
                        .disabled(busy)
                        .on_change(move |checked, _, cx| {
                            let checked = *checked;
                            let id = toggle_id.clone();
                            let _ = entity.update(cx, |this, cx| {
                                this.toggle_startup_script_item(id, checked, cx);
                            });
                        }),
                ))
                .child(info),
        )
        .child(controls);

    if can_reorder {
        reorder::attach(
            row,
            reorder::DragItem {
                scope: "startup-scripts",
                from: index,
                label: script.name.clone().into(),
                width: px(360.),
            },
            cx,
            |this: &mut ProxyFilterApp, from, to, cx| {
                this.reorder_startup_script(from, to, cx);
            },
        )
    } else {
        row
    }
}

fn editor_card(
    app: &ProxyFilterApp,
    draft: &state::Draft,
    cx: &mut Context<ProxyFilterApp>,
) -> Div {
    let theme = cx.theme();
    let title = if draft.editing_id.is_some() {
        tr::editor_edit_title()
    } else {
        tr::editor_new_title()
    };
    let shell_options: Vec<(ScriptShell, &'static str)> = ScriptShell::ALL
        .into_iter()
        .map(|s| (s, shell_label(s)))
        .collect();
    let any_running = app.startup_scripts.any_test_running();
    let busy = app.startup_scripts.saving;

    let name_field = v_flex()
        .flex_1()
        .min_w(px(200.))
        .gap_1()
        .child(
            div()
                .text_size(CAPTION)
                .font_medium()
                .child(tr::field_name()),
        )
        .child(control::input(&draft.name.entity(), tr::field_name()));

    let workdir_field = v_flex()
        .flex_1()
        .min_w(px(200.))
        .gap_1()
        .child(
            div()
                .text_size(CAPTION)
                .font_medium()
                .child(tr::field_working_dir()),
        )
        .child(control::input(
            &draft.working_dir.entity(),
            tr::field_working_dir(),
        ));

    let delay_field = v_flex()
        .w(px(140.))
        .flex_shrink_0()
        .gap_1()
        .child(
            div()
                .text_size(CAPTION)
                .font_medium()
                .child(tr::field_delay()),
        )
        .child(control::input(&draft.delay.entity(), tr::field_delay()));

    let timeout_field = v_flex()
        .w(px(140.))
        .flex_shrink_0()
        .gap_1()
        .child(
            div()
                .text_size(CAPTION)
                .font_medium()
                .child(tr::field_timeout()),
        )
        .child(control::input(&draft.timeout.entity(), tr::field_timeout()));

    let shell_picker = v_flex()
        .min_w_0()
        .gap_1()
        .child(
            div()
                .text_size(CAPTION)
                .font_medium()
                .child(tr::field_shell()),
        )
        .child(segmented_wrap(
            "startup-script-shell",
            &shell_options,
            draft.shell,
            |app, shell, _, cx| app.set_startup_script_draft_shell(shell, cx),
            cx,
        ));

    let editor_box = div()
        .w_full()
        .min_w_0()
        .h(px(200.))
        .on_mouse_down_out({
            let ed = draft.editor.clone();
            move |_, window, cx| {
                if ed.read(cx).focus_handle(cx).is_focused(window) {
                    window.blur(cx);
                }
            }
        })
        .child(Editor::new(&draft.editor).h(relative(1.)).w_full().small());

    let footer = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            h_flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    Button::new("startup-script-save")
                        .primary()
                        .text_label(tr::save())
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.save_startup_script_draft(cx);
                        })),
                )
                .child(
                    Button::new("startup-script-test-draft")
                        .icon(AssetIcon::Play)
                        .text_label(if any_running {
                            tr::running()
                        } else {
                            tr::test_run()
                        })
                        .disabled(any_running)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.test_run_startup_script_draft(cx);
                        })),
                ),
        )
        .child(
            Button::new("startup-script-cancel")
                .ghost()
                .text_label(tr::cancel())
                .disabled(busy)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.cancel_startup_script_draft(cx);
                })),
        );

    card(cx)
        .gap_3()
        .child(section_header(title, tr::field_content(), None, cx))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap_3()
                .child(name_field)
                .child(workdir_field),
        )
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_end()
                .gap_3()
                .child(shell_picker)
                .child(delay_field)
                .child(timeout_field),
        )
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap_1()
                .child(
                    div()
                        .text_size(CAPTION)
                        .font_medium()
                        .child(tr::field_content()),
                )
                .child(editor_box),
        )
        .when_some(draft.error.as_ref(), |col, msg| {
            col.child(
                div()
                    .text_size(CAPTION)
                    .text_color(theme.danger)
                    .child(prose(msg.clone())),
            )
        })
        .child(horizontal_rule(cx))
        .child(footer)
}

fn stream_box(id: &'static str, label: &'static str, content: &str, cx: &App) -> Div {
    let theme = cx.theme();
    let display = if content.is_empty() {
        tr::no_output().to_owned()
    } else {
        content.to_owned()
    };
    let color = if content.is_empty() {
        theme.muted_foreground
    } else {
        theme.foreground
    };
    v_flex()
        .w_full()
        .min_w_0()
        .gap_1()
        .child(div().text_size(CAPTION).font_medium().child(label))
        .child(
            div()
                .id(id)
                .w_full()
                .min_w_0()
                .max_h(px(180.))
                .overflow_y_scrollbar()
                .p_2p5()
                .rounded(ROW_RADIUS)
                .bg(palette::track(cx))
                .border_1()
                .border_color(theme.border)
                .text_size(CAPTION)
                .text_color(color)
                .child(prose(display)),
        )
}

fn output_card(run: &state::TestRun, cx: &mut Context<ProxyFilterApp>) -> Div {
    let theme = cx.theme();
    let badge = if run.running {
        semantic_badge(tr::running(), theme.info, cx)
    } else if let Some(res) = &run.result {
        result_badge(res, cx)
    } else {
        semantic_badge(tr::running(), theme.info, cx)
    };
    let header = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            h_flex()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_size(BODY)
                        .font_semibold()
                        .child(tr::output_title()),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(CAPTION)
                        .text_color(theme.muted_foreground)
                        .child(run.script_name.clone()),
                )
                .child(badge),
        )
        .child(
            Button::new("startup-script-close-output")
                .dense()
                .ghost()
                .icon(IconName::Close)
                .tooltip(tr::close_output())
                .accessibility_label(tr::close_output())
                .disabled(run.running)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.dismiss_startup_script_output(cx);
                })),
        );

    let mut box_card = card(cx).gap_2().child(header);
    if let Some(res) = &run.result {
        if let Some(err) = &res.error {
            box_card = box_card.child(
                div()
                    .text_size(CAPTION)
                    .text_color(theme.danger)
                    .child(prose(err.clone())),
            );
        }
        box_card = box_card
            .child(stream_box(
                "startup-script-stdout",
                tr::stdout_label(),
                &res.stdout,
                cx,
            ))
            .child(stream_box(
                "startup-script-stderr",
                tr::stderr_label(),
                &res.stderr,
                cx,
            ));
    }
    box_card
}
