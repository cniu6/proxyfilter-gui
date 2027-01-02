//! Starting with the computer, elevation, the tray and memory.
use super::rail::Row;
use super::service;
use crate::i18n::{settings as tr, shell as shell_tr};
use crate::ui::widgets::control::ControlExt;
use crate::ui::{
    components::{setting_icon_row, setting_icon_switch_row},
    ProxyFilterApp,
};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{button::Button, h_flex, switch::Switch, Disableable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

pub(super) fn rows(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Vec<Row> {
    // Desktops without a tray say so instead of offering a dead switch: there
    // closing the window always quits.
    let tray_supported = crate::tray::tray_supported()
        && app
            .tray
            .as_ref()
            .is_some_and(crate::tray::TrayHandle::visual);
    let tray_row = setting_icon_row(
        AssetIcon::Minimize2,
        tr::close_to_tray(),
        if tray_supported {
            tr::close_to_tray_summary()
        } else {
            tr::close_to_tray_unsupported()
        },
        h_flex()
            .items_center()
            .gap_3()
            .when(tray_supported, |row| {
                row.child(
                    Button::new("hide-to-tray")
                        .text_label(shell_tr::tray_hide())
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.hide_to_tray(window, cx);
                        })),
                )
            })
            .child(
                Switch::new("settings-close-to-tray")
                    .accessibility_label(tr::close_to_tray())
                    .checked(app.close_to_tray && tray_supported)
                    .disabled(!tray_supported)
                    .on_change(cx.listener(|app, next: &bool, _, cx| {
                        app.set_close_to_tray(*next);
                        cx.notify();
                    })),
            ),
        cx,
    );

    let memory_row = crate::system::supports_memory_trim().then(|| {
        setting_icon_switch_row(
            "settings-trim-memory",
            AssetIcon::Gauge,
            tr::memory(),
            tr::memory_summary(),
            app.trim_memory,
            cx.listener(|app, next: &bool, _, cx| {
                app.set_trim_memory(*next, cx);
                cx.notify();
            }),
            cx,
        )
    });

    let auto_elevate = app.core.config.read().auto_elevate;
    let auto_elevate_row = setting_icon_switch_row(
        "settings-auto-elevate",
        AssetIcon::ShieldAlert,
        tr::auto_elevate(),
        tr::auto_elevate_summary(),
        auto_elevate,
        cx.listener(|app, next: &bool, window, cx| {
            let enabled = *next;
            app.change_config(
                tr::saved(),
                window,
                cx,
                move |cfg| cfg.auto_elevate = enabled,
                |_, _, _| {},
            );
            cx.notify();
        }),
        cx,
    );

    let mut start = vec![
        Row::new(
            tr::autostart(),
            tr::autostart_summary(),
            service::row(app, cx),
        )
        .with_keywords("autostart")
        .with_keywords("boot")
        .with_keywords("SCM"),
        Row::new(
            tr::auto_elevate(),
            tr::auto_elevate_summary(),
            auto_elevate_row,
        )
        .with_keywords("admin")
        .with_keywords("root")
        .with_keywords("elevate")
        .with_keywords("uac"),
        Row::new(tr::close_to_tray(), tr::close_to_tray_summary(), tray_row),
    ];
    // Hide background memory trimming only on targets without a heap trim API.
    start.extend(memory_row.map(|row| Row::new(tr::memory(), tr::memory_summary(), row)));

    start
}
