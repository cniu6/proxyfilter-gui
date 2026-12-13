//! Device-local language and diagnostic controls.
use crate::i18n::{self, settings as tr};
use crate::ui::{
    components::{card, hint, section_header},
    ProxyFiterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, v_flex, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::{Language, Preferences};

/// Render settings without probing storage during paint; the core supplies the last I/O state.
pub(crate) fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> Div {
    let preferences = app.core.preferences();
    let current = i18n::current();
    let language = v_flex()
        .gap_2()
        .child(section_header(
            tr::language(),
            tr::language_summary(),
            None,
            cx,
        ))
        .child(h_flex().gap_2().flex_wrap().children([
            language_button(
                "settings-language-system",
                tr::follow_system(),
                Language::System,
                preferences.language,
                cx,
            ),
            language_button(
                "settings-language-zh",
                tr::simplified_chinese(),
                Language::Zh,
                preferences.language,
                cx,
            ),
            language_button(
                "settings-language-en",
                tr::english(),
                Language::En,
                preferences.language,
                cx,
            ),
        ]))
        .child(hint(
            tr::active_language(match current {
                i18n::Locale::En => tr::english(),
                i18n::Locale::Zh => tr::simplified_chinese(),
            }),
            cx,
        ));
    let retention = v_flex()
        .gap_2()
        .child(section_header(
            tr::retention(),
            tr::retention_summary(),
            None,
            cx,
        ))
        .child(
            h_flex()
                .gap_2()
                .flex_wrap()
                .children([7_u16, 14, 30].into_iter().map(|days| {
                    let active = preferences.retention_days == days;
                    Button::new(("retention", days as usize))
                        .small()
                        .label(tr::days(days))
                        .when(active, |button| button.primary())
                        .when(!active, |button| button.outline())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.save_preferences(
                                Preferences {
                                    retention_days: days,
                                    ..this.core.preferences()
                                },
                                window,
                                cx,
                            );
                        }))
                })),
        )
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

fn language_button(
    id: &'static str,
    label: &'static str,
    choice: Language,
    selected: Language,
    cx: &Context<ProxyFiterApp>,
) -> Button {
    Button::new(id)
        .small()
        .label(label)
        .when(choice == selected, |button| button.primary())
        .when(choice != selected, |button| button.outline())
        .on_click(cx.listener(move |this, _, window, cx| {
            this.save_preferences(
                Preferences {
                    language: choice,
                    ..this.core.preferences()
                },
                window,
                cx,
            )
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retention_choices_are_bounded_and_explicit() {
        assert!([7, 14, 30].into_iter().all(|days| (1..=90).contains(&days)));
    }
}
