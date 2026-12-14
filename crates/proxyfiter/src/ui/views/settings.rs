//! Device-local language and diagnostic controls.
use crate::i18n::{self, settings as tr};
use crate::ui::{
    components::{card, choice_group, hint, section_header},
    ProxyFiterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    v_flex, Sizable,
};

use gpui_kit::*;
use proxyfiter_core::{Language, Preferences};

/// Shortcuts offered for local diagnostic retention; the core accepts 1–90.
const RETENTION_CHOICES: [u16; 3] = [7, 14, 30];

/// Render settings without probing storage during paint; the core supplies the last I/O state.
pub(crate) fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> Div {
    let preferences = app.core.preferences();
    let current = i18n::current();
    let languages = [
        (Language::System, tr::follow_system()),
        (Language::Zh, tr::simplified_chinese()),
        (Language::En, tr::english()),
    ];
    let language = v_flex()
        .gap_2()
        .child(section_header(
            tr::language(),
            tr::language_summary(),
            None,
            cx,
        ))
        .child(choice_group(
            "settings-language",
            None,
            &languages,
            preferences.language,
            move |app, choice, window, cx| {
                app.save_preferences(
                    Preferences {
                        language: choice,
                        ..app.core.preferences()
                    },
                    window,
                    cx,
                );
            },
            cx,
        ))
        .child(hint(
            tr::active_language(match current {
                i18n::Locale::En => tr::english(),
                i18n::Locale::Zh => tr::simplified_chinese(),
            }),
            cx,
        ));
    let retention_options = RETENTION_CHOICES.map(|days| (days, tr::days(days)));
    let retention = v_flex()
        .gap_2()
        .child(section_header(
            tr::retention(),
            tr::retention_summary(),
            None,
            cx,
        ))
        .child(choice_group(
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
        ))
        .child(hint(tr::days(preferences.retention_days), cx))
        .child(hint(tr::size_limit(), cx))
        .child(hint(tr::privacy(), cx));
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
    card(cx)
        .gap_3()
        .child(language)
        .child(
            card(cx)
                .child(section_header(
                    tr::diagnostics(),
                    tr::diagnostics_summary(),
                    Some(clear.into_any_element()),
                    cx,
                ))
                .child(hint(journal, cx))
                .child(hint(location, cx)),
        )
        .child(retention)
}
