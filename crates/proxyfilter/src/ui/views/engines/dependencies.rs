//! The "install missing tools" button on the compatibility strip and what its
//! dialog says. Only Linux has anything to install; the list is empty elsewhere.
use crate::i18n::engines as tr;
use crate::ui::widgets::control::ControlExt;
use crate::ui::{Confirm, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::*;
use proxyfilter_engine::{
    can_run_as_root, install_script, missing_dependencies, terminal_command, Dependency,
    PackageManager,
};

/// What the dialog was opened for, fixed until it closes.
#[derive(Clone, PartialEq, Eq)]
pub(in crate::ui) struct InstallRequest {
    missing: Vec<Dependency>,
    script: Option<String>,
    pub(in crate::ui) elevated: bool,
    can_run: bool,
}

impl InstallRequest {
    pub(in crate::ui) fn new(missing: Vec<Dependency>, elevated: bool) -> Self {
        Self {
            script: install_script(&missing, PackageManager::detect()),
            can_run: can_run_as_root(elevated),
            missing,
            elevated,
        }
    }

    /// The script to run from here, when this process can get root for it.
    pub(in crate::ui) fn script_to_run(&self) -> Option<String> {
        self.script.clone().filter(|_| self.can_run)
    }

    /// The same work as one line to paste into a terminal.
    pub(in crate::ui) fn command(&self) -> Option<String> {
        let script = self.script.as_ref()?;
        Some(terminal_command(script, self.elevated))
    }
}

/// What is about to happen, in words; the commands show up in the terminal.
pub(in crate::ui) fn dialog_text(request: &InstallRequest) -> String {
    let names: Vec<_> = request.missing.iter().map(|d| d.name()).collect();
    let names = names.join(", ");
    if request.script.is_none() {
        return tr::deps_no_manager(names);
    }
    match (request.can_run, request.elevated) {
        (true, true) => tr::deps_confirm(names),
        (true, false) => tr::deps_confirm_auth(names),
        (false, _) => tr::deps_manual(names),
    }
}

/// `None` when nothing is missing.
pub(super) fn button(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Option<Button> {
    let missing = missing_dependencies(&app.host_env);
    if missing.is_empty() {
        return None;
    }
    let busy = app.deps_installing;
    Some(
        Button::new("install-deps")
            .primary()
            .icon(AssetIcon::Download)
            .text_label(if busy {
                tr::console_progress()
            } else {
                tr::deps_button()
            })
            .on_click(cx.listener(move |app, _, _, cx| {
                app.confirm = Some(if busy {
                    Confirm::InstallConsole
                } else {
                    Confirm::InstallDependencies(InstallRequest::new(
                        missing.clone(),
                        app.host_env.is_elevated,
                    ))
                });
                cx.notify();
            })),
    )
}
