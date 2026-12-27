//! First-run welcome modal: frosted Windows 11 onboarding dialog covering
//! the core preferences a new device needs before entering the main shell.
use crate::i18n::{settings as tr, shell as shell_tr};
use crate::ui::widgets::accent_picker::accent_row;
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::resizable::{self, Spec};
use crate::ui::{
    appearance, assets,
    components::{
        choice_group, hint, horizontal_rule, language_picker, setting_icon_row,
        setting_icon_switch_row,
    },
    prefs::ThemeChoice,
    tokens, ProxyFilterApp,
};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::base::animation::{cubic_bezier, EffectTransition};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, StyledExt,
};
use gpui_kit::*;
use std::time::Duration;

const SPEC: Spec = Spec::small("welcome", 560.);

impl ProxyFilterApp {
    /// A frosted scrim overlay with an animated onboarding dialog shown once per device.
    pub(super) fn welcome(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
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
            language_picker("welcome-language", self, cx),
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
        let accent = accent_row("welcome-accent", self, cx);
        let backdrop_row = setting_icon_row(
            AssetIcon::Layers,
            tr::backdrop(),
            appearance::backdrop_summary(),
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
            self.boot_start_on(),
            cx.listener(|app, next: &bool, _, cx| app.set_boot_start(*next, cx)),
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

        let tray_supported = crate::tray::tray_supported()
            && self
                .tray
                .as_ref()
                .is_some_and(crate::tray::TrayHandle::visual);
        let mut rows = vec![language, appearance_row, accent];
        if appearance::materials_configurable() {
            rows.push(backdrop_row);
        }
        rows.push(autostart);
        if tray_supported {
            rows.push(close_tray);
        }
        let mut options_card = v_flex()
            .rounded(tokens::SUBCARD_RADIUS)
            .bg(theme.secondary)
            .border_1()
            .border_color(theme.border)
            .px_3()
            .py_2()
            .gap_2();
        let last_row = rows.len().saturating_sub(1);
        for (index, row) in rows.into_iter().enumerate() {
            options_card = options_card.child(row);
            if index != last_row {
                options_card = options_card.child(horizontal_rule(cx));
            }
        }

        let intro = {
            let cfg = self.core.config.read();
            if super::opens_port(cfg.active_engine) {
                tr::welcome_listener(cfg.mixed_listen_addr.clone())
            } else {
                tr::welcome_engine().to_owned()
            }
        };
        let start = Button::new("welcome-start")
            .primary()
            .text_label(tr::welcome_start())
            .on_click(cx.listener(|app, _, _, cx| {
                app.finish_onboarding();
                cx.notify();
            }));
        let panel = v_flex()
            .id("welcome")
            .role(Role::Dialog)
            .aria_label(tr::welcome_title())
            .aria_description(tr::welcome_body())
            .max_h_full()
            .p_5()
            .gap_4()
            .rounded(tokens::CARD_RADIUS)
            .bg(theme.popover)
            .border_1()
            .border_color(theme.input)
            .shadow_lg()
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_3()
                    .child(
                        img(assets::LOGO_PNG_PATH)
                            .size(px(40.))
                            .rounded(px(10.))
                            .object_fit(ObjectFit::Contain)
                            .flex_shrink_0(),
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
            .child(
                v_flex()
                    .id("welcome-options")
                    .flex_auto()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap_4()
                    .child(options_card.flex_shrink_0())
                    .child(hint(intro, cx)),
            )
            .child(h_flex().flex_shrink_0().justify_end().child(start));
        let panel = resizable::dialog(self, SPEC, panel, cx);

        let dialog: AnyElement =
            if self.animations && !crate::core::os_is("linux") && !cx.reduce_motion() {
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

#[cfg(test)]
mod tests {
    use crate::i18n::{settings as tr, with_locale, Locale};

    #[test]
    fn welcome_dialog_has_a_localized_name_and_description() {
        for locale in Locale::ALL {
            with_locale(locale, || {
                assert!(!tr::welcome_title().is_empty());
                assert!(!tr::welcome_body().is_empty());
            });
        }
    }
}
