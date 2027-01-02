//! Device-local settings: a rail of sections with a search above it on the
//! left, one card per setting on the right (see `rail`). The rail follows the
//! scrolling and a click on it scrolls there; logs and the about page are
//! entries of the same rail.
mod about;
mod cli;
mod encryption;
pub(in crate::ui) mod logs;
pub(in crate::ui) mod migrate;
mod notices;
mod rail;
#[cfg(not(target_arch = "wasm32"))]
mod rule_data;
mod scale;
mod service;
mod web;

pub(in crate::ui) use encryption::{
    close_modal as close_encryption_modal, render_modal as render_encryption_modal, EncryptionModal,
};
pub(in crate::ui) use notices::{render_dialog as render_notices_dialog, NoticesDialog};
pub(in crate::ui) use rail::Screen;
#[cfg(not(target_arch = "wasm32"))]
pub(in crate::ui) use rule_data::RuleDataForm;
pub(in crate::ui) use scale::scale_slider;
pub(in crate::ui) use web::WebForm;

use crate::i18n::{self, desk, settings as tr, shell as shell_tr};
use crate::ui::widgets::accent_picker::{accent_name, accent_row};
use crate::ui::widgets::control::ControlExt;
use crate::ui::{
    appearance,
    components::{choice_group, language_picker, setting_icon_row, setting_icon_switch_row},
    prefs::{BandMode, NavPlace, ThemeChoice, REFRESH_CHOICES},
    Confirm, ProxyFilterApp, SettingsTab,
};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    Disableable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::Preferences;
use rail::{Row, Section};

/// Shortcuts offered for local diagnostic retention; the core accepts 1–90.
const RETENTION_CHOICES: [u16; 3] = [7, 14, 30];

/// Render settings without probing storage on paint; live status comes from `ProxyFilterApp`.
pub(crate) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    match app.settings_tab {
        SettingsTab::Logs => {
            let page = logs::render(app, cx).into_any_element();
            rail::page(app, page, cx)
        }
        SettingsTab::About => {
            let page = about::render(app, cx).into_any_element();
            rail::page(app, page, cx)
        }
        SettingsTab::General => {
            let sections = sections(app, cx);
            rail::sections(app, sections, cx)
        }
    }
}

/// Section rail headers in display order, so Logs and About do not construct
/// every General Settings widget on each render.
pub(super) fn section_titles() -> Vec<(AssetIcon, &'static str)> {
    vec![
        (AssetIcon::Palette, desk::set_look()),
        (AssetIcon::Keyboard, desk::set_keys()),
        (AssetIcon::Power, desk::set_start()),
        (AssetIcon::Globe, crate::i18n::web::section()),
        #[cfg(not(target_arch = "wasm32"))]
        (AssetIcon::Layers, crate::i18n::rule_data::section()),
        (AssetIcon::KeyRound, desk::set_security()),
        (AssetIcon::FolderOpen, crate::i18n::batch_io::all_section()),
        (AssetIcon::SquareTerminal, tr::cli_section()),
        (AssetIcon::Shield, desk::set_diag()),
    ]
}

/// Every setting of this computer, in the order of the rail.
fn sections(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Vec<Section> {
    let preferences = app.core.preferences();
    let active_lang = if let Some(tag) = &app.custom_locale {
        i18n::custom_packs()
            .into_iter()
            .find(|p| p.tag == *tag)
            .map(|p| p.display_name)
            .unwrap_or_else(|| tr::language_pack_custom(tag))
    } else {
        tr::language_name(i18n::current()).to_owned()
    };
    let language = setting_icon_row(
        AssetIcon::Languages,
        tr::language(),
        join_sentences(&[
            tr::language_summary().to_owned(),
            tr::active_language(active_lang),
            tr::language_pack_hint().to_owned(),
        ]),
        language_picker("settings-language", app, cx),
        cx,
    );

    let themes = [
        (ThemeChoice::System, shell_tr::theme_auto()),
        (ThemeChoice::Light, shell_tr::theme_light()),
        (ThemeChoice::Dark, shell_tr::theme_dark()),
    ];
    let theme_row = setting_icon_row(
        AssetIcon::Palette,
        shell_tr::theme(),
        tr::appearance_summary(),
        choice_group(
            "settings-theme",
            None,
            &themes,
            app.theme,
            move |app, choice, window, cx| app.set_theme(choice, window, cx),
            cx,
        ),
        cx,
    );

    let accent = accent_row("settings-accent", app, cx);
    let accent_summary = tr::accent_summary(accent_name(app.accent));

    let backdrops = appearance::backdrop_options(true);
    let backdrop_row = setting_icon_row(
        AssetIcon::Layers,
        tr::backdrop(),
        appearance::backdrop_summary(),
        choice_group(
            "settings-backdrop",
            None,
            &backdrops,
            app.backdrop,
            move |app, choice, window, cx| app.set_backdrop(choice, window, cx),
            cx,
        ),
        cx,
    );

    let animations_row = setting_icon_switch_row(
        "settings-animations",
        AssetIcon::Sparkles,
        tr::animations(),
        tr::animations_summary(),
        app.animations,
        cx.listener(|app, next: &bool, _, cx| {
            app.set_animations(*next);
            cx.notify();
        }),
        cx,
    );

    // Linux only: the app draws the frame by default; the window manager can
    // take it over.
    #[cfg(target_os = "linux")]
    let frame_row = setting_icon_switch_row(
        "settings-system-frame",
        AssetIcon::AppWindow,
        tr::system_frame(),
        tr::system_frame_summary(),
        app.system_frame,
        cx.listener(|app, next: &bool, _window, cx| {
            app.set_system_frame(*next, cx);
        }),
        cx,
    );

    let scale_row = scale::row(app, cx);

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
                app.set_trim_memory(*next);
                cx.notify();
            }),
            cx,
        )
    });

    let retention_options = RETENTION_CHOICES.map(|days| (days, tr::days(days)));
    let retention_row = setting_icon_row(
        AssetIcon::Cpu,
        tr::retention(),
        format!(
            "{} {} {}",
            tr::retention_summary(),
            tr::size_limit(),
            tr::privacy()
        ),
        choice_group(
            "settings-retention",
            None,
            &retention_options,
            preferences.retention_days,
            move |app, days, window, cx| {
                app.save_preferences(
                    Preferences {
                        retention_days: days,
                        ..app.core.preferences()
                    },
                    window,
                    cx,
                );
            },
            cx,
        ),
        cx,
    );

    let journal = if app.core.journal().available() {
        tr::available()
    } else {
        tr::unavailable()
    };
    let location = if crate::core::cli::default_data_dir() == app.core.data_dir {
        tr::log_location_default()
    } else {
        tr::log_location_custom()
    };
    let clear = Button::new("clear-diagnostic-logs")
        .danger()
        .icon(AssetIcon::Trash)
        .text_label(tr::clear_logs())
        .on_click(cx.listener(|this, _, _, cx| {
            this.confirm = Some(Confirm::ClearLogs);
            cx.notify();
        }));
    let crash_status = if app.crash_log_count > 0 {
        tr::diagnostic_crash_present(app.crash_log_count)
    } else {
        tr::diagnostic_crash_none().to_owned()
    };
    let diagnostics_row = setting_icon_row(
        AssetIcon::Shield,
        tr::diagnostics(),
        format!(
            "{}\n{}",
            join_sentences(&[
                tr::diagnostics_summary().to_owned(),
                journal.to_owned(),
                location.to_owned(),
            ]),
            join_sentences(&[tr::crash_log_note().to_owned(), crash_status]),
        ),
        clear,
        cx,
    );

    let mut look = vec![
        Row::new(tr::language(), tr::language_summary(), language),
        Row::new(shell_tr::theme(), tr::appearance_summary(), theme_row),
        Row::new(tr::accent(), &accent_summary, accent),
    ];
    if appearance::materials_configurable() {
        look.push(Row::new(
            tr::backdrop(),
            appearance::backdrop_summary(),
            backdrop_row,
        ));
    }
    look.push(
        Row::new(
            tr::ui_scale(),
            &tr::ui_scale_summary(scale::RESET_KEY),
            scale_row,
        )
        .with_keywords("zoom"),
    );
    look.push(Row::new(
        tr::animations(),
        tr::animations_summary(),
        animations_row,
    ));
    #[cfg(target_os = "linux")]
    look.push(Row::new(
        tr::system_frame(),
        tr::system_frame_summary(),
        frame_row,
    ));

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

    let mut all = vec![
        Section::new(AssetIcon::Palette, desk::set_look(), look),
        Section::new(AssetIcon::Keyboard, desk::set_keys(), window_rows(app, cx)),
        Section::new(AssetIcon::Power, desk::set_start(), start),
    ];
    use crate::i18n::web as web_tr;
    all.push(Section::new(
        AssetIcon::Globe,
        web_tr::section(),
        vec![
            Row::new(web_tr::title(), web_tr::summary(), web::switch_row(app, cx)),
            Row::new(
                web_tr::ports(),
                web_tr::ports_summary(),
                web::ports_row(app, cx),
            ),
            Row::new(
                web_tr::addresses(),
                web_tr::addresses_summary(),
                web::addresses_row(app, cx),
            ),
            Row::new(
                web_tr::adapters(),
                web_tr::adapters_summary(),
                web::adapters_row(app, cx),
            ),
            Row::new(
                web_tr::entry(),
                web_tr::entry_summary(),
                web::entry_row(app, cx),
            ),
            Row::new(
                web_tr::password(),
                web_tr::password_summary(),
                web::password_row(app, cx),
            ),
            Row::new(
                web_tr::token(),
                web_tr::token_summary(),
                web::actions_row(app, cx),
            ),
        ],
    ));
    // The web console has no download of its own yet.
    #[cfg(not(target_arch = "wasm32"))]
    {
        use crate::i18n::rule_data as data_tr;
        all.push(Section::new(
            AssetIcon::Layers,
            data_tr::section(),
            vec![
                Row::new(
                    data_tr::geo_title(),
                    data_tr::geo_summary(),
                    rule_data::geo_row(app, cx),
                )
                .with_keywords("geosite")
                .with_keywords("geoip"),
                Row::new(
                    data_tr::proxy_title(),
                    data_tr::proxy_hint(),
                    rule_data::proxy_row(app, cx),
                ),
                Row::new(
                    data_tr::lists_title(),
                    data_tr::lists_summary(),
                    rule_data::lists_row(app, cx),
                )
                .with_keywords("list")
                .with_keywords("rule-provider"),
            ],
        ));
    }
    all.push(Section::new(
        AssetIcon::KeyRound,
        desk::set_security(),
        vec![Row::new(
            crate::i18n::encryption::section_title(),
            "",
            encryption::row(app, cx),
        )],
    ));
    all.push(Section::new(
        AssetIcon::FolderOpen,
        crate::i18n::batch_io::all_section(),
        vec![Row::new(
            crate::i18n::batch_io::all_title(),
            crate::i18n::batch_io::all_summary(),
            migrate::row(app, cx),
        )],
    ));
    all.push(Section::new(
        AssetIcon::SquareTerminal,
        tr::cli_section(),
        vec![
            Row::new(tr::cli_title(), tr::cli_summary(), cli::row(app, cx))
                .with_keywords(tr::cli_section()),
        ],
    ));
    all.push(Section::new(
        AssetIcon::Shield,
        desk::set_diag(),
        vec![
            Row::new(
                tr::diagnostics(),
                tr::diagnostics_summary(),
                diagnostics_row,
            ),
            Row::new(tr::retention(), tr::retention_summary(), retention_row),
        ],
    ));
    all
}

/// How the main window is laid out and worked with.
fn window_rows(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Vec<Row> {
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

/// Join whole sentences the way the language writes them: no gap after a
/// full-width stop (Chinese, Japanese), one space otherwise.
fn join_sentences(parts: &[String]) -> String {
    let mut out = String::new();
    for part in parts.iter().filter(|p| !p.is_empty()) {
        if !out.is_empty() && !out.ends_with(['。', '！', '？']) {
            out.push(' ');
        }
        out.push_str(part);
    }
    out
}

#[cfg(test)]
mod join_tests {
    use super::join_sentences;

    #[test]
    fn sentences_join_per_script() {
        let zh = [
            "选择语言。".to_owned(),
            "当前语言：简体中文。".to_owned(),
            "缺失条目用英文。".to_owned(),
        ];
        assert_eq!(
            join_sentences(&zh),
            "选择语言。当前语言：简体中文。缺失条目用英文。"
        );
        let en = ["Choose.".to_owned(), "Active language: English.".to_owned()];
        assert_eq!(join_sentences(&en), "Choose. Active language: English.");
    }

    #[test]
    fn section_titles_match_all_settings_groups() {
        let titles = super::section_titles();
        assert_eq!(titles.len(), 9);
        assert_eq!(titles[0].1, crate::i18n::desk::set_look());
        assert_eq!(titles[4].1, crate::i18n::rule_data::section());
        assert_eq!(titles[8].1, crate::i18n::desk::set_diag());
    }
}
