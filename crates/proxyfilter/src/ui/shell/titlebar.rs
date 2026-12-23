//! The app's own title bar: brand, live listener pill, always-on-top pin and
//! the caption buttons, and it moves the window. On macOS the traffic lights
//! sit at its left in place of the brand. Under a Linux window manager frame
//! it is a plain toolbar; see [`frame`].
use super::frame::{self, Captions, Chrome};
use super::{NavTab, ProxyFilterApp};
use crate::format::format_bps;
use crate::i18n::shell as tr;
use crate::ui::{assets, palette, tokens};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    h_flex, theme::ActiveTheme, tooltip::Tooltip, GlobalState, Icon, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_engine::EngineStatus;

impl ProxyFilterApp {
    pub(super) fn titlebar(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme();
        // Only the opt-in port modes have an address to show.
        let (mode, addr) = {
            let cfg = self.core.config.read();
            (
                super::super::mode_label(cfg.active_engine),
                super::super::opens_port(cfg.active_engine).then(|| cfg.mixed_listen_addr.clone()),
            )
        };
        let active_ports = self.core.running_ports();
        let status = self.core.display_status();
        let ports_only = active_ports > 0 && self.core.engine_status() == EngineStatus::Stopped;
        let mode = if ports_only { tr::ports() } else { mode };
        let addr = addr.filter(|_| !ports_only);
        let dot_color = match status {
            EngineStatus::Running => theme.success,
            EngineStatus::StubReady => theme.warning,
            EngineStatus::Degraded => theme.danger,
            EngineStatus::Stopped => theme.muted_foreground,
        };
        let side_w = if self.compact {
            tokens::COMPACT_SIDEBAR_WIDTH
        } else {
            tokens::SIDEBAR_WIDTH
        };

        // The leading cell spans the sidebar and holds the brand where we draw
        // the frame. On macOS the traffic lights sit here instead, and under a
        // window manager frame the sidebar header names the window.
        let chrome = Chrome::for_window(window);
        let brand = h_flex()
            .w(side_w)
            .flex_shrink_0()
            .h_full()
            .pl(if chrome == Chrome::Overlay {
                tokens::TRAFFIC_LIGHT_INSET
            } else {
                px(12.)
            })
            .pr_2()
            .gap_2()
            .items_center()
            .when(chrome.brand_in_title_row(), |row| {
                row.child(
                    img(assets::LOGO_PNG_PATH)
                        .size(px(20.))
                        .rounded(px(5.))
                        .object_fit(ObjectFit::Contain)
                        .flex_shrink_0(),
                )
                .child(
                    div()
                        .text_size(tokens::BODY)
                        .font_semibold()
                        .text_color(theme.foreground)
                        .child("ProxyFilterGUI"),
                )
            });

        let tip_text: SharedString = match &addr {
            Some(addr) => tr::listener_tip(addr).into(),
            None if active_ports > 0 => tr::port_count(active_ports).into(),
            None => tr::engine_tip().into(),
        };
        let mc = palette::metric_colors(cx);
        let live_rates =
            (status == EngineStatus::Running && !self.compact && !self.snapshot.history.is_empty())
                .then(|| {
                    (
                        format!("↓ {}", format_bps(self.snapshot.current_down_bps)),
                        format!("↑ {}", format_bps(self.snapshot.current_up_bps)),
                    )
                });
        let status_pill = h_flex()
            .id("titlebar-listener-pill")
            .role(Role::Button)
            .tab_index(0)
            .focus_visible(|s| s.border_1().border_color(cx.theme().primary))
            .aria_label(tip_text.clone())
            .h(px(24.))
            .px_2p5()
            .gap_1p5()
            .items_center()
            .rounded_full()
            .bg(theme.secondary)
            .border_1()
            .border_color(theme.border)
            .text_size(tokens::CAPTION)
            .text_color(theme.muted_foreground)
            .hover(move |s| s.bg(theme.secondary_hover).text_color(theme.foreground))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .tooltip(move |window, cx| Tooltip::new(tip_text.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, _, cx| {
                let ports = active_ports > 0
                    || super::super::opens_port(this.core.config.read().active_engine);
                this.navigate(if ports {
                    NavTab::Ports
                } else {
                    NavTab::Engines
                });
                cx.notify();
            }))
            .child(div().size(px(6.)).rounded_full().bg(dot_color))
            .child(div().font_medium().text_color(theme.foreground).child(mode))
            .when(active_ports > 0, |pill| {
                pill.child(div().child("·"))
                    .child(tr::port_count(active_ports))
            })
            .when_some(addr, |pill, addr| {
                pill.child(div().child("·")).child(div().child(addr))
            })
            .when_some(live_rates, |pill, (down, up)| {
                pill.child(div().text_color(theme.border).child("|"))
                    .child(div().text_color(mc.down).child(down))
                    .child(div().text_color(mc.up).child(up))
            });

        // Keep the drag hitbox separate from `caption_controls`: GPUI scans
        // `window_control_hitboxes` in forward paint order, so a parent `Drag`
        // area would shadow child `Min`/`Max`/`Close` buttons on Windows.
        let drag = frame::drag_row(
            h_flex()
                .id("window-titlebar-drag")
                .flex_1()
                .h_full()
                .min_w_0()
                .items_center()
                .child(brand)
                .child(
                    h_flex()
                        .flex_1()
                        .h_full()
                        .min_w_0()
                        .px_2()
                        .items_center()
                        .justify_center()
                        .child(status_pill),
                ),
            chrome,
            cx,
        );

        h_flex()
            .id("window-titlebar")
            .w_full()
            .h(tokens::TITLEBAR_HEIGHT)
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                GlobalState::suppress_text_selection(cx)
            })
            .child(drag)
            .child(self.caption_controls(window, cx))
    }

    fn caption_controls(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let hover_plain = theme.secondary_hover;
        let active_plain = theme.secondary_active;
        let fg = theme.foreground;

        let app_entity = cx.entity();
        let native_btn = move |id: &'static str,
                               area: WindowControlArea,
                               icon: IconName,
                               close: bool,
                               maximized: bool| {
            let (hover_bg, press_bg, hover_fg) = if close {
                (theme.danger, theme.danger_active, theme.danger_foreground)
            } else {
                (hover_plain, active_plain, fg)
            };
            let button = div()
                .id(id)
                .w(tokens::CAPTION_WIDTH)
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(fg)
                .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                .active(move |s| s.bg(press_bg).text_color(hover_fg))
                .child(Icon::new(icon).small());
            frame::app_caption_action(button, area, &app_entity, maximized)
        };
        let captions = Captions::for_window(window);

        let pinned = self.always_on_top;
        let pin_tip = if pinned {
            tr::unpin_on_top()
        } else {
            tr::pin_on_top()
        };
        let pin_btn = div()
            .id("caption-pin")
            .tab_index(0)
            .role(Role::Button)
            .aria_toggled(if pinned {
                Toggled::True
            } else {
                Toggled::False
            })
            .focus_visible(|s| s.border_1().border_color(theme.primary))
            .aria_label(pin_tip)
            .w(tokens::CAPTION_WIDTH)
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .text_color(if pinned { theme.primary } else { fg })
            .hover(move |s| s.bg(hover_plain))
            .active(move |s| s.bg(active_plain))
            .tooltip(move |window, cx| Tooltip::new(pin_tip).build(window, cx))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, window, cx| {
                this.toggle_always_on_top(window, cx);
            }))
            .child(
                Icon::new(if pinned {
                    AssetIcon::Pin
                } else {
                    AssetIcon::PinOff
                })
                .with_size(px(14.)),
            );

        let max_icon = if window.is_maximized() {
            IconName::WindowRestore
        } else {
            IconName::WindowMaximize
        };

        #[cfg(target_os = "linux")]
        let show_pin = !self.compact && !crate::system::is_wayland_window(window);
        #[cfg(not(target_os = "linux"))]
        let show_pin = !self.compact;
        h_flex().h_full().flex_shrink_0().items_start().child(
            h_flex()
                .h(tokens::CAPTION_HEIGHT)
                .when(show_pin, |row| row.child(pin_btn))
                .when(captions.min, |row| {
                    row.child(native_btn(
                        "caption-min",
                        WindowControlArea::Min,
                        IconName::WindowMinimize,
                        false,
                        false,
                    ))
                })
                .when(captions.max, |row| {
                    row.child(native_btn(
                        "caption-max",
                        WindowControlArea::Max,
                        max_icon,
                        false,
                        window.is_maximized(),
                    ))
                })
                .when(captions.close, |row| {
                    row.child(native_btn(
                        "caption-close",
                        WindowControlArea::Close,
                        IconName::WindowClose,
                        true,
                        false,
                    ))
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use crate::i18n::{shell as tr, with_locale, Locale};

    #[test]
    fn caption_buttons_have_localized_accessible_names() {
        for locale in Locale::ALL {
            with_locale(locale, || {
                for name in [
                    tr::caption_minimize(),
                    tr::caption_maximize(),
                    tr::caption_restore(),
                    tr::caption_close(),
                ] {
                    assert!(!name.is_empty());
                }
            });
        }
    }
}
