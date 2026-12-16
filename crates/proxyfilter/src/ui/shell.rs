//! Window chrome: frameless glass titlebar, animated sidebar, airy page header,
//! smooth directional page enter transitions and theme change ripple.
mod busy;
pub(super) mod frame;
mod ripple;
mod scroll;
mod sidebar;
mod statusbar;
mod titlebar;
pub(super) mod toast;

pub(super) use scroll::PageScrolls;
pub(super) use sidebar::NavBounds;
pub(super) use toast::{ToastItem, ToastKind};

use super::components::hint;
use super::{palette, tokens, typography, views, ProxyFilterApp};
use crate::i18n::{common, shell as tr};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::base::animation::{cubic_bezier, EffectTransition};
use gpui_kit::component::{
    h_flex, scroll::ScrollableElement, theme::ActiveTheme, v_flex, IconName, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::RuleAction;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum NavTab {
    Overview = 0,
    Connections = 1,
    Rules = 2,
    Proxies = 3,
    Engines = 4,
    Protection = 5,
    Settings = 6,
}

impl NavTab {
    fn label(self) -> (&'static str, AssetIcon) {
        match self {
            Self::Overview => (tr::overview(), AssetIcon::LayoutDashboard),
            Self::Connections => (tr::connections(), AssetIcon::Activity),
            Self::Rules => (tr::rules(), AssetIcon::Split),
            Self::Proxies => (tr::proxies(), AssetIcon::Globe),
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
            Self::Engines => views::engines::render(app, cx).into_any_element(),
            Self::Protection => views::protection::render(app, cx).into_any_element(),
            Self::Settings => views::settings::render(app, cx).into_any_element(),
        }
    }
}

pub(super) fn action_label(action: &RuleAction) -> &'static str {
    match action {
        RuleAction::Direct => common::direct(),
        RuleAction::Block => common::block(),
        RuleAction::DirectNic(_) => common::direct_nic(),
        RuleAction::Proxy(_) => tr::via_proxy(),
        RuleAction::AdaptiveGroup {
            fallback_direct: true,
            ..
        } => tr::adaptive_direct(),
        RuleAction::AdaptiveGroup { .. } => tr::adaptive_only(),
    }
}

impl ProxyFilterApp {
    /// Pages whose main content is a dense table own their scrolling.
    fn fills_viewport(&self) -> bool {
        match self.active_tab {
            NavTab::Connections => true,
            NavTab::Rules => self.rules_fill_viewport(),
            NavTab::Proxies => self.node.is_none() && self.group.is_none(),
            _ => false,
        }
    }

    /// Lightweight translucent page heading replacing the old opaque top slab.
    fn page_header(&self, inset: Pixels, cx: &Context<Self>) -> Div {
        let (action, scope) = {
            let cfg = self.core.config.read();
            // Port modes only see apps pointed at the port; the others see every app.
            let scope = if super::opens_port(cfg.active_engine) {
                tr::scope()
            } else {
                tr::scope_system()
            };
            let effective_default = if cfg.default_rule_enabled {
                &cfg.default_action
            } else {
                &RuleAction::Direct
            };
            (action_label(effective_default), scope)
        };
        let diagnostic = self.core.diagnostic();
        let has_notice = diagnostic.is_some();

        v_flex()
            .flex_shrink_0()
            .px(inset)
            .pt_3()
            .pb_1()
            // A persistent system diagnostic gets the same breathing room under
            // the title as the page content gets under it. Transient feedback
            // renders as floating top-center toasts so pages never jump.
            .when(has_notice, |header| header.gap_2p5().pb_0())
            .when(!has_notice, |header| header.gap_1p5())
            .child(
                h_flex()
                    .items_baseline()
                    .justify_between()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .font_family(typography::display_family())
                            .text_size(tokens::PAGE_TITLE)
                            .font_semibold()
                            .text_color(cx.theme().foreground)
                            .child(self.active_tab.label().0),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(hint(scope, cx))
                            .child(hint("·", cx))
                            .child(
                                div()
                                    .text_size(tokens::CAPTION)
                                    .font_medium()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(tr::fallback(action)),
                            ),
                    ),
            )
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
                        .child(notice(message.into(), true, cx)),
                )
            })
    }
}

fn notice(message: SharedString, failed: bool, cx: &App) -> Div {
    let theme = cx.theme();
    let (icon, color) = if failed {
        (IconName::CircleAlert, theme.danger)
    } else {
        (IconName::Info, theme.link)
    };
    h_flex()
        .items_start()
        .flex_shrink_0()
        .gap_2()
        .text_size(tokens::CAPTION)
        .text_color(color)
        .child(icon)
        .child(div().flex_1().min_w_0().child(message))
}

impl Render for ProxyFilterApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.compact = window.viewport_size().width < tokens::COMPACT_BELOW;
        self.wide = window.viewport_size().width >= tokens::WIDE_FROM;
        self.track_window_geometry(window);
        self.tick_toasts(window, cx);
        let inset = if self.compact {
            tokens::COMPACT_INSET
        } else {
            tokens::PAGE_INSET
        };
        // Pages sit on one content layer over the Mica base, as in WinUI apps: a hairline
        // on the top, left and bottom edges and rounded corners facing the sidebar.
        let pane = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .bg(palette::content_layer(cx))
            .border_t_1()
            .border_l_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .rounded_tl(tokens::CARD_RADIUS)
            .rounded_bl(tokens::CARD_RADIUS);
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
            .child(self.titlebar(window, cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(self.sidebar(window, cx))
                    .child(pane),
            )
            .child(self.statusbar(cx));
        // Keep `welcome` at a stable child slot before the transient overlays
        // so toggling theme inside Welcome never resets its enter transition.
        if !self.onboarded {
            root = root.child(self.welcome(cx));
        }
        if let Some(modal) = views::profiles::modal::render(self, cx) {
            root = root.child(modal);
        }
        if let Some(modal) = views::confirm_modal::render(self, cx) {
            root = root.child(modal);
        }
        if let Some(toasts) = toast::layer(self, cx) {
            root = root.child(toasts);
        }
        if let Some(ripple) = self.ripple.as_ref() {
            root = root.child(ripple::ripple_view(ripple));
        }
        root
    }
}

#[cfg(test)]
mod tests;
