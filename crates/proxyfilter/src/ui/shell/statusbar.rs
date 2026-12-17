//! Compact Argus-inspired bottom status bar across all desktop pages.
use super::{NavTab, ProxyFilterApp};
use crate::format::{format_bytes, format_duration_ns};
use crate::i18n::{self, settings as settings_tr, shell as tr};
use crate::ui::tokens;
use gpui_kit::component::{h_flex, theme::ActiveTheme, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_engine::EngineStatus;

fn language_chip(app: &ProxyFilterApp) -> String {
    if let Some(tag) = &app.custom_locale {
        if let Some(info) = i18n::custom_packs().into_iter().find(|p| p.tag == *tag) {
            return info.display_name;
        }
        return tag.clone();
    }
    match i18n::current() {
        i18n::Locale::En => settings_tr::english().to_owned(),
        i18n::Locale::Zh => settings_tr::simplified_chinese().to_owned(),
        i18n::Locale::ZhTw => settings_tr::traditional_chinese().to_owned(),
        i18n::Locale::Ja => settings_tr::japanese().to_owned(),
    }
}

impl ProxyFilterApp {
    pub(super) fn statusbar(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme();
        let snap = &self.snapshot;
        let status = self.core.display_status();
        let (dot_color, status_text) = match status {
            EngineStatus::Running => (theme.success, tr::running()),
            EngineStatus::StubReady => (theme.warning, tr::unavailable()),
            EngineStatus::Degraded => (theme.danger, tr::degraded()),
            EngineStatus::Stopped => (theme.muted_foreground, tr::stopped()),
        };

        let memory = if snap.daemon_rss_kb > 0 {
            Some(tr::statusbar_mem(format_bytes(
                snap.daemon_rss_kb.saturating_mul(1024),
            )))
        } else {
            None
        };
        let eval = if snap.avg_rule_eval_ns > 0 {
            Some(tr::statusbar_eval(format_duration_ns(
                snap.avg_rule_eval_ns,
            )))
        } else {
            None
        };

        let sep = || div().text_color(theme.border).child("|");

        let mut left = h_flex()
            .items_center()
            .gap_2()
            .min_w_0()
            .child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .child(div().size(px(6.)).rounded_full().bg(dot_color))
                    .child(
                        div()
                            .id("statusbar-engine-status")
                            .role(Role::Status)
                            .aria_label(status_text)
                            .font_medium()
                            .text_color(theme.foreground)
                            .child(status_text),
                    ),
            )
            .child(sep())
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child(tr::statusbar_conns(snap.active_connections)),
            );

        if let Some(mem) = memory {
            left = left
                .child(sep())
                .child(div().text_color(theme.muted_foreground).child(mem));
        }
        if !self.compact {
            if let Some(eval_text) = eval {
                left = left
                    .child(sep())
                    .child(div().text_color(theme.muted_foreground).child(eval_text));
            }
        }

        let lang_label = language_chip(self);
        let right = h_flex()
            .items_center()
            .gap_2()
            .flex_shrink_0()
            .when(self.ui_scale != 100, |row| {
                row.child(
                    div()
                        .text_color(theme.muted_foreground)
                        .child(format!("{}%", self.ui_scale)),
                )
                .child(sep())
            })
            .child(
                div()
                    .id("statusbar-lang")
                    .tab_index(0)
                    .role(Role::Button)
                    .focus_visible(|s| s.border_1().border_color(theme.primary))
                    .px_1p5()
                    .py_0p5()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .aria_label(tr::open_language_settings())
                    .text_color(theme.muted_foreground)
                    .hover(move |s| s.bg(theme.secondary_hover).text_color(theme.foreground))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings_tab = super::super::SettingsTab::General;
                        this.navigate(NavTab::Settings);
                        cx.notify();
                    }))
                    .child(lang_label),
            )
            .when(!self.compact, |row| {
                row.child(sep()).child(
                    div()
                        .text_color(theme.muted_foreground)
                        .child(tr::statusbar_refresh()),
                )
            })
            .child(sep())
            .child(
                div()
                    .id("statusbar-version")
                    .tab_index(0)
                    .role(Role::Button)
                    .focus_visible(|s| s.border_1().border_color(theme.primary))
                    .px_1p5()
                    .py_0p5()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .aria_label(tr::open_about(env!("CARGO_PKG_VERSION")))
                    .text_color(theme.muted_foreground)
                    .hover(move |s| s.bg(theme.secondary_hover).text_color(theme.foreground))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings_tab = super::super::SettingsTab::About;
                        this.navigate(NavTab::Settings);
                        cx.notify();
                    }))
                    .child(concat!("v", env!("CARGO_PKG_VERSION"))),
            );

        h_flex()
            .id("app-statusbar")
            .w_full()
            .h(tokens::STATUSBAR_HEIGHT)
            .flex_shrink_0()
            .px_3()
            .items_center()
            .justify_between()
            .gap_3()
            .text_size(tokens::CAPTION)
            .child(left)
            .child(right)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn statusbar_links_have_localized_names_in_every_language() {
        use crate::i18n::{shell as tr, with_locale, Locale};
        for locale in Locale::ALL {
            with_locale(locale, || {
                let lang = tr::open_language_settings();
                let about = tr::open_about("0.1.0");
                assert!(!lang.is_empty());
                assert!(
                    about.contains("0.1.0"),
                    "version must stay verbatim: {about}"
                );
            });
        }
    }
}
