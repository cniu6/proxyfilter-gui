//! Frosted translucent sidebar with a smoothly gliding Windows 11 selection pill.
use super::{NavTab, ProxyFiterApp};
use crate::i18n::shell as tr;
use crate::ui::prefs::ThemeChoice;
use crate::ui::widgets::segmented::{self, clicked_index};
use crate::ui::{components::hint, palette, tokens};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::base::animation::cubic_bezier;
use gpui_kit::base::motion::{transition_with_status, MotionStatus, Transition};
use gpui_kit::base::ElementExt;
use gpui_kit::component::{
    button::{Button, ButtonCustomVariant, ButtonVariants, ToggleGroup},
    h_flex,
    scroll::ScrollableElement,
    theme::ActiveTheme,
    v_flex, Icon, Selectable, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::time::Duration;

type Group = (fn() -> &'static str, &'static [NavTab]);
const GROUPS: &[Group] = &[
    (tr::monitor, &[NavTab::Overview, NavTab::Connections]),
    (
        tr::routing,
        &[NavTab::Rules, NavTab::Proxies, NavTab::NicBinding],
    ),
    (
        tr::system,
        &[NavTab::Engines, NavTab::Protection, NavTab::Profiles],
    ),
];

fn theme_choices() -> [ThemeChoice; 3] {
    [ThemeChoice::System, ThemeChoice::Light, ThemeChoice::Dark]
}

impl ProxyFiterApp {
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
        let target_y = if target_bounds.size.height > px(0.) {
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
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .on_prepaint(move |bounds, _, _| {
                nav_bounds.borrow_mut().origin_y = bounds.top();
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
            .child(
                div()
                    .border_t_1()
                    .border_color(theme.sidebar_border)
                    .px_2()
                    .pt_2()
                    .pb_1()
                    .gap_2()
                    .flex()
                    .flex_col()
                    .child(self.nav_button(NavTab::Settings, cx))
                    .child(self.theme_switch(cx)),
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
            .tab_stop(true)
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
            .on_click(cx.listener(move |this, _, _, cx| {
                this.navigate(tab);
                cx.notify();
            }));

        div()
            .relative()
            .on_prepaint(move |bounds, _, _| {
                nav_bounds.borrow_mut().tabs[idx] = bounds;
            })
            .child(button)
    }

    /// Three-state appearance control. The ripple starts at the pointer and
    /// the preference is saved before the animation, so a crash cannot lose it.
    fn theme_switch(&self, cx: &Context<Self>) -> Div {
        let selected = theme_choices()
            .iter()
            .position(|choice| *choice == self.theme)
            .unwrap_or(0);
        let toggles = [
            (AssetIcon::Monitor, tr::theme_auto(), 0),
            (AssetIcon::Sun, tr::theme_light(), 1),
            (AssetIcon::Moon, tr::theme_dark(), 2),
        ];
        let group = ToggleGroup::new("theme-switch")
            .segmented()
            .children(toggles.into_iter().map(|(icon, label, index)| {
                segmented::option(("theme-switch", index), selected == index, cx)
                    .icon(icon)
                    .tooltip(label)
            }))
            .on_click(cx.listener(|this, states: &Vec<bool>, window, cx| {
                let previous = theme_choices()
                    .iter()
                    .position(|choice| *choice == this.theme);
                let Some(index) = clicked_index(states, previous) else {
                    return;
                };
                if let Some(choice) = theme_choices().get(index).copied() {
                    this.set_theme(choice, window, cx);
                }
            }));
        v_flex()
            .gap_1()
            .child(hint(tr::theme(), cx).px_2())
            .child(h_flex().px_1().child(segmented::track(group, cx)))
    }
}

#[derive(Clone, Copy)]
pub(in crate::ui) struct NavBounds {
    pub(in crate::ui) origin_y: Pixels,
    pub(in crate::ui) tabs: [Bounds<Pixels>; 9],
}

impl Default for NavBounds {
    fn default() -> Self {
        Self {
            origin_y: px(0.),
            tabs: [Bounds::default(); 9],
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
