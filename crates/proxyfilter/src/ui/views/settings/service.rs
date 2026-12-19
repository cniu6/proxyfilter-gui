//! Windows background service management card inside Settings.
use crate::i18n::settings as tr;
use crate::service::ServiceState;
use crate::ui::components::setting_icon_row;
use crate::ui::widgets::control::{refresh_button, ControlExt};
use crate::ui::widgets::pill::semantic_badge;
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    Disableable,
};
use gpui_kit::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ServiceOp {
    Install,
    Start,
    Stop,
    Uninstall,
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

    let mut controls = h_flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(state_badge(app.service_state, cx))
        .child(refresh);

    match app.service_state {
        ServiceState::NotInstalled => {
            controls = controls.child(
                Button::new("service-install")
                    .primary()
                    .text_label(tr::service_install())
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.service_action(ServiceOp::Install, window, cx);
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

    setting_icon_row(AssetIcon::Server, tr::service_title(), detail, controls, cx)
}
