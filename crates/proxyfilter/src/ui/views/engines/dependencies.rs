//! The "install missing tools" button on the compatibility strip and what its
//! dialog says. Only Linux has anything to install; the list is empty elsewhere.
use crate::i18n::engines as tr;
use crate::ui::widgets::control::ControlExt;
use crate::ui::{Confirm, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    Disableable,
};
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
    pub(super) fn new(missing: Vec<Dependency>, elevated: bool) -> Self {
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

pub(in crate::ui) fn dialog_text(request: &InstallRequest) -> String {
    let Some(script) = &request.script else {
        let names: Vec<_> = request.missing.iter().map(|d| d.name()).collect();
        return tr::deps_no_manager(names.join(", "));
    };
    match (request.can_run, request.elevated) {
        (true, true) => tr::deps_run_root(script),
        (true, false) => tr::deps_run_prompt(script),
        (false, _) => tr::deps_run_manual(request.command().unwrap_or_default()),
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
                tr::deps_installing()
            } else {
                tr::deps_button()
            })
            .disabled(busy)
            .on_click(cx.listener(move |app, _, _, cx| {
                let request = InstallRequest::new(missing.clone(), app.host_env.is_elevated);
                app.confirm = Some(Confirm::InstallDependencies(request));
                cx.notify();
            })),
    )
}
