//! First-run welcome modal: frosted Windows 11 onboarding dialog covering
//! the core preferences a new device needs before entering the main shell.
use crate::i18n::{settings as tr, shell as shell_tr};
use crate::ui::{
    appearance,
    components::{choice_group, hint, setting_icon_row, setting_icon_switch_row},
    prefs::ThemeChoice,
    tokens, ProxyFiterApp,
};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::base::animation::{cubic_bezier, EffectTransition};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, IconName, StyledExt,
};
use gpui_kit::*;
use proxyfiter_core::{Language, Preferences};
use std::time::Duration;

impl ProxyFiterApp {
    /// A frosted scrim overlay with an animated onboarding dialog shown once per device.
    pub(super) fn welcome(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let languages = [
            (Language::System, tr::follow_system()),
            (Language::Zh, tr::simplified_chinese()),
            (Language::En, tr::english()),
        ];
        let themes = [
            (ThemeChoice::System, shell_tr::theme_auto()),
            (ThemeChoice::Light, shell_tr::theme_light()),
            (ThemeChoice::Dark, shell_tr::theme_dark()),
        ];
        let backdrops = appearance::backdrop_options(false);

        let language = setting_icon_row(
            AssetIcon::Languages,
            tr::language(),
            tr::language_summary(),
            choice_group(
                "welcome-language",
                None,
                &languages,
                self.core.preferences().language,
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
            ),
            cx,
        );
        let appearance_row = setting_icon_row(
            AssetIcon::Palette,
            shell_tr::theme(),
            tr::appearance_summary(),
            choice_group(
                "welcome-theme",
                None,
                &themes,
                self.theme,
                move |app, choice, window, cx| app.set_theme(choice, window, cx),
                cx,
            ),
            cx,
        );
        let backdrop_row = setting_icon_row(
            AssetIcon::Layers,
            tr::backdrop(),
            tr::backdrop_summary(),
            choice_group(
                "welcome-backdrop",
                None,
                &backdrops,
                self.backdrop,
                move |app, choice, window, cx| app.set_backdrop(choice, window, cx),
                cx,
            ),
            cx,
        );
        let autostart = setting_icon_switch_row(
            "welcome-autostart",
            AssetIcon::Power,
            tr::autostart(),
            tr::autostart_summary(),
            self.autostart,
            cx.listener(|app, next: &bool, _, cx| {
                app.set_autostart(*next);
                cx.notify();
            }),
            cx,
        );
        let close_tray = setting_icon_switch_row(
            "welcome-tray",
            AssetIcon::Minimize2,
            tr::close_to_tray(),
            tr::close_to_tray_summary(),
            self.close_to_tray,
            cx.listener(|app, next: &bool, _, cx| {
                app.set_close_to_tray(*next);
                cx.notify();
            }),
            cx,
        );

        let options_card = v_flex()
            .rounded(tokens::SUBCARD_RADIUS)
            .bg(theme.secondary)
            .border_1()
            .border_color(theme.border)
            .px_3()
            .py_2()
            .gap_2()
            .child(language)
            .child(div().h(px(1.)).bg(theme.border))
            .child(appearance_row)
            .child(div().h(px(1.)).bg(theme.border))
            .child(backdrop_row)
            .child(div().h(px(1.)).bg(theme.border))
            .child(autostart)
            .child(div().h(px(1.)).bg(theme.border))
            .child(close_tray);

        let address = self.core.config.read().mixed_listen_addr.clone();
        let start = Button::new("welcome-start")
            .primary()
            .label(tr::welcome_start())
            .on_click(cx.listener(|app, _, _, cx| {
                app.finish_onboarding();
                cx.notify();
            }));
        let panel = v_flex()
            .id("welcome")
            .w(px(560.))
            .max_w_full()
            .p_5()
            .gap_4()
            .rounded(tokens::CARD_RADIUS)
            .bg(theme.popover)
            .border_1()
            .border_color(theme.input)
            .shadow_lg()
            .child(
                h_flex()
                    .items_center()
                    .gap_3()
                    .child(
                        h_flex()
                            .size_9()
                            .flex_shrink_0()
                            .rounded(tokens::SUBCARD_RADIUS)
                            .bg(theme.primary)
                            .text_color(theme.primary_foreground)
                            .items_center()
                            .justify_center()
                            .child(IconName::Network),
                    )
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_size(tokens::PAGE_TITLE)
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .child(tr::welcome_title()),
                            )
                            .child(hint(tr::welcome_body(), cx)),
                    ),
            )
            .child(options_card)
            .child(hint(tr::welcome_listener(address), cx))
            .child(h_flex().justify_end().child(start));

        let dialog: AnyElement = if self.animations && !cx.reduce_motion() {
            EffectTransition::new(Duration::from_millis(tokens::welcome_enter_ms()))
                .ease(cubic_bezier(0.1, 0.9, 0.2, 1.))
                .slide_y(px(16.), px(0.))
                .fade(0.0, 1.0)
                .apply(panel, "welcome-enter")
                .into_any_element()
        } else {
            panel.into_any_element()
        };

        h_flex()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .p_4()
            .items_center()
            .justify_center()
            .bg(hsla(0., 0., 0., 0.48))
            .occlude()
            .child(dialog)
    }
}
