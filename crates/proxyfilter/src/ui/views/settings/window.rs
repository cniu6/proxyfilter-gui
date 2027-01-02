//! How the main window is laid out and worked with.
use super::rail::Row;
use crate::i18n::desk;
use crate::ui::widgets::control::ControlExt;
use crate::ui::{
    components::{choice_group, setting_icon_row, setting_icon_switch_row},
    prefs::{BandMode, NavPlace, REFRESH_CHOICES},
    ProxyFilterApp,
};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::Button;
use gpui_kit::*;

pub(super) fn rows(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Vec<Row> {
    let nav = setting_icon_row(
        AssetIcon::LayoutDashboard,
        desk::nav_place(),
        desk::nav_place_hint(),
        choice_group(
            "settings-nav",
            None,
            &[
                (NavPlace::Side, desk::nav_side()),
                (NavPlace::Top, desk::nav_top()),
            ],
            app.desk.nav,
            |app, place, _, _| app.set_nav_place(place),
            cx,
        ),
        cx,
    );
    let every = REFRESH_CHOICES.map(|secs| (secs, desk::seconds_n(secs)));
    let refresh = setting_icon_row(
        AssetIcon::RefreshCw,
        desk::set_refresh(),
        desk::set_refresh_hint(),
        choice_group(
            "settings-refresh",
            None,
            &every,
            app.desk.refresh_secs,
            |app, secs, _, _| app.set_refresh_secs(secs),
            cx,
        ),
        cx,
    );
    let band = setting_icon_row(
        AssetIcon::Activity,
        desk::band(),
        desk::band_hint(),
        choice_group(
            "settings-band",
            None,
            &[
                (BandMode::Auto, desk::auto()),
                (BandMode::Always, desk::always()),
                (BandMode::Never, desk::never()),
            ],
            app.desk.band,
            |app, mode, _, _| app.set_band(mode),
            cx,
        ),
        cx,
    );
    let details = setting_icon_switch_row(
        "settings-details",
        AssetIcon::PanelRight,
        desk::set_details(),
        desk::set_details_hint(),
        app.desk.details,
        cx.listener(|app, next: &bool, _, cx| {
            app.set_details(*next);
            cx.notify();
        }),
        cx,
    );
    let hold = setting_icon_switch_row(
        "settings-hold-order",
        AssetIcon::MousePointer2,
        desk::set_hold(),
        desk::set_hold_hint(),
        app.desk.hold_order,
        cx.listener(|app, next: &bool, _, cx| {
            app.set_hold_order(*next);
            cx.notify();
        }),
        cx,
    );
    let keys = setting_icon_row(
        AssetIcon::Keyboard,
        desk::shortcuts(),
        desk::shortcuts_hint(),
        Button::new("settings-shortcuts")
            .text_label(desk::view_shortcuts())
            .on_click(cx.listener(|app, _, _, cx| {
                app.desk.shortcuts_open = true;
                cx.notify();
            })),
        cx,
    );
    vec![
        Row::new(desk::nav_place(), desk::nav_place_hint(), nav),
        Row::new(desk::set_refresh(), desk::set_refresh_hint(), refresh),
        Row::new(desk::set_hold(), desk::set_hold_hint(), hold),
        Row::new(desk::band(), desk::band_hint(), band),
        Row::new(desk::set_details(), desk::set_details_hint(), details),
        Row::new(desk::shortcuts(), desk::shortcuts_hint(), keys),
    ]
}
