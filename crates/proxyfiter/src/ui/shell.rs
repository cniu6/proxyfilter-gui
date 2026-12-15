//! Window chrome: frameless glass titlebar, animated sidebar, airy page header,
//! smooth directional page enter transitions and theme change ripple.
mod busy;
mod scroll;
mod sidebar;
mod statusbar;
mod titlebar;

pub(super) use scroll::PageScrolls;
pub(super) use sidebar::NavBounds;

use super::components::hint;
use super::{appearance, palette, tokens, typography, views, ProxyFiterApp, Ripple, RipplePhase};
use crate::i18n::{common, shell as tr};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::base::animation::{cubic_bezier, EffectTransition};
use gpui_kit::component::{
    h_flex, scroll::ScrollableElement, theme::ActiveTheme, v_flex, IconName, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::RuleAction;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum NavTab {
    Overview = 0,
    Connections = 1,
    Rules = 2,
    Proxies = 3,
    NicBinding = 4,
    Engines = 5,
    Protection = 6,
    Profiles = 7,
    Settings = 8,
}

impl NavTab {
    fn label(self) -> (&'static str, AssetIcon) {
        match self {
            Self::Overview => (tr::overview(), AssetIcon::LayoutDashboard),
            Self::Connections => (tr::connections(), AssetIcon::Activity),
            Self::Rules => (tr::rules(), AssetIcon::Split),
            Self::Proxies => (tr::proxies(), AssetIcon::Globe),
            Self::NicBinding => (tr::adapters(), AssetIcon::EthernetPort),
            Self::Engines => (tr::engines(), AssetIcon::Radio),
            Self::Protection => (tr::protection(), AssetIcon::ShieldCheck),
            Self::Profiles => (tr::profiles(), AssetIcon::Layers),
            Self::Settings => (tr::settings(), AssetIcon::Settings),
        }
    }

    fn page(self, app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> AnyElement {
        match self {
            Self::Overview => views::overview::render(app, cx).into_any_element(),
            Self::Connections => views::connections::render(app, cx).into_any_element(),
            Self::Rules => views::rules::render(app, cx).into_any_element(),
            Self::Proxies => views::proxies::render(app, cx).into_any_element(),
            Self::NicBinding => views::nic_binding::render(app, cx).into_any_element(),
            Self::Engines => views::engines::render(app, cx).into_any_element(),
            Self::Protection => views::protection::render(app, cx).into_any_element(),
            Self::Profiles => views::profiles::render(app, cx).into_any_element(),
            Self::Settings => views::settings::render(app, cx).into_any_element(),
        }
    }
}

fn action_label(action: &RuleAction) -> &'static str {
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

impl ProxyFiterApp {
    /// Lightweight translucent page heading replacing the old opaque top slab.
    fn page_header(&self, inset: Pixels, cx: &Context<Self>) -> Div {
        let action = action_label(&self.core.config.read().default_action);
        let diagnostic = self.core.diagnostic();
        let has_notice = diagnostic.is_some() || !self.status_banner.is_empty();

        v_flex()
            .flex_shrink_0()
            .px(inset)
            .pt_3()
            .pb_1()
            .gap_1p5()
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
                            .child(hint(tr::scope(), cx))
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
            .when(has_notice, |header| {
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
                        .when_some(diagnostic, |row, message| {
                            row.child(notice(message.into(), true, cx))
                        })
                        .when(!self.status_banner.is_empty(), |row| {
                            row.child(notice(self.status_banner.clone(), self.failed, cx))
                        }),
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

impl Render for ProxyFiterApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.compact = window.viewport_size().width < tokens::COMPACT_BELOW;
        let inset = if self.compact {
            tokens::COMPACT_INSET
        } else {
            tokens::PAGE_INSET
        };
        let pane = v_flex().flex_1().min_w_0().h_full().overflow_hidden();
        let pane = if let Some(state) = self.busy() {
            pane.child(busy::render(self.active_tab, state, inset, cx))
        } else {
            let body = self.active_tab.page(self, cx);
            let page = self.page_scrolls.wrap(self.active_tab, inset, body);
            let animate = self.animations && !cx.reduce_motion() && self.page_epoch > 0;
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

        let root_bg = match self.ripple.as_ref() {
            Some(ripple) if ripple.phase == RipplePhase::Expand && appearance::mica_active() => {
                palette::canvas(ripple.from_dark)
            }
            _ => palette::window_canvas(cx),
        };
        let mut root = v_flex()
            .id("proxyfiter-root")
            .size_full()
            .relative()
            .overflow_hidden()
            .font(typography::font())
            .text_size(tokens::BODY)
            .bg(root_bg)
            .text_color(cx.theme().foreground)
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
        // Keep `welcome` at a stable child slot before the transient ripple overlay
        // so toggling theme inside Welcome never resets its enter transition.
        if !self.onboarded {
            root = root.child(self.welcome(cx));
        }
        if let Some(ripple) = self.ripple.as_ref() {
            root = root.child(ripple_view(ripple));
        }
        root
    }
}

pub(super) const RIPPLE_REVEAL_MS: u64 = 110;

/// Two-phase theme transition: an accelerating circular curtain expands from the
/// click origin, then smoothly dissolves once the new theme and DWM Mica settle.
fn ripple_view(ripple: &Ripple) -> Div {
    let color = palette::canvas(ripple.to_dark);
    let content: AnyElement = match ripple.phase {
        RipplePhase::Expand => {
            let origin_x = f32::from(ripple.origin.x);
            let origin_y = f32::from(ripple.origin.y);
            let max_radius = ripple.max_radius;
            let start_radius = 16.0_f32.min(max_radius);
            div()
                .absolute()
                .rounded_full()
                .bg(color)
                .with_animation(
                    ("theme-ripple-expand", ripple.epoch),
                    Animation::new(Duration::from_millis(tokens::theme_ripple_ms()))
                        .with_easing(|delta| delta * delta),
                    move |circle, delta| {
                        let radius = start_radius + (max_radius - start_radius) * delta;
                        circle
                            .left(px(origin_x - radius))
                            .top(px(origin_y - radius))
                            .size(px(radius * 2.0))
                    },
                )
                .into_any_element()
        }
        RipplePhase::Reveal => div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(color)
            .with_animation(
                ("theme-ripple-reveal", ripple.epoch),
                Animation::new(Duration::from_millis(RIPPLE_REVEAL_MS))
                    .with_easing(|delta| 1.0 - (1.0 - delta) * (1.0 - delta)),
                move |veil, delta| veil.opacity(1.0 - delta),
            )
            .into_any_element(),
    };
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .overflow_hidden()
        .child(content)
}

#[cfg(test)]
mod tests;
