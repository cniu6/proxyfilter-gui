//! Window chrome: title bar with the page search, page tabs (or the sidebar),
//! status bar, directional page transitions and the theme change ripple.
mod busy;
mod desk;
pub(super) mod frame;
pub(super) mod keys;
mod navbar;
pub(super) mod pagebar;
mod ripple;
mod scroll;
mod shortcuts;
mod sidebar;
mod statusbar;
mod titlebar;
pub(super) mod toast;

pub(super) use desk::Desk;
pub(super) use scroll::PageScrolls;
pub(super) use sidebar::NavBounds;
pub(super) use toast::{ToastItem, ToastKind};

use super::widgets::control::ControlExt;
use super::{palette, tokens, typography, views, ProxyFilterApp};
use crate::i18n::shell as tr;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::base::animation::{cubic_bezier, EffectTransition};
use gpui_kit::base::FocusTrapElement;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    scroll::ScrollableElement,
    theme::ActiveTheme,
    v_flex, IconName,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum NavTab {
    Overview = 0,
    Connections = 1,
    Rules = 2,
    Proxies = 3,
    Ports = 4,
    Engines = 5,
    Protection = 6,
    Tools = 7,
    Settings = 8,
}

impl NavTab {
    fn label(self) -> (&'static str, AssetIcon) {
        match self {
            Self::Overview => (tr::overview(), AssetIcon::LayoutDashboard),
            Self::Connections => (tr::connections(), AssetIcon::Activity),
            Self::Rules => (tr::rules(), AssetIcon::Split),
            Self::Proxies => (tr::proxies(), AssetIcon::Globe),
            Self::Ports => (tr::ports(), AssetIcon::EthernetPort),
            Self::Tools => (tr::network_tools(), AssetIcon::SquareTerminal),
            Self::Engines => (tr::engines(), AssetIcon::Radio),
            Self::Protection => (tr::protection(), AssetIcon::ShieldCheck),
            Self::Settings => (tr::settings(), AssetIcon::Settings),
        }
    }

    fn page(self, app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> AnyElement {
        match self {
            Self::Overview => views::overview::render(app, cx).into_any_element(),
            Self::Connections => views::connections::render(app, cx).into_any_element(),
            Self::Rules => views::rules::render(app, cx).into_any_element(),
            Self::Proxies => views::proxies::render(app, cx).into_any_element(),
            Self::Ports => views::port_system::render(app, cx).into_any_element(),
            Self::Tools => views::tools::render(app, cx).into_any_element(),
            Self::Engines => views::engines::render(app, cx).into_any_element(),
            Self::Protection => views::protection::render(app, cx).into_any_element(),
            Self::Settings => views::settings::render(app, cx).into_any_element(),
        }
    }
}

impl ProxyFilterApp {
    /// Pages whose main content is a dense table own their scrolling.
    fn fills_viewport(&self) -> bool {
        if !self.tables_fill() && self.active_tab != NavTab::Settings {
            return false;
        }
        match self.active_tab {
            NavTab::Connections => true,
            // Its rail and its column scroll by themselves.
            NavTab::Settings => true,
            NavTab::Rules => self.rules_fill_viewport(),
            NavTab::Proxies => self.node.is_none() && self.group.is_none() && self.chain.is_none(),
            _ => false,
        }
    }

    /// Dense tables fill the window unless it is both narrow and short: there
    /// their wrapped filters leave no room, so the page scrolls instead and
    /// each table keeps a fixed, readable height.
    pub(in crate::ui) fn tables_fill(&self) -> bool {
        !(self.compact && self.short)
    }

    /// Translucent notice strip; the page title lives in the top band aligned
    /// with the sidebar brand row, so without diagnostics this collapses to
    /// nothing. Transient feedback renders as floating top-center toasts.
    fn page_header(&self, inset: Pixels, cx: &Context<Self>) -> Div {
        let diagnostic = self.core.diagnostic();
        let has_notice = diagnostic.is_some();

        v_flex()
            .flex_shrink_0()
            .px(inset)
            .when(has_notice, |header| header.pt_3().gap_2p5())
            .when_some(diagnostic, |header, message| {
                header.child(
                    v_flex()
                        .max_h(tokens::NOTICE_LIMIT)
                        .overflow_y_scrollbar()
                        .id(("notices", self.active_tab as usize))
                        .p_2()
                        .rounded(tokens::ROW_RADIUS)
                        .bg(cx.theme().secondary)
                        .border_1()
                        .border_color(cx.theme().border)
                        .gap_1()
                        .child(
                            h_flex()
                                .items_start()
                                .gap_2()
                                .child(notice(message.into(), cx).flex_1())
                                .when(self.core.has_recovery_notice(), |row| {
                                    row.child(
                                        Button::new("dismiss-recovery-notice")
                                            .ghost()
                                            .dense()
                                            .icon(IconName::Close)
                                            .tooltip(crate::i18n::common::close())
                                            .accessibility_label(crate::i18n::common::close())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.core.dismiss_recovery_notice();
                                                cx.notify();
                                            })),
                                    )
                                }),
                        ),
                )
            })
    }
}

fn notice(message: SharedString, cx: &App) -> Div {
    let theme = cx.theme();
    h_flex()
        .items_start()
        .flex_shrink_0()
        .gap_2()
        .text_size(tokens::CAPTION)
        .text_color(theme.danger)
        .child(IconName::CircleAlert)
        .child(div().flex_1().min_w_0().child(message))
}

impl Render for ProxyFilterApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport_width = window.viewport_size().width;
        self.compact = viewport_width < tokens::COMPACT_BELOW;
        self.short = window.viewport_size().height < tokens::SHORT_BELOW;
        self.cramped = window.viewport_size().height < tokens::CRAMPED_BELOW;
        self.nav_icon_only = viewport_width < tokens::ULTRA_COMPACT_BELOW;
        self.wide = viewport_width >= tokens::WIDE_FROM;
        self.track_window_geometry(window);
        self.tick_toasts(window, cx);
        if self.busy().is_none() {
            match self.active_tab {
                NavTab::Rules => self.sync_rule_selection(cx),
                NavTab::Ports if self.ports.nics.is_none() && !self.ports.refreshing => {
                    views::ports::model::spawn_nic_refresh(&mut self.ports, window, cx)
                }
                NavTab::Proxies => {
                    self.node_batch.sync_revision(self.core.config_revision());
                }
                _ => {}
            }
        }
        self.check_on_about(window, cx);
        let inset = if self.compact {
            tokens::COMPACT_INSET
        } else {
            tokens::PAGE_INSET
        };
        let on_top = self.nav_on_top();
        let side = match (on_top, self.nav_icon_only, self.compact) {
            (true, ..) => px(0.),
            (_, true, _) => tokens::ULTRA_COMPACT_SIDEBAR_WIDTH,
            (_, _, true) => tokens::COMPACT_SIDEBAR_WIDTH,
            _ => tokens::SIDEBAR_WIDTH,
        };
        self.content_w = viewport_width - side - inset * 2.;
        // Under the tabs a page has the whole width on the window's own ground.
        // Beside the sidebar it sits on one content layer over the Mica base, as
        // in WinUI apps: a hairline on the top, left and bottom edges and rounded
        // corners facing the sidebar.
        let pane = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .when(!on_top, |pane| {
                pane.bg(palette::content_layer(cx))
                    .border_t_1()
                    .border_l_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .rounded_tl(tokens::CARD_RADIUS)
                    .rounded_bl(tokens::CARD_RADIUS)
                    .child(self.pagebar(inset, cx))
            });
        let pane = if let Some(state) = self.busy() {
            pane.child(busy::render(self.active_tab, state, inset, cx))
        } else {
            let body = self.active_tab.page(self, cx);
            let page = if self.fills_viewport() {
                PageScrolls::fill(self.active_tab, inset, body).into_any_element()
            } else {
                self.page_scrolls
                    .wrap(self.active_tab, inset, body)
                    .into_any_element()
            };
            // GPUI's timed opacity transition can remain at its first frame on
            // plain X11 (no compositor/frame callback), leaving a navigated
            // page invisible. Linux keeps instant navigation; other platforms
            // retain the enter animation.
            let animate = self.animations
                && !cfg!(target_os = "linux")
                && !cx.reduce_motion()
                && self.page_epoch > 0;
            let animated_page: AnyElement = if animate {
                EffectTransition::new(Duration::from_millis(tokens::page_enter_ms()))
                    .ease(cubic_bezier(0.1, 0.9, 0.2, 1.))
                    .slide_y(px(self.page_direction * 14.), px(0.))
                    .fade(0.0, 1.0)
                    .apply(
                        div().relative().size_full().flex().flex_col().child(page),
                        ("page-enter", self.page_epoch),
                    )
                    .into_any_element()
            } else {
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(page)
                    .into_any_element()
            };
            pane.child(self.page_header(inset, cx)).child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(animated_page),
            )
        };

        let mut root = v_flex()
            .id("proxyfilter-root")
            .size_full()
            .relative()
            .overflow_hidden()
            .font(typography::font())
            .text_size(tokens::BODY)
            .bg(palette::window_base(cx))
            .text_color(cx.theme().foreground)
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                // Clicking empty canvas clears focus rings on any input, button or switch.
                if !window.default_prevented() {
                    window.blur(cx);
                }
            })
            .on_mouse_move(cx.listener(|this, event, _, cx| this.drag_edges(event, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.end_edge_drag(cx)),
            )
            .child(self.titlebar(window, cx))
            .when(on_top, |root| root.child(self.navbar(window, cx)))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .when(!on_top, |row| row.child(self.sidebar(window, cx)))
                    .child(pane),
            )
            .child(self.statusbar(cx));
        // Only the top dialog owns the tab cycle. Restore the original opener when
        // the last layer closes, including keyboard navigation from first launch.
        let confirm = views::confirm_modal::render(self, cx)
            .or_else(|| views::ports::render_confirmation(self, cx));
        let encryption = views::settings::render_encryption_modal(self, cx);
        let profile = views::profiles::modal::render(self, cx);
        let batch_io = views::batch_io::render(self, cx);
        let tun_modal = views::engines::tun_modal::render(self, cx);
        let picker = views::rules::proc_modal::render(self, cx);
        let shortcuts = shortcuts::render(self, cx);
        let open = !self.onboarded
            || shortcuts.is_some()
            || confirm.is_some()
            || encryption.is_some()
            || profile.is_some()
            || batch_io.is_some()
            || tun_modal.is_some()
            || picker.is_some();
        if open && !self.overlay_open {
            self.overlay_return = window.focused(cx);
            self.overlay_focus.focus(window, cx);
        } else if !open && self.overlay_open {
            if let Some(handle) = self.overlay_return.take() {
                handle.focus(window, cx);
            } else {
                window.blur(cx);
            }
        }
        self.overlay_open = open;
        if !self.onboarded {
            let welcome = self.welcome(cx);
            root = root.child(
                welcome
                    .track_focus(&self.overlay_focus)
                    .focus_trap("welcome-trap", &self.overlay_focus),
            );
        }
        if let Some(modal) = profile {
            root = if confirm.is_some() {
                root.child(modal)
            } else {
                root.child(
                    modal
                        .track_focus(&self.overlay_focus)
                        .focus_trap("profile-trap", &self.overlay_focus),
                )
            };
        }
        if let Some(modal) = batch_io {
            root = if confirm.is_some() {
                root.child(modal)
            } else {
                root.child(
                    modal
                        .track_focus(&self.overlay_focus)
                        .focus_trap("batch-io-trap", &self.overlay_focus),
                )
            };
        }
        if let Some(modal) = encryption {
            root = if confirm.is_some() {
                root.child(modal)
            } else {
                root.child(
                    modal
                        .track_focus(&self.overlay_focus)
                        .focus_trap("encryption-trap", &self.overlay_focus),
                )
            };
        }
        if let Some(modal) = tun_modal {
            root = if confirm.is_some() {
                root.child(modal)
            } else {
                root.child(
                    modal
                        .track_focus(&self.overlay_focus)
                        .focus_trap("tun-settings-trap", &self.overlay_focus),
                )
            };
        }
        if let Some(modal) = picker {
            root = if confirm.is_some() {
                root.child(modal)
            } else {
                root.child(
                    modal
                        .track_focus(&self.overlay_focus)
                        .focus_trap("program-picker-trap", &self.overlay_focus),
                )
            };
        }
        if let Some(modal) = confirm {
            root = root.child(
                modal
                    .track_focus(&self.overlay_focus)
                    .focus_trap("confirm-trap", &self.overlay_focus),
            );
        }
        if let Some(modal) = shortcuts {
            root = root.child(
                modal
                    .track_focus(&self.overlay_focus)
                    .focus_trap("shortcuts-trap", &self.overlay_focus),
            );
        }
        if let Some(toasts) = toast::layer(self, cx) {
            root = root.child(toasts);
        }
        if let Some(ripple) = self.ripple.as_ref() {
            root = root.child(ripple::ripple_view(ripple));
        }
        root.children(frame::square_frame(window, cx))
            .into_any_element()
    }
}
