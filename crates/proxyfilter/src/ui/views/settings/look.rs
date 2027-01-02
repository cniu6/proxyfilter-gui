//! Language, theme, colours, material, zoom and motion.
use super::rail::Row;
use super::{join_sentences, scale};
use crate::i18n::{self, settings as tr, shell as shell_tr};
use crate::ui::widgets::accent_picker::{accent_name, accent_row};
use crate::ui::{
    appearance,
    components::{choice_group, language_picker, setting_icon_row, setting_icon_switch_row},
    prefs::ThemeChoice,
    ProxyFilterApp,
};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::*;

pub(super) fn rows(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Vec<Row> {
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

    look
}
