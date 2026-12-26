//! Cross-platform system-level pre-login boot service card inside Settings.
use crate::i18n::settings as tr;
use crate::service::ServiceState;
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
        tr::service_section()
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
    let privilege = if app.elevated {
        tr::privilege_admin()
    } else {
        tr::privilege_standard()
    };
    let detail = format!("{}\n{}", tr::service_summary(), privilege);
    let busy = app.service_pending;

    let refresh = refresh_button(
        "service-refresh-spin",
        Button::new("service-refresh")
            .icon(AssetIcon::RefreshCw)
            .tooltip(tr::service_refresh())
            .accessibility_label(tr::service_refresh())
            .disabled(busy),
        cx.listener(|this, _, window, cx| {
            this.refresh_service_state_async(window, cx);
        }),
        AssetIcon::RefreshCw,
        busy,
        cx,
    );

    let tier = semantic_badge(platform_tier_label(), cx.theme().primary, cx);
    let mut controls = h_flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(tier)
        .child(state_badge(app.service_state, cx))
        .child(refresh);

    match app.service_state {
        ServiceState::NotInstalled => {
            controls = controls.child(
                Button::new("service-enable-start")
                    .primary()
                    .icon(AssetIcon::Play)
                    .text_label(tr::service_enable_and_start())
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.service_action(ServiceOp::InstallAndStart, window, cx);
                    })),
            );
        }
        ServiceState::Stopped => {
            controls = controls
                .child(
                    Button::new("service-start")
                        .primary()
                        .icon(AssetIcon::Play)
                        .text_label(tr::service_start())
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.service_action(ServiceOp::Start, window, cx);
                        })),
                )
                .child(
                    Button::new("service-uninstall")
                        .danger()
                        .icon(AssetIcon::Trash)
                        .text_label(tr::service_uninstall())
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.service_action(ServiceOp::Uninstall, window, cx);
                        })),
                );
        }
        ServiceState::Running => {
            controls = controls
                .child(
                    Button::new("service-stop")
                        .icon(AssetIcon::Square)
                        .text_label(tr::service_stop())
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.service_action(ServiceOp::Stop, window, cx);
                        })),
                )
                .child(
                    Button::new("service-uninstall")
                        .danger()
                        .icon(AssetIcon::Trash)
                        .text_label(tr::service_uninstall())
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.service_action(ServiceOp::Uninstall, window, cx);
                        })),
                );
        }
        ServiceState::Pending | ServiceState::Unknown => {}
    }

    let main_row = setting_icon_row(AssetIcon::Server, tr::service_title(), detail, controls, cx);

    let manual_cmd = (app.service_state == ServiceState::NotInstalled && !app.elevated)
        .then(|| crate::service::manual_install_command(&app.core.data_dir))
        .flatten();
    let Some(cmd) = manual_cmd else {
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
                    .child(prose(tr::service_manual_hint())),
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
