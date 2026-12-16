//! Frosted translucent sidebar with a smoothly gliding Windows 11 selection pill.
use super::{NavTab, ProxyFilterApp};
use crate::format::{format_bps, format_bytes};
use crate::i18n::shell as tr;
use crate::ui::prefs::ThemeChoice;
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::segmented;
use crate::ui::widgets::sparkline::sparkline;
use crate::ui::{assets, components::hint, palette, tokens};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::base::animation::cubic_bezier;
use gpui_kit::base::motion::{transition_with_status, MotionStatus, Transition};
use gpui_kit::base::ElementExt;
use gpui_kit::component::{
    button::{Button, ButtonCustomVariant, ButtonVariants},
    h_flex,
    scroll::ScrollableElement,
    theme::ActiveTheme,
    v_flex, Icon, IconName, Selectable, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::time::Duration;

type Group = (fn() -> &'static str, &'static [NavTab]);
const GROUPS: &[Group] = &[
    (tr::monitor, &[NavTab::Overview, NavTab::Connections]),
    (tr::routing, &[NavTab::Rules, NavTab::Proxies]),
    (tr::system, &[NavTab::Engines, NavTab::Protection]),
];

impl ProxyFilterApp {
    pub(super) fn sidebar(&self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let width = if self.compact {
            tokens::COMPACT_SIDEBAR_WIDTH
        } else {
            tokens::SIDEBAR_WIDTH
        };
        let nav_bounds = self.nav_bounds.clone();
        let selected_idx = self.active_tab as usize;

        let sidebar_top = nav_bounds.borrow().origin_y;
        let target_bounds = nav_bounds.borrow().tabs[selected_idx];
        let target_y = if self.active_tab != NavTab::Settings && target_bounds.size.height > px(0.)
        {
            Some(f32::from(target_bounds.center().y - sidebar_top - px(8.)))
        } else {
            None
        };
        let marker_y = if let Some(target) = target_y {
            let animate = self.animations && !cx.reduce_motion();
            let policy = Transition::new(Duration::from_millis(if animate {
                tokens::nav_slide_ms()
            } else {
                0
            }))
            .ease(cubic_bezier(0.33, 0., 0.1, 1.));
            let motion = transition_with_status("nav-marker-y", target, policy, window, cx);
            if matches!(motion.status, MotionStatus::Delayed | MotionStatus::Running) {
                window.request_animation_frame();
            }
            Some(px(motion.value))
        } else {
            None
        };
        let theme = cx.theme();

        // Page identity moves into the sidebar: the content pane starts
        // directly with its cards, so the heading and routing note sit here.
        let (action, scope) = {
            let cfg = self.core.config.read();
            let scope = if crate::ui::opens_port(cfg.active_engine) {
                tr::scope()
            } else {
                tr::scope_system()
            };
            (super::action_label(&cfg.default_action), scope)
        };

        let groups = GROUPS.iter().map(|&(name, tabs)| {
            v_flex()
                .flex_shrink_0()
                .gap_1()
                .child(hint(name(), cx).px_2p5().font_medium())
                .children(tabs.iter().map(|&tab| self.nav_button(tab, cx)))
        });

        v_flex()
            .id("app-sidebar")
            .relative()
            .w(width)
            .h_full()
            .flex_shrink_0()
            .py_2()
            .gap_2()
            .on_prepaint(move |bounds, _, _| {
                nav_bounds.borrow_mut().origin_y = bounds.top();
            })
            .child(
                // Brand header: the titlebar is a pure drag strip, so the logo
                // and wordmark introduce the app at the top of the sidebar.
                h_flex()
                    .w_full()
                    .flex_shrink_0()
                    .px_2p5()
                    .when(!self.compact, |row| row.pb_1())
                    .gap_2()
                    .items_center()
                    .child(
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
                            .truncate()
                            .child("ProxyFilterGUI"),
                    ),
            )
            .child(
                v_flex()
                    .w_full()
                    .flex_shrink_0()
                    .px_2p5()
                    .pb_1()
                    .gap_1()
                    .child(
                        div()
                            .text_size(tokens::PAGE_TITLE)
                            .font_semibold()
                            .text_color(theme.foreground)
                            .truncate()
                            .child(self.active_tab.label().0),
                    )
                    .child(
                        div()
                            .text_size(tokens::CAPTION)
                            .text_color(theme.muted_foreground)
                            .child(format!("{} · {}", scope, tr::fallback(action))),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .p_2()
                    .gap_3()
                    .overflow_y_scrollbar()
                    .when(self.compact, |nav| nav.py_0().gap_2())
                    .id("navigation")
                    .children(groups),
            )
            .child(self.traffic_footer(cx))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .border_t_1()
                    .border_color(theme.sidebar_border)
                    .px_2()
                    .pt_2()
                    .pb_1()
                    .gap_1p5()
                    .child(self.theme_switch(cx))
                    .child(self.settings_footer_button(cx)),
            )
            .when_some(marker_y, |sidebar, top| {
                sidebar.child(
                    div()
                        .absolute()
                        .left(px(5.))
                        .top(top)
                        .w(px(3.))
                        .h(px(16.))
                        .rounded(px(2.))
                        .bg(theme.primary),
                )
            })
    }

    fn nav_button(&self, tab: NavTab, cx: &Context<Self>) -> Div {
        let (label, icon) = tab.label();
        let active = self.active_tab == tab;
        let theme = cx.theme();
        let nav_bounds = self.nav_bounds.clone();
        let idx = tab as usize;
        let selected = ButtonCustomVariant::new(cx)
            .color(palette::nav_active_bg(cx))
            .foreground(palette::nav_active_fg(cx))
            .active(palette::nav_active_bg(cx))
            .hover(theme.secondary_hover);

        let button = Button::new(("nav", idx))
            .w_full()
            .when(self.compact, |button| button.small())
            .tab_stop(false)
            .map(|button| {
                if active {
                    button.custom(selected)
                } else {
                    button.ghost()
                }
            })
            .selected(active)
            .accessibility_label(if active {
                tr::current_page(label)
            } else {
                label.to_owned()
            })
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap_2p5()
                    .pl_1()
                    .text_size(tokens::BODY)
                    .when(active, |row| row.font_semibold())
                    .child(Icon::new(icon).with_size(px(15.)).text_color(if active {
                        theme.primary
                    } else {
                        theme.muted_foreground
                    }))
                    .child(label),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.navigate(tab);
                window.blur(cx);
                cx.notify();
            }));

        div()
            .relative()
            .on_prepaint(move |bounds, _, _| {
                nav_bounds.borrow_mut().tabs[idx] = bounds;
            })
            .child(button)
    }

    /// Clash-style compact traffic readout pinned above the footer: a mini
    /// sparkline of combined throughput plus up/down rates and the session total.
    fn traffic_footer(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let mc = palette::metric_colors(cx);
        let snap = &self.snapshot;
        let series: Vec<f64> = snap
            .history
            .iter()
            .map(|p| (p.up_kbps + p.down_kbps).max(0.0))
            .collect();
        let total = format_bytes(snap.total_up_bytes + snap.total_down_bytes);

        let metric = |icon: IconName, color: Hsla, value: String| {
            h_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .justify_center()
                .gap_1()
                .child(Icon::new(icon).with_size(px(11.)).text_color(color))
                .child(
                    div()
                        .text_size(tokens::CAPTION)
                        .font_medium()
                        .text_color(theme.foreground)
                        .truncate()
                        .child(value),
                )
        };

        v_flex()
            .w_full()
            .flex_shrink_0()
            .px_2p5()
            .pb_1()
            .gap_1()
            .child(sparkline(series, theme.primary, px(26.), cx))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .child(metric(
                        IconName::ArrowUp,
                        mc.up,
                        format_bps(snap.current_up_bps),
                    ))
                    .child(metric(
                        IconName::ArrowDown,
                        mc.down,
                        format_bps(snap.current_down_bps),
                    )),
            )
            .child(h_flex().w_full().items_center().child(metric(
                IconName::Globe,
                theme.muted_foreground,
                total,
            )))
    }

    fn settings_footer_button(&self, cx: &Context<Self>) -> Div {
        let active = self.active_tab == NavTab::Settings;
        let theme = cx.theme();
        let nav_bounds = self.nav_bounds.clone();
        let idx = NavTab::Settings as usize;
        let selected = ButtonCustomVariant::new(cx)
            .color(palette::nav_active_bg(cx))
            .foreground(theme.primary)
            .active(palette::nav_active_bg(cx))
            .hover(theme.secondary_hover);

        let button = Button::new(("nav", idx))
            .dense()
            .tab_stop(false)
            .map(|button| {
                if active {
                    button.custom(selected)
                } else {
                    button.ghost()
                }
            })
            .selected(active)
            .icon(AssetIcon::Settings)
            .tooltip(tr::settings())
            .accessibility_label(if active {
                tr::current_page(tr::settings())
            } else {
                tr::settings().to_owned()
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.navigate(NavTab::Settings);
                window.blur(cx);
                cx.notify();
            }));

        div()
            .relative()
            .on_prepaint(move |bounds, _, _| {
                nav_bounds.borrow_mut().tabs[idx] = bounds;
            })
            .child(button)
            .when(active, |wrap| {
                wrap.child(
                    div()
                        .absolute()
                        .bottom(px(0.))
                        .left(px(5.))
                        .right(px(5.))
                        .h(px(2.5))
                        .rounded_full()
                        .bg(theme.primary),
                )
            })
    }

    /// Three-state compact icon appearance control with Fluent sliding pill & bottom accent bar.
    fn theme_switch(&self, cx: &Context<Self>) -> Div {
        let options = [
            (ThemeChoice::System, AssetIcon::Monitor, tr::theme_auto()),
            (ThemeChoice::Light, AssetIcon::Sun, tr::theme_light()),
            (ThemeChoice::Dark, AssetIcon::Moon, tr::theme_dark()),
        ];
        segmented::segmented_icons(
            "theme-switch",
            &options,
            self.theme,
            |this, choice, window, cx| {
                this.set_theme(choice, window, cx);
            },
            cx,
        )
    }
}

#[derive(Clone, Copy)]
pub(in crate::ui) struct NavBounds {
    pub(in crate::ui) origin_y: Pixels,
    pub(in crate::ui) tabs: [Bounds<Pixels>; 7],
}

impl Default for NavBounds {
    fn default() -> Self {
        Self {
            origin_y: px(0.),
            tabs: [Bounds::default(); 7],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{NavTab, GROUPS};
    use std::collections::HashSet;

    #[test]
    fn each_page_keeps_one_unique_navigation_target() {
        let mut seen = HashSet::new();
        for &(_, tabs) in GROUPS {
            for &tab in tabs {
                assert!(seen.insert(tab));
            }
        }
        assert!(seen.insert(NavTab::Settings));
        assert_eq!(seen.len(), 7);
    }
}
