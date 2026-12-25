//! Frosted translucent sidebar with a smoothly gliding Windows 11 selection pill.
use super::{NavTab, ProxyFilterApp};
use crate::format::{format_bps, format_bytes};
use crate::i18n::shell as tr;
use crate::ui::prefs::ThemeChoice;
use crate::ui::widgets::motion;
use crate::ui::widgets::segmented;
use crate::ui::widgets::sparkline::{dual_sparkline, window_60s, WINDOW_SECS};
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
    (
        tr::routing,
        &[NavTab::Rules, NavTab::Proxies, NavTab::Ports],
    ),
    (
        tr::system,
        &[NavTab::Engines, NavTab::Protection, NavTab::Tools],
    ),
];

impl ProxyFilterApp {
    pub(super) fn sidebar(&self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let width = if self.nav_icon_only {
            tokens::ULTRA_COMPACT_SIDEBAR_WIDTH
        } else if self.compact {
            tokens::COMPACT_SIDEBAR_WIDTH
        } else {
            tokens::SIDEBAR_WIDTH
        };
        // Resizing across a breakpoint glides between the rail and the list.
        let motion = transition_with_status(
            "sidebar-width",
            f32::from(width),
            motion::policy(cx),
            window,
            cx,
        );
        if matches!(motion.status, MotionStatus::Delayed | MotionStatus::Running) {
            window.request_animation_frame();
        }
        let width = px(motion.value);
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
        let traffic_footer = self.traffic_footer(cx);
        let theme = cx.theme();

        let groups = GROUPS.iter().map(|&(name, tabs)| {
            v_flex()
                .flex_shrink_0()
                .gap_1()
                .when(!self.nav_icon_only, |group| {
                    group.child(hint(name(), cx).px_2p5().font_medium())
                })
                .children(tabs.iter().map(|&tab| self.nav_button(tab, cx)))
        });

        // The brand heads the sidebar unless the client-frame fallback
        // already shows it in the top row.
        let brand = !super::frame::Chrome::for_window(window).brand_in_title_row();
        v_flex()
            .id("app-sidebar")
            .role(Role::Navigation)
            .aria_label(tr::navigation())
            .relative()
            .w(width)
            .h_full()
            .flex_shrink_0()
            .when(brand, |s| s.pt_3())
            .when(!brand, |s| s.pt_2())
            .pb_2()
            .gap_2()
            .on_prepaint(move |bounds, _, _| {
                nav_bounds.borrow_mut().origin_y = bounds.top();
            })
            .when(brand, |sidebar| {
                sidebar.child(
                    h_flex()
                        .w_full()
                        .flex_shrink_0()
                        .px_2()
                        .pb_1()
                        .gap_2()
                        .items_center()
                        .child(
                            img(if theme.is_dark() {
                                assets::MARK_NIGHT_PNG_PATH
                            } else {
                                assets::MARK_DAY_PNG_PATH
                            })
                            .size(px(if self.compact { 16. } else { 20. }))
                            .object_fit(ObjectFit::Contain)
                            .flex_shrink_0(),
                        )
                        .when(!self.nav_icon_only, |brand| {
                            brand.child(
                                div()
                                    .text_size(px(if self.compact { 12. } else { 13. }))
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .truncate()
                                    .child("ProxyFilterGUI"),
                            )
                        }),
                )
            })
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
            .when(!self.nav_icon_only, |sidebar| sidebar.child(traffic_footer))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .px_2()
                    .pt_1()
                    .pb_1()
                    .gap_1p5()
                    .when(!self.nav_icon_only, |footer| {
                        footer.child(self.theme_switch(cx))
                    })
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
            .when(self.nav_icon_only, |button| button.tooltip(label))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .when(self.nav_icon_only, |row| row.justify_center())
                    .when(!self.nav_icon_only, |row| row.gap_2p5().pl_1())
                    .text_size(tokens::BODY)
                    .when(active, |row| row.font_semibold())
                    .child(Icon::new(icon).with_size(px(15.)).text_color(if active {
                        theme.primary
                    } else {
                        theme.muted_foreground
                    }))
                    .when(!self.nav_icon_only, |row| {
                        row.child(div().min_w_0().truncate().child(label))
                    }),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.open_page(tab);
                if !event.is_keyboard() {
                    window.blur(cx);
                }
                cx.notify();
            }));

        div()
            .relative()
            .on_prepaint(move |bounds, _, _| {
                nav_bounds.borrow_mut().tabs[idx] = bounds;
            })
            .child(button)
    }

    /// Compact live traffic card above the footer: soft sparkline box,
    /// side-by-side up/down rates, and centered session total below.
    /// Compact 60-second smooth dual-line traffic chart (amber upload + sky-blue download)
    /// with interactive hover scrubbing and aligned numeric readouts.
    fn traffic_footer(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let dark = theme.is_dark();
        let snap = &self.snapshot;

        let up_raw: Vec<f64> = snap.history.iter().map(|p| p.up_kbps).collect();
        let down_raw: Vec<f64> = snap.history.iter().map(|p| p.down_kbps).collect();
        let up_win = window_60s(&up_raw);
        let down_win = window_60s(&down_raw);

        let up_color = if dark {
            hsla(35. / 360., 0.90, 0.56, 1.0)
        } else {
            hsla(31. / 360., 0.88, 0.44, 1.0)
        };
        let down_color = if dark {
            hsla(204. / 360., 0.94, 0.58, 1.0)
        } else {
            hsla(208. / 360., 0.88, 0.45, 1.0)
        };
        let guide_color = theme.border.opacity(if dark { 0.48 } else { 0.65 });

        // The window is right-aligned, so its left end is empty at first.
        let empty = WINDOW_SECS.saturating_sub(snap.history.len());
        let hovered = self
            .sparkline_hover
            .filter(|&s| (empty..WINDOW_SECS).contains(&s));
        let (display_up_bps, display_down_bps) = match hovered {
            Some(slot) => (
                (up_win[slot] * 1024.0).round().max(0.0) as u64,
                (down_win[slot] * 1024.0).round().max(0.0) as u64,
            ),
            None => (snap.current_up_bps, snap.current_down_bps),
        };

        let split_val = |s: String| -> (String, String) {
            match s.split_once(' ') {
                Some((v, u)) => (v.to_string(), u.to_string()),
                None => (s, String::new()),
            }
        };
        let (up_num, up_unit) = split_val(format_bps(display_up_bps));
        let (down_num, down_unit) = split_val(format_bps(display_down_bps));
        let (bot_icon, bot_num, bot_unit, bot_color) = match hovered {
            Some(slot) => {
                let time = snap
                    .history
                    .get(slot - empty)
                    .map(|p| p.tick_label.clone())
                    .unwrap_or_default();
                (IconName::Info, time, String::new(), theme.primary)
            }
            None => {
                let (n, u) = split_val(format_bytes(snap.total_up_bytes + snap.total_down_bytes));
                (IconName::Globe, n, u, theme.foreground)
            }
        };

        let row = |icon: IconName, icon_color: Hsla, num: String, num_color: Hsla, unit: String| {
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .px_1()
                .child(Icon::new(icon).with_size(px(12.)).text_color(icon_color))
                .child(
                    div()
                        .flex_1()
                        .text_right()
                        .pr_2()
                        .text_size(tokens::CAPTION)
                        .font_medium()
                        .text_color(num_color)
                        .child(num),
                )
                .child(
                    div()
                        .w(px(36.))
                        .text_right()
                        .text_size(px(10.5))
                        .text_color(theme.muted_foreground)
                        .child(unit),
                )
        };

        let chart_bounds = self.sparkline_bounds.clone();
        let chart_hover_bounds = self.sparkline_bounds.clone();
        let chart = div()
            .id("sidebar-sparkline-60s")
            .w_full()
            .cursor_crosshair()
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                let b = chart_hover_bounds.get();
                let w = f32::from(b.size.width);
                if w <= 4.0 {
                    return;
                }
                let rel = ((f32::from(ev.position.x - b.left()) - 2.0) / (w - 4.0)).clamp(0.0, 1.0);
                let slot = (rel * (WINDOW_SECS - 1) as f32).round() as usize;
                let slot = slot.min(WINDOW_SECS - 1);
                if this.sparkline_hover != Some(slot) {
                    this.sparkline_hover = Some(slot);
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !*hovered && this.sparkline_hover.take().is_some() {
                    cx.notify();
                }
            }))
            .child(dual_sparkline(
                up_win,
                down_win,
                up_color,
                down_color,
                guide_color,
                hovered,
                chart_bounds,
                px(44.),
            ));

        v_flex()
            .w_full()
            .flex_shrink_0()
            .px_2p5()
            .pb_0p5()
            .gap_1()
            // A short window keeps the numbers and gives the chart's height
            // back to the navigation, so its last items stay reachable.
            .when(!self.cramped, |card| card.child(chart))
            .child(row(
                IconName::ArrowUp,
                up_color,
                up_num,
                if display_up_bps > 0 || hovered.is_some() {
                    up_color
                } else {
                    theme.foreground
                },
                up_unit,
            ))
            .child(row(
                IconName::ArrowDown,
                down_color,
                down_num,
                if display_down_bps > 0 || hovered.is_some() {
                    down_color
                } else {
                    theme.foreground
                },
                down_unit,
            ))
            .child(row(
                bot_icon,
                if hovered.is_some() {
                    theme.primary
                } else {
                    theme.muted_foreground
                },
                bot_num,
                bot_color,
                bot_unit,
            ))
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
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.navigate(NavTab::Settings);
                if !event.is_keyboard() {
                    window.blur(cx);
                }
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
    pub(in crate::ui) origin_x: Pixels,
    pub(in crate::ui) origin_y: Pixels,
    pub(in crate::ui) tabs: [Bounds<Pixels>; NavTab::Settings as usize + 1],
}

impl Default for NavBounds {
    fn default() -> Self {
        Self {
            origin_x: px(0.),
            origin_y: px(0.),
            tabs: [Bounds::default(); NavTab::Settings as usize + 1],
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
        assert_eq!(seen.len(), 9);
    }
}
