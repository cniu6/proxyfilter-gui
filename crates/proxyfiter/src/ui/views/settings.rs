//! Device-local settings, organized into Argus-style icon-led frosted cards:
//! appearance/backdrop, startup & tray memory, Windows SCM background service,
//! diagnostics/panic logs, and app metadata.
mod logs;
mod service;

pub(crate) use service::ServiceOp;

use crate::i18n::{self, settings as tr, shell as shell_tr};
use crate::ui::{
    appearance,
    components::{
        card, choice_group, hint, language_picker, setting_icon_row, setting_icon_switch_row,
    },
    prefs::{ThemeChoice, UI_SCALES},
    tokens::BODY,
    widgets::segmented::segmented,
    ProxyFiterApp, SettingsTab,
};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    theme::ActiveTheme,
    v_flex, Sizable, StyledExt,
};
use gpui_kit::*;
use proxyfiter_core::Preferences;

/// Shortcuts offered for local diagnostic retention; the core accepts 1–90.
const RETENTION_CHOICES: [u16; 3] = [7, 14, 30];

/// A titled card with crisp hairline dividers between icon-led rows.
fn group(title: &str, rows: Vec<Div>, cx: &App) -> Div {
    let theme = cx.theme();
    let count = rows.len();
    let mut body = card(cx).gap_2();
    for (index, row) in rows.into_iter().enumerate() {
        body = body.child(row);
        if index + 1 < count {
            body = body.child(div().h(px(1.)).bg(theme.border));
        }
    }
    v_flex()
        .gap_2()
        .child(
            div()
                .px_1()
                .text_size(BODY)
                .font_semibold()
                .text_color(theme.foreground)
                .child(title.to_owned()),
        )
        .child(body)
}

/// Render settings without probing storage on paint; live status comes from `ProxyFiterApp`.
pub(crate) fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> Div {
    let tabs = segmented(
        "settings-subtabs",
        &[
            (SettingsTab::General, tr::tab_general()),
            (SettingsTab::Logs, tr::tab_live_logs()),
        ],
        app.settings_tab,
        |this, next, _, _| {
            this.settings_tab = next;
        },
        cx,
    );
    let header_tabs = h_flex().items_center().child(tabs);
    if app.settings_tab == SettingsTab::Logs {
        return v_flex()
            .gap_4()
            .child(header_tabs)
            .child(logs::render(app, cx));
    }
    let preferences = app.core.preferences();
    let active_lang = if let Some(tag) = &app.custom_locale {
        i18n::custom_packs()
            .into_iter()
            .find(|p| p.tag == *tag)
            .map(|p| p.display_name)
            .unwrap_or_else(|| tr::language_pack_custom(tag))
    } else {
        match i18n::current() {
            i18n::Locale::En => tr::english(),
            i18n::Locale::Zh => tr::simplified_chinese(),
            i18n::Locale::ZhTw => tr::traditional_chinese(),
            i18n::Locale::Ja => tr::japanese(),
        }
        .to_owned()
    };
    let language = setting_icon_row(
        AssetIcon::Languages,
        tr::language(),
        format!(
            "{} {} {}",
            tr::language_summary(),
            tr::active_language(active_lang),
            tr::language_pack_hint()
        ),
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

    let backdrops = appearance::backdrop_options(true);
    let backdrop_row = setting_icon_row(
        AssetIcon::Layers,
        tr::backdrop(),
        tr::backdrop_summary(),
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

    let scales = UI_SCALES.map(|scale| (scale, SharedString::from(format!("{scale}%"))));
    let scale_row = setting_icon_row(
        AssetIcon::SlidersHorizontal,
        tr::ui_scale(),
        tr::ui_scale_summary(),
        choice_group(
            "settings-ui-scale",
            None,
            &scales,
            app.ui_scale,
            move |app, scale, window, cx| app.set_ui_scale(scale, window, cx),
            cx,
        ),
        cx,
    );

    let startup_row = setting_icon_switch_row(
        "settings-autostart",
        AssetIcon::Power,
        tr::autostart(),
        tr::autostart_summary(),
        app.autostart,
        cx.listener(|app, next: &bool, _, cx| {
            app.set_autostart(*next);
            cx.notify();
        }),
        cx,
    );

    let tray_row = setting_icon_row(
        AssetIcon::Minimize2,
        tr::close_to_tray(),
        tr::close_to_tray_summary(),
        h_flex()
            .items_center()
            .gap_3()
            .child(
                Button::new("hide-to-tray")
                    .small()
                    .outline()
                    .label(shell_tr::tray_hide())
                    .on_click(cx.listener(|app, _, window, cx| {
                        app.hide_to_tray(window, cx);
                    })),
            )
            .child(
                Switch::new("settings-close-to-tray")
                    .accessibility_label(tr::close_to_tray())
                    .checked(app.close_to_tray)
                    .on_change(cx.listener(|app, next: &bool, _, cx| {
                        app.set_close_to_tray(*next);
                        cx.notify();
                    })),
            ),
        cx,
    );

    let memory_row = setting_icon_switch_row(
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
    );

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
    let location = if std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .map(|p| p.join("ProxyFiterGUI"))
        == Some(app.core.data_dir.clone())
    {
        tr::log_location_default()
    } else {
        tr::log_location_custom()
    };
    let clear = Button::new("clear-diagnostic-logs")
        .small()
        .danger()
        .icon(AssetIcon::Trash)
        .label(if app.clear_logs_confirmed {
            tr::clear_logs_again()
        } else {
            tr::clear_logs()
        })
        .on_click(cx.listener(|this, _, window, cx| {
            if this.clear_logs_confirmed {
                this.clear_logs(window, cx);
            } else {
                this.clear_logs_confirmed = true;
                cx.notify();
            }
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
            "{} [{}] {}\n{} {}",
            tr::diagnostics_summary(),
            journal,
            location,
            tr::crash_log_note(),
            crash_status
        ),
        clear,
        cx,
    );

    let open = Button::new("open-data-folder")
        .small()
        .outline()
        .icon(AssetIcon::FolderOpen)
        .label(tr::open_folder())
        .on_click(cx.listener(|this, _, _, cx| {
            if crate::system::open_folder(&this.core.data_dir).is_err() {
                this.problem(
                    &crate::problem::Problem::new(tr::open_folder_failed, "PF5302").into(),
                );
            }
            cx.notify();
        }));
    let folder_row = setting_icon_row(
        AssetIcon::FolderOpen,
        tr::data_folder(),
        format!(
            "{} {}",
            tr::data_folder_summary(),
            app.core.data_dir.display()
        ),
        open,
        cx,
    );

    let welcome_row = setting_icon_row(
        AssetIcon::Rocket,
        tr::welcome_guide(),
        tr::welcome_guide_summary(),
        Button::new("show-welcome")
            .small()
            .outline()
            .label(tr::show_welcome())
            .on_click(cx.listener(|this, _, _, cx| {
                this.onboarded = false;
                cx.notify();
            })),
        cx,
    );

    let version = div()
        .px_1()
        .child(hint(tr::version(env!("CARGO_PKG_VERSION")), cx));

    v_flex()
        .gap_4()
        .child(header_tabs)
        .child(group(
            tr::general(),
            vec![language, theme_row, backdrop_row, animations_row, scale_row],
            cx,
        ))
        .child(group(
            tr::startup(),
            vec![startup_row, tray_row, memory_row],
            cx,
        ))
        .child(group(
            tr::service_section(),
            vec![service::row(app, cx)],
            cx,
        ))
        .child(group(
            tr::diagnostics(),
            vec![diagnostics_row, retention_row],
            cx,
        ))
        .child(group(tr::about(), vec![folder_row, welcome_row], cx))
        .child(version)
}
