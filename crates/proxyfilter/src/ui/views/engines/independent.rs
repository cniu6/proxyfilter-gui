//! Switch for `independent_nic_path` on the DirectNic engine page.
use super::state::View;
use crate::i18n::{directnic as text, engines as tr};
use crate::ui::{components::card, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{switch::Switch, Disableable};
use gpui_kit::*;
use proxyfilter_engine::EngineStatus;

pub(super) fn render(app: &ProxyFilterApp, view: View, cx: &Context<ProxyFilterApp>) -> Div {
    let stopped = view.status == EngineStatus::Stopped;
    let enabled = app.core.config.read().independent_nic_path;
    card(cx)
        .gap_2()
        .child(crate::ui::components::setting_icon_row(
            AssetIcon::Network,
            text::setting_title(),
            text::setting_note(),
            Switch::new("independent-nic-path")
                .checked(enabled)
                .accessibility_label(text::setting_title())
                .disabled(!stopped)
                .on_change(cx.listener(move |app, value: &bool, window, cx| {
                    if app.allows(view.frame) && app.core.engine_status() == EngineStatus::Stopped {
                        let selected = *value;
                        app.change_config(
                            tr::saved(),
                            window,
                            cx,
                            move |cfg| cfg.independent_nic_path = selected,
                            |_, _, _| {},
                        );
                    }
                })),
            cx,
        ))
}
