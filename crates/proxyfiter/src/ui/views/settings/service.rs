//! Windows background service management card inside Settings.
use crate::i18n::settings as tr;
use crate::service::ServiceState;
use crate::ui::components::setting_icon_row;
use crate::ui::ProxyFiterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    tag::Tag,
    theme::ActiveTheme,
    Disableable, Sizable,
};
use gpui_kit::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ServiceOp {
    Install,
    Start,
    Stop,
    Uninstall,
}

fn state_badge(state: ServiceState, cx: &App) -> Tag {
    let theme = cx.theme();
    let (label, accent) = match state {
        ServiceState::NotInstalled => (tr::service_not_installed(), theme.muted_foreground),
        ServiceState::Stopped => (tr::service_stopped(), theme.warning),
        ServiceState::Running => (tr::service_running(), theme.success),
        ServiceState::Pending => (tr::service_pending(), theme.info),
        ServiceState::Unknown => (tr::service_unknown(), theme.warning),
    };
    Tag::custom(accent.opacity(0.14), theme.foreground, accent.opacity(0.60))
        .small()
        .child(label)
}

pub(super) fn row(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> Div {
    let privilege = if app.elevated {
        tr::privilege_admin()
    } else {
        tr::privilege_standard()
    };
    let detail = format!("{} {} {}", tr::service_summary(), "·", privilege);
    let busy = app.service_pending;

    let refresh = Button::new("service-refresh")
        .small()
        .outline()
        .icon(AssetIcon::RefreshCw)
        .tooltip(tr::service_refresh())
        .disabled(busy)
        .on_click(cx.listener(|this, _, _, cx| {
            this.refresh_service_state();
            cx.notify();
        }));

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
                    .small()
                    .primary()
                    .label(tr::service_install())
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
                        .small()
                        .primary()
                        .icon(AssetIcon::Play)
                        .label(tr::service_start())
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.service_action(ServiceOp::Start, window, cx);
                        })),
                )
                .child(
                    Button::new("service-uninstall")
                        .small()
                        .danger()
                        .icon(AssetIcon::Trash)
                        .label(tr::service_uninstall())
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
                        .small()
                        .outline()
                        .icon(AssetIcon::Square)
                        .label(tr::service_stop())
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.service_action(ServiceOp::Stop, window, cx);
                        })),
                )
                .child(
                    Button::new("service-uninstall")
                        .small()
                        .danger()
                        .icon(AssetIcon::Trash)
                        .label(tr::service_uninstall())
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
