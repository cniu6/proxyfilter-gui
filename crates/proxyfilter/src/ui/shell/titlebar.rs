//! The app's own title bar: brand, the page's search box, always-on-top pin
//! and the caption buttons, and it moves the window. On macOS the traffic lights
//! sit at its left in place of the brand. Under a Linux window manager frame
//! it is a plain toolbar; see [`frame`].
use super::frame::{self, Captions, Chrome};
use super::{NavTab, ProxyFilterApp};
use crate::i18n::{desk, port_lookup as ports, shell as tr};
use crate::ui::fields::Field;
use crate::ui::widgets::control::search_input;
use crate::ui::{assets, tokens, ToolTab};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    h_flex, theme::ActiveTheme, tooltip::Tooltip, GlobalState, Icon, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Half the row belongs to each side of the search box, so it stays centred.
const SEARCH_MIN: f32 = 220.;

impl ProxyFilterApp {
    pub(super) fn titlebar(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme();
        // On macOS the traffic lights sit at the left in place of the brand,
        // and under a window manager frame the title is already up there.
        let chrome = Chrome::for_window(window);
        let brand = h_flex()
            .min_w_0()
            .overflow_hidden()
            .h_full()
            .pl(if chrome == Chrome::Overlay {
                tokens::traffic_light_inset()
            } else {
                px(14.)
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
                .when(!self.nav_icon_only, |row| {
                    row.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(tokens::BODY)
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child("ProxyFilterGUI"),
                    )
                })
            });

        // Two separate drag areas leave the search box and the caption buttons
        // out: GPUI scans `window_control_hitboxes` in forward paint order, so
        // a `Drag` area around them would swallow their clicks on Windows.
        let left = frame::drag_row(
            h_flex()
                .id("window-titlebar-drag")
                .flex_basis(px(0.))
                .flex_grow(1.)
                .h_full()
                .min_w_0()
                .items_center()
                .child(brand),
            chrome,
            cx,
        );
        let right = frame::drag_row(
            h_flex()
                .id("window-titlebar-drag-end")
                .flex_1()
                .h_full()
                .min_w_0(),
            chrome,
            cx,
        );
        let search = self.page_search().map(|(field, label)| {
            // A narrow window gives the box a larger share, so its hint fits.
            let share = if self.compact { 0.46 } else { 0.36 };
            let width = (f32::from(window.viewport_size().width) * share)
                .clamp(SEARCH_MIN, f32::from(tokens::SEARCH_WIDTH));
            let key = if crate::core::os_is("macos") {
                "⌘F"
            } else {
                "Ctrl+F"
            };
            div()
                .id("page-search")
                .w(px(width))
                .flex_shrink(1.)
                .min_w(px(140.))
                .child(search_input(&field.entity(), label).key_hint(key))
        });

        h_flex()
            .id("window-titlebar")
            .w_full()
            .h(tokens::TITLEBAR_HEIGHT)
            .flex_shrink_0()
            .items_center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                GlobalState::suppress_text_selection(cx)
            })
            .child(left)
            .children(search)
            .child(
                h_flex()
                    .flex_basis(px(0.))
                    .flex_grow(1.)
                    .h_full()
                    .min_w_0()
                    .child(right)
                    .child(self.caption_controls(window, cx)),
            )
    }

    /// The field that searches the open page, with its accessible name. Pages
    /// without a list have none.
    pub(super) fn page_search(&self) -> Option<(&Field, &'static str)> {
        match self.active_tab {
            NavTab::Connections => Some((&self.conn_search, desk::search_conns())),
            NavTab::Rules if self.rules_listed() => {
                Some((&self.rule_screen.search, desk::search_rules()))
            }
            NavTab::Proxies
                if self.node.is_none() && self.group.is_none() && self.chain.is_none() =>
            {
                Some((&self.proxy_search, desk::search_proxies()))
            }
            NavTab::Tools if self.tool_tab == ToolTab::Sockets => {
                Some((&self.port_lookup.search, ports::search_placeholder()))
            }
            _ => None,
        }
    }

    /// Ctrl+F: this page's search, or the connection list where there is none.
    pub(super) fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_tab == NavTab::Settings {
            let search = self.settings_page.search().entity();
            search.update(cx, |input, cx| input.focus(window, cx));
            return;
        }
        if self.page_search().is_none() {
            self.open_page(NavTab::Connections);
        }
        if let Some((field, _)) = self.page_search() {
            field
                .entity()
                .update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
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
            .focus_visible(|s| s.border_1().border_color(theme.ring))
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
        let show_pin = !self.compact && !cfg!(target_arch = "wasm32");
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
