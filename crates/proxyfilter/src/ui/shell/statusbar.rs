//! One line at the bottom of every page: version, engine, a few figures, and
//! how often the window refreshes.
use super::{NavTab, ProxyFilterApp};
use crate::format::{format_bytes, format_duration_ns};
use crate::i18n::{self, desk, settings as settings_tr, shell as tr};
use crate::ui::prefs::REFRESH_CHOICES;
use crate::ui::views::settings::Group;
use crate::ui::widgets::control::{menu_item, ControlExt};
use crate::ui::ToolTab;
use crate::ui::{palette, tokens};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    menu::DropdownMenu,
    theme::ActiveTheme,
    tooltip::Tooltip,
    Icon, Sizable, StyledExt,
};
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
    settings_tr::language_name(i18n::current()).to_owned()
}

fn memory_text(kib: u64) -> String {
    if kib == 0 {
        "—".to_owned()
    } else {
        format_bytes(kib.saturating_mul(1024))
    }
}

/// A quiet name and its figure.
fn metric(id: &'static str, name: &'static str, value: String, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    h_flex()
        .id(id)
        .role(Role::Label)
        .aria_value(format!("{name} {value}"))
        .flex_shrink_0()
        .gap_1()
        .whitespace_nowrap()
        .text_color(theme.muted_foreground)
        .child(name)
        .child(div().text_color(theme.foreground).child(value))
}

/// A rounded chip that goes somewhere.
fn pill(id: &'static str, name: impl Into<SharedString>, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    let (hover, primary) = (theme.secondary_hover, theme.primary);
    h_flex()
        .id(id)
        .tab_index(0)
        .role(Role::Button)
        .aria_label(name)
        .focus_visible(move |s| s.border_1().border_color(primary))
        .flex_shrink_0()
        .h(px(22.))
        .px_2()
        .gap_1p5()
        .items_center()
        .rounded_full()
        .bg(theme.secondary)
        .border_1()
        .border_color(theme.border)
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
}

impl ProxyFilterApp {
    pub(super) fn statusbar(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let snap = &self.snapshot;
        let left = h_flex()
            .items_center()
            .gap_3()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .child(self.version_pill(cx))
            .child(self.engine_pill(cx))
            .child(metric(
                "statusbar-connections",
                desk::sb_active(),
                snap.active_connections.to_string(),
                cx,
            ))
            // The narrowest windows have no room for a second figure; a cut
            // one reads worse than none.
            .when(self.content_w >= px(560.), |row| {
                row.child(metric(
                    "statusbar-memory",
                    desk::sb_memory(),
                    memory_text(snap.daemon_rss_kb),
                    cx,
                ))
            })
            .when(!self.compact && snap.avg_rule_eval_ns > 0, |row| {
                row.child(metric(
                    "statusbar-eval",
                    desk::sb_match(),
                    format_duration_ns(snap.avg_rule_eval_ns),
                    cx,
                ))
            })
            .when(!self.compact, |row| {
                row.child(metric(
                    "statusbar-total",
                    desk::sb_total(),
                    format_bytes(snap.total_down_bytes + snap.total_up_bytes),
                    cx,
                ))
            });

        let theme = cx.theme();
        let hover_bg = theme.secondary_hover;
        let fg = theme.foreground;
        let holding = match self.active_tab {
            NavTab::Connections => self.conn_hover_frozen() || self.conn_view.order_held(),
            NavTab::Tools => {
                self.tool_tab == ToolTab::Sockets
                    && (self.port_lookup.order_held()
                        || self.port_lookup.auto_frozen(self.desk.hold_order))
            }
            NavTab::Rules => self.rules_listed() && self.desk.hold_order && self.rules_hovered,
            NavTab::Proxies => {
                self.node.is_none()
                    && self.group.is_none()
                    && self.chain.is_none()
                    && self.desk.hold_order
                    && self.proxies_hovered
            }
            _ => false,
        };
        let right = h_flex()
            .items_center()
            .gap_2()
            .flex_shrink_0()
            // A pill in the accent, so it is seen beside the table that
            // stopped sorting; narrow windows keep the pointer icon alone.
            .when(holding, |row| {
                row.child(
                    h_flex()
                        .id("statusbar-order-held")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .gap_1()
                        .items_center()
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .border_1()
                        .border_color(theme.primary.opacity(0.32))
                        .bg(theme.primary.opacity(0.08))
                        .text_color(theme.foreground)
                        .child(
                            Icon::new(AssetIcon::MousePointer2)
                                .with_size(px(11.))
                                .text_color(theme.primary),
                        )
                        .when(!self.compact, |pill| pill.child(desk::order_held()))
                        .tooltip(|window, cx| {
                            Tooltip::new(desk::order_held_hint()).build(window, cx)
                        }),
                )
            })
            .when(self.ui_scale != crate::ui::zoom::DEFAULT, |row| {
                row.child(
                    div()
                        .text_color(theme.muted_foreground)
                        .child(format!("{}%", self.ui_scale)),
                )
            })
            // In a narrow window the figures on the left need the room; the
            // language stays one click away in Settings.
            .when(!self.nav_icon_only && self.content_w >= px(660.), |row| {
                row.child(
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
                        .hover(move |s| s.bg(hover_bg).text_color(fg))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_settings(super::super::SettingsTab::General);
                            this.show_settings_group(Group::Look, window, cx);
                        }))
                        .max_w(px(if self.compact { 106. } else { 188. }))
                        .truncate()
                        .child(language_chip(self)),
                )
            })
            .child(self.refresh_pill(cx));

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

    fn version_pill(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let color = cx.theme().muted_foreground;
        pill("statusbar-version", tr::open_about(crate::VERSION), cx)
            .text_color(color)
            .tooltip(|window, cx| Tooltip::new(desk::version_tip(crate::VERSION)).build(window, cx))
            .on_click(cx.listener(|this, _, _, cx| {
                this.open_settings(super::super::SettingsTab::About);
                cx.notify();
            }))
            .child(concat!("v", env!("PF_DISPLAY_VERSION")))
    }

    /// Which engine or port is at work; opens the page that controls it.
    fn engine_pill(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme();
        // The selection with what is stacked on it, and the main port's
        // address when the selection opens it.
        let (active, mode, address) = {
            let cfg = self.core.config.read();
            (
                cfg.active_engine,
                SharedString::from(super::super::stack_label(&cfg)),
                super::super::serves_main_port(&cfg).then(|| self.core.main_address(&cfg)),
            )
        };
        let ports = self.core.running_ports();
        let status = self.core.display_status();
        let ports_only = ports > 0 && self.core.engine_status() == EngineStatus::Stopped;
        let mode = if ports_only {
            SharedString::from(tr::ports())
        } else {
            mode
        };
        let shown = if ports_only {
            proxyfilter_core::EngineMode::MixedInbound
        } else {
            active
        };
        let address = address.filter(|_| !ports_only);
        let (dot, state) = match status {
            EngineStatus::Running => (theme.success, tr::running()),
            EngineStatus::StubReady => (theme.warning, tr::unavailable()),
            EngineStatus::Degraded => (theme.danger, tr::degraded()),
            EngineStatus::Stopped => (theme.muted_foreground, tr::stopped()),
        };
        let tip: SharedString = match &address {
            Some(address) => tr::listener_tip(address).into(),
            None if ports > 0 => tr::port_count(ports).into(),
            None => tr::engine_tip().into(),
        };
        let muted = theme.muted_foreground;
        pill("statusbar-engine", format!("{mode} · {state} · {tip}"), cx)
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, _, cx| {
                let to_ports =
                    ports > 0 || super::super::opens_port(this.core.config.read().active_engine);
                this.navigate(if to_ports {
                    NavTab::Ports
                } else {
                    NavTab::Engines
                });
                cx.notify();
            }))
            .child(div().size(px(6.)).rounded_full().bg(dot))
            .child(
                super::super::mode_icons::mode_icon(shown)
                    .with_size(px(13.))
                    .text_color(muted),
            )
            .child(div().font_medium().child(mode))
            .child(
                div()
                    .id("statusbar-engine-status")
                    .role(Role::Status)
                    .aria_label(state)
                    .text_color(muted)
                    .child(state),
            )
            .when(ports > 0, |pill| {
                pill.child(div().text_color(muted).child(tr::port_count(ports)))
            })
            .when_some(address.filter(|_| !self.compact), |pill, address| {
                pill.child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .text_color(muted)
                        .child(
                            Icon::new(AssetIcon::EthernetPort)
                                .with_size(px(12.))
                                .text_color(muted),
                        )
                        .child(address),
                )
            })
    }

    /// The interval, a click away from another one, and a pause button.
    fn refresh_pill(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let paused = self.desk.paused;
        let every = self.desk.refresh_secs;
        let color = if paused { theme.warning } else { theme.success };
        let app = cx.weak_entity();
        let interval = Button::new("statusbar-refresh")
            .ghost()
            .dense()
            .h(px(20.))
            .px_1p5()
            .tooltip(desk::refresh_pick())
            .accessibility_label(desk::refresh_pick())
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .text_size(tokens::CAPTION)
                    .child(div().size(px(6.)).rounded_full().bg(color))
                    .child(if paused {
                        desk::refresh_paused().to_owned()
                    } else {
                        desk::every(every)
                    })
                    .child(Icon::new(AssetIcon::ChevronUp).with_size(px(11.))),
            )
            .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
                REFRESH_CHOICES.into_iter().fold(menu, |menu, secs| {
                    let app = app.clone();
                    menu.item(
                        menu_item(desk::every(secs))
                            .checked(!paused && every == secs)
                            .on_click(move |_, _, cx| {
                                let _ = app.update(cx, |app, cx| {
                                    app.set_refresh_secs(secs);
                                    cx.notify();
                                });
                            }),
                    )
                })
            });
        let tip = if paused {
            desk::resume()
        } else {
            desk::pause()
        };
        let pause = Button::new("statusbar-pause")
            .ghost()
            .dense()
            .h(px(20.))
            .w(px(22.))
            .px_0()
            .icon(
                Icon::new(if paused {
                    AssetIcon::Play
                } else {
                    AssetIcon::Pause
                })
                .with_size(px(12.)),
            )
            .tooltip(tip)
            .accessibility_label(tip)
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_refresh();
                cx.notify();
            }));
        h_flex()
            .h(px(22.))
            .items_center()
            .rounded_full()
            .border_1()
            .border_color(if paused {
                theme.warning.opacity(0.6)
            } else {
                theme.border
            })
            .bg(if paused {
                palette::status_tint(theme.warning, theme.is_dark())
            } else {
                theme.secondary
            })
            .px_0p5()
            .child(interval)
            .child(div().w(px(1.)).h(px(12.)).bg(theme.border))
            .child(pause)
    }

    pub(in crate::ui) fn open_settings(&mut self, tab: super::super::SettingsTab) {
        self.settings_tab = tab;
        self.navigate(NavTab::Settings);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn resident_memory_is_present_even_when_the_os_cannot_sample_it() {
        assert_eq!(super::memory_text(0), "—");
        assert_eq!(super::memory_text(43520), "42.5 MiB");
    }

    #[test]
    fn statusbar_links_have_localized_names_in_every_language() {
        use crate::i18n::{shell as tr, with_locale, Locale};
        for locale in Locale::ALL {
            with_locale(locale, || {
                let lang = tr::open_language_settings();
                let about = tr::open_about(crate::VERSION);
                assert!(!lang.is_empty());
                assert!(
                    about.contains(crate::VERSION),
                    "version must stay verbatim: {about}"
                );
            });
        }
    }
}
