//! The "start with the computer" row: one switch for the background service
//! that runs before sign-in and the tray program started at sign-in.
use crate::i18n::settings as tr;
use crate::service::ServiceState;
use crate::ui::boot_start::{installed, BootStart};
use crate::ui::components::setting_icon_row;
use crate::ui::tokens::{CAPTION, SUBCARD_RADIUS};
use crate::ui::widgets::control::{refresh_button, ControlExt};
use crate::ui::widgets::pill::semantic_badge;
use crate::ui::widgets::prose::prose;
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    theme::ActiveTheme,
    v_flex, Disableable,
};
use gpui_kit::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ServiceOp {
    Install,
    InstallAndStart,
    Start,
    Stop,
    Uninstall,
}

fn platform_tier_label() -> &'static str {
    if crate::core::os_is("windows") {
        tr::service_tier_windows()
    } else if crate::core::os_is("linux") {
        tr::service_tier_linux()
    } else if crate::core::os_is("macos") {
        tr::service_tier_macos()
    } else {
        tr::autostart()
    }
}

fn state_badge(state: ServiceState, cx: &App) -> Div {
    let theme = cx.theme();
    let (label, accent) = match state {
        ServiceState::NotInstalled => (tr::service_not_installed(), theme.muted_foreground),
        ServiceState::Stopped => (tr::service_stopped(), theme.warning),
        ServiceState::Running => (tr::service_running(), theme.success),
        ServiceState::Pending => (tr::service_pending(), theme.info),
        ServiceState::Unknown => (tr::service_unknown(), theme.warning),
    };
    semantic_badge(label, accent, cx)
}

pub(super) fn row(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let state = BootStart::of(app.autostart, app.service_state);
    let encrypted = app.core.is_encrypted();
    let mut detail = vec![tr::autostart_summary().to_owned()];
    if !app.elevated && !encrypted {
        detail.push(tr::autostart_needs_admin().to_owned());
    }
    if encrypted {
        detail.push(tr::autostart_encrypted().to_owned());
    }
    let busy = app.service_pending;

    let mut controls = h_flex().flex_wrap().items_center().gap_2();
    let level = match state {
        BootStart::Off => None,
        BootStart::SignInOnly => Some((tr::autostart_sign_in_only(), cx.theme().warning)),
        BootStart::ServiceOnly => Some((tr::autostart_no_tray(), cx.theme().warning)),
        BootStart::BeforeSignIn => Some((tr::autostart_before_login(), cx.theme().success)),
    };
    if let Some((label, accent)) = level {
        controls = controls.child(semantic_badge(label, accent, cx));
    }
    if installed(app.service_state) {
        controls = controls
            .child(semantic_badge(
                platform_tier_label(),
                cx.theme().primary,
                cx,
            ))
            .child(state_badge(app.service_state, cx));
    }
    controls = controls.child(refresh_button(
        "service-refresh-spin",
        Button::new("service-refresh")
            .icon(AssetIcon::RefreshCw)
            .tooltip(tr::service_refresh())
            .accessibility_label(tr::service_refresh())
            .disabled(busy),
        cx.listener(|this, _, window, cx| {
            this.autostart = crate::system::autostart_enabled();
            this.refresh_service_state_async(window, cx);
        }),
        AssetIcon::RefreshCw,
        busy,
        cx,
    ));
    if app.service_state == ServiceState::Stopped {
        controls = controls.child(
            Button::new("service-start")
                .icon(AssetIcon::Play)
                .text_label(tr::service_start())
                .disabled(busy)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.service_action(ServiceOp::Start, window, cx);
                })),
        );
    }
    match state {
        BootStart::SignInOnly if !encrypted => {
            controls = controls.child(
                Button::new("autostart-upgrade")
                    .primary()
                    .icon(AssetIcon::ShieldCheck)
                    .text_label(tr::autostart_upgrade())
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.set_boot_start(true, window, cx);
                    })),
            );
        }
        BootStart::ServiceOnly => {
            controls = controls.child(
                Button::new("autostart-add-tray")
                    .text_label(tr::autostart_add_tray())
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_autostart(true);
                        cx.notify();
                    })),
            );
        }
        _ => {}
    }
    controls = controls.child(
        Switch::new("settings-autostart")
            .accessibility_label(tr::autostart())
            .checked(state != BootStart::Off)
            .disabled(busy)
            .on_change(cx.listener(|this, next: &bool, window, cx| {
                this.set_boot_start(*next, window, cx);
            })),
    );

    let main_row = setting_icon_row(
        AssetIcon::Power,
        tr::autostart(),
        detail.join("\n"),
        controls,
        cx,
    );

    // Where the program cannot ask for the rights itself, the command that
    // finishes what the switch says.
    let pending = match state {
        BootStart::SignInOnly if !app.elevated && !encrypted => Some((
            tr::service_manual_hint(),
            crate::service::manual_install_command(&app.core.data_dir),
        )),
        BootStart::ServiceOnly if !app.elevated => Some((
            tr::autostart_remove_hint(),
            crate::service::manual_uninstall_command(&app.core.data_dir),
        )),
        _ => None,
    };
    let Some((hint, Some(cmd))) = pending else {
        return main_row;
    };
    let theme = cx.theme();
    let cmd_for_copy = cmd.clone();
    v_flex().w_full().min_w_0().gap_2().child(main_row).child(
        v_flex()
            .w_full()
            .min_w_0()
            .gap_1p5()
            .child(
                div()
                    .text_size(CAPTION)
                    .text_color(theme.muted_foreground)
                    .child(prose(hint)),
            )
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("service-manual-cmd")
                            .flex_1()
                            .min_w(px(200.))
                            .max_h(px(96.))
                            .overflow_y_scroll()
                            .px_2p5()
                            .py_1p5()
                            .rounded(SUBCARD_RADIUS)
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.muted.opacity(0.45))
                            .text_size(CAPTION)
                            .text_color(theme.foreground)
                            .child(cmd),
                    )
                    .child(
                        Button::new("service-copy-admin-command")
                            .icon(AssetIcon::Copy)
                            .text_label(tr::service_copy_command())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    cmd_for_copy.clone(),
                                ));
                                this.message(tr::service_command_copied());
                                cx.notify();
                            })),
                    ),
            ),
    )
}
