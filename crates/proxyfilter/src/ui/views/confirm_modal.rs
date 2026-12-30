//! Centered modal dialog for all destructive/disruptive confirmation actions:
//! discarding unsaved editor changes, deleting rules/nodes/groups/profiles,
//! clearing logs, stopping the live listener, or switching elevated engines.
use crate::i18n::{
    common, engines as eng_tr, nodes as nodes_tr, profiles as prof_tr, rule_editor as re_tr,
    rules::actions as r_act_tr, settings as set_tr,
};
use crate::ui::controls::perform_delete;
use crate::ui::shell::overlay;
use crate::ui::views::engines::console::{self, InstallConsole, Outcome};
use crate::ui::views::engines::{Fix, InstallRequest};
use crate::ui::views::proxies::{batch::delete_blockers, confirm::reference_list};
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::prose::prose;
use crate::ui::widgets::resizable::{self, Spec};
use crate::ui::{palette, tokens, Confirm, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    scroll::ScrollableElement,
    theme::ActiveTheme,
    v_flex, Disableable, Icon, IconName, Sizable, StyledExt,
};
use gpui_kit::*;
use proxyfilter_core::EngineMode;
use proxyfilter_engine::driver_policy::{DriverBlocks, MemoryIntegrity};

#[derive(Clone, Copy)]
enum Tone {
    /// Progress of something already agreed to.
    Info,
    Warning,
    Danger,
}

fn dismiss_backdrop(
    cx: &Context<ProxyFilterApp>,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    let weak = cx.weak_entity();
    move |_, _, cx| {
        let _ = weak.update(cx, |this, cx| {
            this.dismiss_confirm();
            cx.notify();
        });
    }
}

const CONFIRM: Spec = Spec::small("confirm", 440.);
const ELEVATE: Spec = Spec::small("elevate", 480.);
const INSTALL: Spec = Spec::small("install-console", 620.);

/// A node, group or chain that something still points at is not offered for
/// deletion: the dialog names who uses it, so it can be changed there first.
fn in_use_modal(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Option<Stateful<Div>> {
    let id = match &app.confirm {
        Some(Confirm::DeleteNode(id) | Confirm::DeleteGroup(id) | Confirm::DeleteChain(id)) => id,
        _ => return None,
    };
    let blockers = delete_blockers(&app.core.config.read(), std::slice::from_ref(id));
    if blockers.is_empty() {
        return None;
    }
    Some(sized_modal(
        app,
        "confirm-delete-in-use-modal",
        Tone::Warning,
        nodes_tr::blocked_delete_title(),
        nodes_tr::blocked_delete_hint(),
        Some(reference_list(&blockers, cx).into_any_element()),
        CONFIRM,
        h_flex().justify_end().child(
            Button::new("confirm-delete-in-use-close")
                .text_label(common::close())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm = None;
                    cx.notify();
                })),
        ),
        dismiss_backdrop(cx),
        cx,
    ))
}

pub(crate) fn render(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Option<Stateful<Div>> {
    if let Some(modal) = in_use_modal(app, cx) {
        return Some(modal);
    }
    match &app.confirm {
        Some(Confirm::DiscardRule) => Some(modal_frame(
            app,
            "confirm-discard-rule-modal",
            Tone::Danger,
            re_tr::discard_title(),
            re_tr::discard_warning(),
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("confirm-discard-rule-cancel")
                        .text_label(re_tr::continue_edit())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("confirm-discard-rule-yes")
                        .danger()
                        .text_label(re_tr::confirm_discard())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            this.close_rule_editor();
                            this.message(re_tr::discarded());
                            cx.notify();
                        })),
                ),
            dismiss_backdrop(cx),
            cx,
        )),
        Some(Confirm::DiscardNode) => Some(modal_frame(
            app,
            "confirm-discard-node-modal",
            Tone::Danger,
            nodes_tr::discard_node_title(),
            nodes_tr::discard_warning(),
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("confirm-discard-node-cancel")
                        .text_label(re_tr::continue_edit())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("confirm-discard-node-yes")
                        .danger()
                        .text_label(re_tr::confirm_discard())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            this.node = None;
                            this.interfaces = None;
                            cx.notify();
                        })),
                ),
            dismiss_backdrop(cx),
            cx,
        )),
        Some(Confirm::DiscardGroup) => Some(modal_frame(
            app,
            "confirm-discard-group-modal",
            Tone::Danger,
            nodes_tr::discard_group_title(),
            nodes_tr::discard_warning(),
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("confirm-discard-group-cancel")
                        .text_label(re_tr::continue_edit())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("confirm-discard-group-yes")
                        .danger()
                        .text_label(re_tr::confirm_discard())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            this.group = None;
                            this.interfaces = None;
                            cx.notify();
                        })),
                ),
            dismiss_backdrop(cx),
            cx,
        )),
        Some(Confirm::DiscardChain) => Some(modal_frame(
            app,
            "confirm-discard-chain-modal",
            Tone::Danger,
            crate::i18n::chains::discard_title(),
            nodes_tr::discard_warning(),
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("confirm-discard-chain-cancel")
                        .text_label(re_tr::continue_edit())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("confirm-discard-chain-yes")
                        .danger()
                        .text_label(re_tr::confirm_discard())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            this.chain = None;
                            cx.notify();
                        })),
                ),
            dismiss_backdrop(cx),
            cx,
        )),
        Some(Confirm::DiscardTun) => Some(modal_frame(
            app,
            "confirm-discard-tun-modal",
            Tone::Danger,
            crate::i18n::tun_modal::modal_title(),
            nodes_tr::discard_warning(),
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("confirm-discard-tun-cancel")
                        .text_label(re_tr::continue_edit())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("confirm-discard-tun-yes")
                        .danger()
                        .text_label(re_tr::confirm_discard())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            this.tun_modal = None;
                            cx.notify();
                        })),
                ),
            dismiss_backdrop(cx),
            cx,
        )),
        Some(Confirm::DiscardBatchIo) => Some(modal_frame(
            app,
            "confirm-discard-batch-io-modal",
            Tone::Danger,
            prof_tr::discard_title(),
            prof_tr::discard_warning(),
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("confirm-discard-batch-io-cancel")
                        .text_label(re_tr::continue_edit())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("confirm-discard-batch-io-yes")
                        .danger()
                        .text_label(re_tr::confirm_discard())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            this.batch_io = None;
                            cx.notify();
                        })),
                ),
            dismiss_backdrop(cx),
            cx,
        )),
        Some(Confirm::DiscardProfile(next_target)) => {
            let next_target = next_target.clone();
            Some(modal_frame(
            app,
                "confirm-discard-profile-modal",
                Tone::Danger,
                prof_tr::discard_title(),
                prof_tr::discard_warning(),
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("confirm-discard-profile-cancel")
                            .text_label(re_tr::continue_edit())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.confirm = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("confirm-discard-profile-yes")
                            .danger()
                            .text_label(re_tr::confirm_discard())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.confirm = None;
                                if this.profile_modal.as_ref().is_some_and(|m| m.busy) {
                                    cx.notify();
                                    return;
                                }
                                if let Some(target) = &next_target {
                                    let id_opt = match target {
                                        crate::ui::views::profiles::modal::ModalTarget::LiveRouting => {
                                            None
                                        }
                                        crate::ui::views::profiles::modal::ModalTarget::SavedProfile {
                                            id,
                                            ..
                                        } => Some(id.as_str()),
                                    };
                                    match this.core.read_profile_toml(id_opt) {
                                        Ok(raw) => {
                                            if let Some(m) = &mut this.profile_modal {
                                                m.load_text(target.clone(), raw, window, cx);
                                            }
                                        }
                                        Err(err) => this.problem(&err),
                                    }
                                } else {
                                    this.profile_modal = None;
                                    this.profile_form = None;
                                }
                                cx.notify();
                            })),
                    ),
                dismiss_backdrop(cx),
                cx,
            ))
        }
        Some(Confirm::DeleteRule(id)) => {
            let name = app
                .core
                .config
                .read()
                .rules
                .iter()
                .find(|r| &r.id == id)
                .map(|r| r.name.clone())
                .unwrap_or_else(|| id.clone());
            let item = Confirm::DeleteRule(id.clone());
            Some(delete_modal(
                app,
                "confirm-delete-rule-modal",
                r_act_tr::delete_title(),
                r_act_tr::confirm_delete_rule(name),
                r_act_tr::confirm_delete(),
                item,
                cx,
            ))
        }
        Some(Confirm::DeleteNode(id)) => {
            let name = app
                .core
                .config
                .read()
                .proxies
                .iter()
                .find(|n| &n.id == id)
                .map(|n| n.name.clone())
                .unwrap_or_else(|| id.clone());
            let item = Confirm::DeleteNode(id.clone());
            Some(delete_modal(
                app,
                "confirm-delete-node-modal",
                nodes_tr::delete_node_title(),
                nodes_tr::confirm_delete_named(name),
                nodes_tr::confirm_delete(),
                item,
                cx,
            ))
        }
        Some(Confirm::DeleteGroup(id)) => {
            let name = app
                .core
                .config
                .read()
                .proxy_groups
                .iter()
                .find(|g| &g.id == id)
                .map(|g| g.name.clone())
                .unwrap_or_else(|| id.clone());
            let item = Confirm::DeleteGroup(id.clone());
            Some(delete_modal(
                app,
                "confirm-delete-group-modal",
                nodes_tr::delete_group_title(),
                nodes_tr::confirm_delete_named(name),
                nodes_tr::confirm_delete(),
                item,
                cx,
            ))
        }
        Some(Confirm::DeleteChain(id)) => {
            let name = app
                .core
                .config
                .read()
                .proxy_chains
                .iter()
                .find(|c| &c.id == id)
                .map(|c| c.name.clone())
                .unwrap_or_else(|| id.clone());
            let item = Confirm::DeleteChain(id.clone());
            Some(delete_modal(
                app,
                "confirm-delete-chain-modal",
                crate::i18n::chains::delete_title(),
                nodes_tr::confirm_delete_named(name),
                nodes_tr::confirm_delete(),
                item,
                cx,
            ))
        }
        Some(Confirm::DeleteProfile(id)) => {
            let name = app
                .profiles_cache
                .list()
                .and_then(|list| list.iter().find(|p| &p.id == id))
                .map(|p| p.name.clone())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| id.clone());
            let item = Confirm::DeleteProfile(id.clone());
            Some(delete_modal(
                app,
                "confirm-delete-profile-modal",
                prof_tr::delete_title(),
                prof_tr::confirm_delete_named(name),
                prof_tr::confirm_delete(),
                item,
                cx,
            ))
        }
        Some(Confirm::DeleteStartupScript(id)) => {
            let name = app
                .startup_scripts
                .script_name(id)
                .unwrap_or_else(|| id.clone());
            let item = Confirm::DeleteStartupScript(id.clone());
            Some(delete_modal(
                app,
                "confirm-delete-startup-script-modal",
                crate::i18n::startup_scripts::delete(),
                nodes_tr::confirm_delete_named(name),
                common::delete(),
                item,
                cx,
            ))
        }
        Some(Confirm::StopProcess { pid, name, path }) => {
            let (pid, name, path) = (*pid, name.clone(), path.clone());
            Some(modal_frame(
                app,
                "confirm-stop-process-modal",
                Tone::Danger,
                crate::i18n::desk::stop_process(),
                crate::i18n::desk::stop_process_warning(&name, pid),
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("confirm-stop-process-cancel")
                            .text_label(common::cancel())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.confirm = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("confirm-stop-process-yes")
                            .danger()
                            .icon(gpui_kit::assets::IconName::Power)
                            .text_label(crate::i18n::desk::stop_process())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.confirm = None;
                                super::connections::picks::perform_process_action(
                                    this,
                                    pid,
                                    name.clone(),
                                    path.clone(),
                                    false,
                                    cx,
                                );
                                cx.notify();
                            })),
                    ),
                dismiss_backdrop(cx),
                cx,
            ))
        }
        Some(Confirm::RestartProcess { pid, name, path }) => {
            let (pid, name, path) = (*pid, name.clone(), path.clone());
            Some(modal_frame(
                app,
                "confirm-restart-process-modal",
                Tone::Warning,
                crate::i18n::desk::restart_process(),
                crate::i18n::desk::restart_process_warning(&name, pid),
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("confirm-restart-process-cancel")
                            .text_label(common::cancel())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.confirm = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("confirm-restart-process-yes")
                            .primary()
                            .icon(gpui_kit::assets::IconName::RefreshCw)
                            .text_label(crate::i18n::desk::restart_process())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.confirm = None;
                                super::connections::picks::perform_process_action(
                                    this,
                                    pid,
                                    name.clone(),
                                    path.clone(),
                                    true,
                                    cx,
                                );
                                cx.notify();
                            })),
                    ),
                dismiss_backdrop(cx),
                cx,
            ))
        }
        Some(Confirm::ClearLogs) => Some(modal_frame(
            app,
            "confirm-clear-logs-modal",
            Tone::Danger,
            set_tr::clear_logs(),
            set_tr::clear_logs_warning(),
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("confirm-clear-logs-cancel")
                        .text_label(common::cancel())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("confirm-clear-logs-yes")
                        .danger()
                        .text_label(set_tr::confirm_clear_logs())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.confirm = None;
                            this.clear_logs(window, cx);
                            cx.notify();
                        })),
                ),
            dismiss_backdrop(cx),
            cx,
        )),
        Some(Confirm::Engine(review)) => {
            let warning = super::engines::review_warning(review)?;
            let (title, danger, actions) = super::engines::confirm_modal_actions(review, cx);
            let close_on_backdrop = super::engines::cancel_listener(cx);
            Some(modal_frame(
                app,
                "confirm-engine-modal",
                if danger { Tone::Danger } else { Tone::Warning },
                title,
                warning,
                actions,
                close_on_backdrop,
                cx,
            ))
        }
        Some(Confirm::ExportPlaintextFile) => Some(modal_frame(
            app,
            "confirm-export-plaintext-modal",
            Tone::Warning,
            crate::i18n::encryption::export_warning_title(),
            crate::i18n::encryption::export_warning_body(),
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("confirm-export-plaintext-cancel")
                        .text_label(crate::i18n::encryption::cancel())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("confirm-export-plaintext-yes")
                        .primary()
                        .text_label(crate::i18n::encryption::export_warning_confirm())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.confirm = None;
                            crate::ui::views::profiles::modal::save_editor_to_file(
                                this, window, cx,
                            );
                        })),
                ),
            dismiss_backdrop(cx),
            cx,
        )),
        Some(Confirm::CopyPlaintextToml) => Some(modal_frame(
            app,
            "confirm-copy-plaintext-modal",
            Tone::Warning,
            crate::i18n::encryption::copy_warning_title(),
            crate::i18n::encryption::copy_warning_body(),
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("confirm-copy-plaintext-cancel")
                        .text_label(crate::i18n::encryption::cancel())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("confirm-copy-plaintext-yes")
                        .primary()
                        .text_label(crate::i18n::encryption::copy_warning_confirm())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            if let Some(m) = &this.profile_modal {
                                let raw = m.editor.read(cx).value().to_string();
                                this.copy_text(Ok(raw), prof_tr::copied(), cx);
                            }
                            cx.notify();
                        })),
                ),
            dismiss_backdrop(cx),
            cx,
        )),
        Some(Confirm::CopyPlaintextBatch(kind)) => {
            let kind = *kind;
            Some(modal_frame(
                app,
                "confirm-copy-plaintext-batch-modal",
                Tone::Warning,
                crate::i18n::encryption::copy_warning_title(),
                crate::i18n::encryption::copy_warning_body(),
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("confirm-copy-plaintext-batch-cancel")
                            .text_label(crate::i18n::encryption::cancel())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.confirm = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("confirm-copy-plaintext-batch-yes")
                            .primary()
                            .text_label(crate::i18n::encryption::copy_warning_confirm())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.confirm = None;
                                super::batch_io::copy_now(this, kind, cx);
                            })),
                    ),
                dismiss_backdrop(cx),
                cx,
            ))
        }
        Some(Confirm::SavePlaintextBatch(kind)) => {
            let kind = *kind;
            Some(modal_frame(
                app,
                "confirm-save-plaintext-batch-modal",
                Tone::Warning,
                crate::i18n::encryption::export_warning_title(),
                crate::i18n::encryption::export_warning_body(),
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("confirm-save-plaintext-batch-cancel")
                            .text_label(crate::i18n::encryption::cancel())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.confirm = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("confirm-save-plaintext-batch-yes")
                            .primary()
                            .text_label(crate::i18n::encryption::export_warning_confirm())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.confirm = None;
                                super::batch_io::save_now(this, kind, window, cx);
                            })),
                    ),
                dismiss_backdrop(cx),
                cx,
            ))
        }
        Some(Confirm::ExportBundle) => Some(modal_frame(
            app,
            "confirm-export-bundle-modal",
            Tone::Warning,
            crate::i18n::encryption::export_warning_title(),
            crate::i18n::encryption::export_warning_body(),
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("confirm-export-bundle-cancel")
                        .text_label(crate::i18n::encryption::cancel())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("confirm-export-bundle-yes")
                        .primary()
                        .text_label(crate::i18n::encryption::export_warning_confirm())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.confirm = None;
                            super::settings::migrate::export(this, window, cx);
                        })),
                ),
            dismiss_backdrop(cx),
            cx,
        )),
        Some(Confirm::ImportBundle) => Some(modal_frame(
            app,
            "confirm-import-bundle-modal",
            Tone::Danger,
            crate::i18n::batch_io::all_confirm_title(),
            super::settings::migrate::review(app),
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("confirm-import-bundle-cancel")
                        .text_label(crate::i18n::encryption::cancel())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            this.pending_bundle = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("confirm-import-bundle-yes")
                        .danger()
                        .text_label(crate::i18n::batch_io::all_confirm_apply())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.confirm = None;
                            super::settings::migrate::apply(this, window, cx);
                            cx.notify();
                        })),
                ),
            dismiss_backdrop(cx),
            cx,
        )),
        Some(Confirm::InstallDependencies(request)) => Some(install_question(app, request, cx)),
        Some(Confirm::InstallNdis) => Some(modal_frame(
            app,
            "confirm-install-ndis-modal",
            Tone::Warning,
            eng_tr::ndis_title(),
            eng_tr::ndis_confirm().to_owned(),
            h_flex()
                .justify_end()
                .gap_2()
                .flex_wrap()
                .child(
                    Button::new("install-ndis-cancel")
                        .text_label(common::cancel())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("install-ndis-run")
                        .primary()
                        .text_label(eng_tr::ndis_install_switch())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.confirm = None;
                            this.install_ndis(window, cx);
                        })),
                ),
            dismiss_backdrop(cx),
            cx,
        )),
        Some(Confirm::DriverPolicy(blocks)) => Some(driver_policy_modal(app, *blocks, cx)),
        Some(Confirm::RestartWindows {
            memory_integrity_on,
        }) => Some(modal_frame(
            app,
            "confirm-restart-windows-modal",
            Tone::Warning,
            eng_tr::restart_title(),
            if *memory_integrity_on {
                eng_tr::restart_on()
            } else {
                eng_tr::restart_off()
            }
            .to_owned(),
            h_flex()
                .justify_end()
                .gap_2()
                .flex_wrap()
                .child(
                    Button::new("restart-windows-later")
                        .text_label(eng_tr::restart_later())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("restart-windows-now")
                        .primary()
                        .text_label(eng_tr::restart_now())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            this.restart_windows(cx);
                        })),
                ),
            dismiss_backdrop(cx),
            cx,
        )),
        Some(Confirm::InstallConsole) => app
            .install_console
            .as_ref()
            .map(|console| install_progress(app, console, cx)),
        Some(Confirm::InstallDrivers) => Some(modal_frame(
            app,
            "confirm-install-drivers-modal",
            Tone::Warning,
            eng_tr::drivers_title(),
            eng_tr::drivers_confirm().to_owned(),
            h_flex()
                .justify_end()
                .gap_2()
                .flex_wrap()
                .child(
                    Button::new("install-drivers-cancel")
                        .text_label(common::cancel())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("install-drivers-run")
                        .primary()
                        .text_label(eng_tr::install_btn())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            this.download_drivers_now(cx);
                        })),
                ),
            dismiss_backdrop(cx),
            cx,
        )),
        Some(Confirm::Elevate(modal)) => Some(elevation_modal(app, modal, cx)),
        None => None,
    }
}

/// Asks before installing. Without a way to get root here, the command is
/// shown in the terminal box to be copied.
fn install_question(
    app: &ProxyFilterApp,
    request: &InstallRequest,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let run = request.script_to_run();
    let manual = request.command().filter(|_| run.is_none());
    let mut actions = h_flex().justify_end().gap_2().flex_wrap().child(
        Button::new("install-deps-cancel")
            .text_label(common::cancel())
            .on_click(cx.listener(|this, _, _, cx| {
                this.confirm = None;
                cx.notify();
            })),
    );
    let body = manual.as_ref().map(|command| {
        let scroll = ScrollHandle::new();
        console::terminal("install-deps-command", command, &scroll, false, cx)
    });
    if let Some(command) = manual {
        actions = actions.child(
            Button::new("install-deps-copy")
                .primary()
                .icon(IconName::Copy)
                .text_label(eng_tr::deps_copy())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(command.clone()));
                    this.message(eng_tr::deps_copied());
                    cx.notify();
                })),
        );
    }
    if let Some(script) = run {
        actions = actions.child(
            Button::new("install-deps-run")
                .primary()
                .text_label(if request.elevated {
                    eng_tr::deps_install()
                } else {
                    eng_tr::deps_authorize()
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.confirm = None;
                    this.install_dependencies(script.clone(), cx);
                })),
        );
    }
    let spec = if body.is_some() { INSTALL } else { CONFIRM };
    sized_modal(
        app,
        "confirm-install-deps-modal",
        Tone::Warning,
        eng_tr::deps_title(),
        crate::ui::views::engines::dialog_text(request),
        body,
        spec,
        actions,
        dismiss_backdrop(cx),
        cx,
    )
}

/// Says what may be keeping the driver out. Only memory integrity has a
/// button, because it is the one setting that can be put back from here.
fn driver_policy_modal(
    app: &ProxyFilterApp,
    blocks: DriverBlocks,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let turn_off = !blocks.driver_policy && blocks.memory_integrity == MemoryIntegrity::On;
    let text = if blocks.driver_policy {
        eng_tr::policy_driver_policy()
    } else {
        match blocks.memory_integrity {
            MemoryIntegrity::On => eng_tr::policy_hvci(),
            MemoryIntegrity::Locked => eng_tr::policy_locked(),
            MemoryIntegrity::Managed => eng_tr::policy_managed(),
            MemoryIntegrity::Off => eng_tr::policy_unknown(),
        }
    };
    let switch = crate::ui::views::engines::quick_action(app, cx);
    let mut actions = h_flex().justify_end().gap_2().flex_wrap().child(
        Button::new("driver-policy-close")
            .text_label(common::cancel())
            .on_click(cx.listener(|this, _, _, cx| {
                this.confirm = None;
                cx.notify();
            })),
    );
    if turn_off {
        let elevated = app.host_env.is_elevated;
        actions = actions.child(
            Button::new("driver-policy-turn-off")
                .danger()
                .text_label(eng_tr::policy_turn_off())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.confirm = None;
                    if elevated {
                        this.set_memory_integrity(false, cx);
                    } else {
                        this.open_elevation_modal(
                            crate::elevation::ElevationTarget::ElevateOnly,
                            cx,
                        );
                    }
                })),
        );
    }
    actions = actions.child(
        Button::new("driver-policy-use-tun")
            .primary()
            .text_label(eng_tr::policy_use_tun())
            .on_click(move |_, window, cx| switch(Some(EngineMode::Tun), window, cx)),
    );
    modal_frame(
        app,
        "confirm-driver-policy-modal",
        Tone::Warning,
        eng_tr::policy_title(),
        text.to_owned(),
        actions,
        dismiss_backdrop(cx),
        cx,
    )
}

/// The running or finished install. Closing it leaves the install running.
fn install_progress(
    app: &ProxyFilterApp,
    console: &InstallConsole,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let kind = console.kind;
    let output = console.output.clone();
    let mut actions = h_flex().justify_end().gap_2().flex_wrap().child(
        Button::new("install-console-copy")
            .icon(IconName::Copy)
            .text_label(eng_tr::console_copy())
            .disabled(output.is_empty())
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(output.clone()));
                this.message(eng_tr::console_copied());
                cx.notify();
            })),
    );
    if matches!(console.outcome, Outcome::Denied | Outcome::Failed(_)) {
        actions = actions.child(
            Button::new("install-console-retry")
                .text_label(eng_tr::console_retry())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.confirm = Some(match kind {
                        Fix::Packages => Confirm::InstallDependencies(InstallRequest::new(
                            this.missing_deps.clone(),
                            this.host_env.is_elevated,
                        )),
                        Fix::Drivers => Confirm::InstallDrivers,
                        Fix::Ndis => Confirm::InstallNdis,
                    });
                    cx.notify();
                })),
        );
    }
    actions = actions.child(
        Button::new("install-console-close")
            .primary()
            .text_label(common::close())
            .on_click(cx.listener(|this, _, _, cx| {
                this.confirm = None;
                cx.notify();
            })),
    );
    let body = console::terminal(
        "install-console-output",
        &console.output,
        &console.scroll,
        true,
        cx,
    );
    sized_modal(
        app,
        "confirm-install-console-modal",
        if matches!(console.outcome, Outcome::Failed(_)) {
            Tone::Danger
        } else {
            Tone::Info
        },
        console.title(),
        console.status(),
        Some(body),
        INSTALL,
        actions,
        dismiss_backdrop(cx),
        cx,
    )
}

fn elevation_modal(
    app: &ProxyFilterApp,
    modal: &crate::elevation::ElevationModal,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    use crate::elevation::ElevationPhase;

    let theme = cx.theme().clone();
    let dark = theme.is_dark();
    let busy = modal.is_busy();

    let step_row = |label: &'static str, state: &'static str| -> Div {
        let (dot_color, text_color) = match state {
            "done" => (theme.success, theme.foreground),
            "active" => (theme.primary, theme.foreground),
            "error" => (theme.danger, theme.danger),
            _ => (theme.muted_foreground.opacity(0.45), theme.muted_foreground),
        };
        h_flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .w(px(8.))
                    .h(px(8.))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(dot_color),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(tokens::CAPTION)
                    .text_color(text_color)
                    .child(label),
            )
    };

    let (s1, s2, s3) = match &modal.phase {
        ElevationPhase::Ready => ("idle", "idle", "idle"),
        ElevationPhase::WaitingUac => ("active", "idle", "idle"),
        ElevationPhase::Verifying => ("done", "active", "idle"),
        ElevationPhase::Verified => ("done", "done", "done"),
        ElevationPhase::Cancelled => ("error", "idle", "idle"),
        ElevationPhase::Failed(_) => ("done", "error", "idle"),
    };

    let (status_text, status_color) = match &modal.phase {
        ElevationPhase::Ready => (
            eng_tr::elevate_state_idle().to_owned(),
            theme.muted_foreground,
        ),
        ElevationPhase::WaitingUac => (eng_tr::elevate_state_uac().to_owned(), theme.info),
        ElevationPhase::Verifying => (eng_tr::elevate_state_verifying().to_owned(), theme.info),
        ElevationPhase::Verified => (eng_tr::elevate_state_verified().to_owned(), theme.success),
        ElevationPhase::Cancelled => (eng_tr::elevate_state_cancelled().to_owned(), theme.warning),
        ElevationPhase::Failed(reason) => (eng_tr::elevate_state_failed(reason), theme.danger),
    };

    let action_label = match &modal.phase {
        ElevationPhase::Cancelled | ElevationPhase::Failed(_) => eng_tr::elevate_retry_btn(),
        _ => eng_tr::elevate_confirm_btn(),
    };

    let header = h_flex()
        .flex_shrink_0()
        .items_center()
        .justify_between()
        .gap_2()
        .px_4()
        .py_3()
        .border_b_1()
        .border_color(theme.border)
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .size_7()
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(palette::status_tint(theme.warning, dark))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(AssetIcon::ShieldAlert)
                                .with_size(px(15.))
                                .text_color(theme.warning),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(tokens::BODY)
                        .font_semibold()
                        .text_color(theme.foreground)
                        .child(eng_tr::elevate_modal_title()),
                ),
        )
        .child(
            Button::new("elevate-modal-close")
                .ghost()
                .icon(IconName::Close)
                .disabled(busy)
                .accessibility_label(common::close())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm = None;
                    cx.notify();
                })),
        );

    let steps_box = v_flex()
        .gap_1p5()
        .p_3()
        .rounded(tokens::ROW_RADIUS)
        .border_1()
        .border_color(theme.border)
        .bg(theme.secondary.opacity(0.45))
        .child(step_row(eng_tr::elevate_step_uac(), s1))
        .child(step_row(eng_tr::elevate_step_verify(), s2))
        .child(step_row(eng_tr::elevate_step_apply(), s3));

    let actions = h_flex()
        .flex_wrap()
        .justify_end()
        .gap_2()
        .child(
            Button::new("elevate-modal-cancel")
                .text_label(common::cancel())
                .disabled(busy)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm = None;
                    cx.notify();
                })),
        )
        .child(
            Button::new("elevate-modal-go")
                .primary()
                .icon(AssetIcon::ShieldAlert)
                .text_label(action_label)
                .disabled(busy)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.start_elevation_flow(window, cx);
                })),
        );

    let dialog = v_flex()
        .id("confirm-elevate-modal")
        .rounded(tokens::CARD_RADIUS)
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, overlay::keep_focus(cx))
        .child(header)
        .child(
            v_flex()
                .flex_auto()
                .min_h_0()
                .p_4()
                .gap_3()
                .child(
                    v_flex()
                        .id("elevate-body")
                        .flex_auto()
                        .min_h_0()
                        .overflow_y_scrollbar()
                        .gap_3()
                        .child(
                            div()
                                .text_size(tokens::BODY)
                                .text_color(theme.muted_foreground)
                                .child(prose(eng_tr::elevate_modal_desc(
                                    modal.target.display_name(),
                                ))),
                        )
                        .child(steps_box.flex_shrink_0())
                        .child(
                            div()
                                .text_size(tokens::CAPTION)
                                .text_color(status_color)
                                .child(status_text),
                        ),
                )
                .child(actions.flex_shrink_0()),
        );
    let dialog = resizable::dialog(app, ELEVATE, dialog, cx);

    let weak = cx.weak_entity();
    div()
        .id("confirm-modal-backdrop")
        .role(Role::AlertDialog)
        .aria_label(eng_tr::elevate_modal_title())
        .aria_description(eng_tr::elevate_modal_desc(modal.target.display_name()))
        .occlude()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .p_6()
        .flex()
        .items_center()
        .justify_center()
        .bg(hsla(0., 0., 0., 0.52))
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            if !busy {
                let _ = weak.update(cx, |this, cx| {
                    this.confirm = None;
                    cx.notify();
                });
            }
        })
        .child(dialog)
}

fn delete_modal(
    app: &ProxyFilterApp,
    id: &'static str,
    title: impl Into<SharedString>,
    body: impl Into<SharedString>,
    confirm_label: &'static str,
    item: Confirm,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    modal_frame(
        app,
        id,
        Tone::Danger,
        title,
        body,
        h_flex()
            .justify_end()
            .gap_2()
            .child(
                Button::new("confirm-delete-cancel")
                    .text_label(common::cancel())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.confirm = None;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("confirm-delete-yes")
                    .danger()
                    .text_label(confirm_label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.confirm = None;
                        perform_delete(this, &item, window, cx);
                        cx.notify();
                    })),
            ),
        dismiss_backdrop(cx),
        cx,
    )
}

#[allow(clippy::too_many_arguments)]
fn modal_frame(
    app: &ProxyFilterApp,
    id: &'static str,
    tone: Tone,
    title: impl Into<SharedString>,
    warning: impl Into<SharedString>,
    actions: Div,
    on_close: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    sized_modal(
        app, id, tone, title, warning, None, CONFIRM, actions, on_close, cx,
    )
}

/// [`modal_frame`] with room for one more block under the words.
#[allow(clippy::too_many_arguments)]
fn sized_modal(
    app: &ProxyFilterApp,
    id: &'static str,
    tone: Tone,
    title: impl Into<SharedString>,
    warning: impl Into<SharedString>,
    body: Option<AnyElement>,
    spec: Spec,
    actions: Div,
    on_close: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let theme = cx.theme().clone();
    let title = title.into();
    let warning = warning.into();
    let (icon_color, badge_icon) = match tone {
        Tone::Info => (theme.primary, AssetIcon::Download),
        Tone::Warning => (theme.warning, AssetIcon::ShieldAlert),
        Tone::Danger => (theme.danger, AssetIcon::ShieldAlert),
    };
    let header = h_flex()
        .flex_shrink_0()
        .items_center()
        .justify_between()
        .gap_2()
        .px_4()
        .py_3()
        .border_b_1()
        .border_color(theme.border)
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .size_7()
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(palette::status_tint(icon_color, theme.is_dark()))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(badge_icon)
                                .with_size(px(15.))
                                .text_color(icon_color),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(tokens::BODY)
                        .font_semibold()
                        .text_color(theme.foreground)
                        .child(title.clone()),
                ),
        )
        .child(
            Button::new("confirm-modal-close")
                .ghost()
                .icon(IconName::Close)
                .accessibility_label(common::close())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.dismiss_confirm();
                    this.gate.invalidate();
                    cx.notify();
                })),
        );

    let dialog = v_flex()
        .id(id)
        .rounded(tokens::CARD_RADIUS)
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, overlay::keep_focus(cx))
        .child(header)
        .child(
            v_flex()
                .flex_auto()
                .min_h_0()
                .p_4()
                .gap_4()
                .child(
                    v_flex()
                        .id("confirm-modal-text")
                        .flex_auto()
                        .min_h_0()
                        .overflow_y_scrollbar()
                        .text_size(tokens::BODY)
                        .text_color(theme.muted_foreground)
                        .child(prose(warning.clone())),
                )
                .children(body)
                .child(actions.flex_wrap().flex_shrink_0()),
        );
    let dialog = resizable::dialog(app, spec, dialog, cx);

    div()
        .id("confirm-modal-backdrop")
        .role(Role::AlertDialog)
        .aria_label(title)
        .aria_description(warning)
        .occlude()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .p_6()
        .flex()
        .items_center()
        .justify_center()
        .bg(hsla(0., 0., 0., 0.52))
        .on_mouse_down(MouseButton::Left, on_close)
        .child(dialog)
}
