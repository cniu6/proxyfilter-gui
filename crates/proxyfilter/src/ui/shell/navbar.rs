//! The row under the title bar: page tabs on the left with one accent line that
//! glides under the open page, and the page's own controls on the right (see
//! `pagebar`). With the sidebar chosen in Settings the same row sits on top of
//! the page and names it instead.
use super::{NavTab, ProxyFilterApp};
use crate::i18n::shell as tr;
use crate::ui::prefs::NavPlace;
use crate::ui::tokens;
use gpui_kit::base::animation::cubic_bezier;
use gpui_kit::base::motion::{transition_with_status, MotionStatus, Transition};
use gpui_kit::base::ElementExt;
use gpui_kit::component::{h_flex, theme::ActiveTheme, tooltip::Tooltip, Icon, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::time::Duration;

pub(super) const TABS: [NavTab; 9] = [
    NavTab::Overview,
    NavTab::Connections,
    NavTab::Rules,
    NavTab::Proxies,
    NavTab::Ports,
    NavTab::Engines,
    NavTab::Protection,
    NavTab::Tools,
    NavTab::Settings,
];

const TAB_PAD: f32 = 12.;
const MARKER_W: f32 = 16.;
/// A tab reduced to its icon.
const ICON_TAB: f32 = 36.;

/// Room a label takes at the tab size: CJK glyphs are square, Latin ones about
/// half that. Rounded up, so a label never gets cut.
fn label_width(text: &str) -> f32 {
    text.chars()
        .map(|c| if c as u32 > 0x2e80 { 14.2 } else { 8. })
        .sum()
}

/// Whether every label fits beside controls that need `controls`.
fn labels_fit(labels: &[&str], viewport: f32, controls: f32) -> bool {
    let tabs: f32 = labels
        .iter()
        .map(|label| label_width(label) + 2. * TAB_PAD)
        .sum();
    tabs + controls + 24. <= viewport
}

impl ProxyFilterApp {
    /// Tabs and page controls across the whole window.
    pub(super) fn navbar(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let controls = self.page_controls(cx);
        let labels = TABS.map(|tab| tab.label().0);
        let viewport = f32::from(window.viewport_size().width);
        // Buttons follow the interface scale, tab labels do not.
        let scale = f32::from(window.rem_size()) / 16.;
        let named = labels_fit(&labels, viewport, controls.width * scale);
        let marker = self.tab_marker(window, cx);
        let accent = cx.theme().primary;
        let bounds = self.nav_bounds.clone();
        let tabs = h_flex()
            .id("page-tabs")
            .role(Role::TabList)
            .aria_label(tr::navigation())
            .relative()
            .h_full()
            .items_center()
            .on_prepaint(move |area, _, _| {
                let mut bounds = bounds.borrow_mut();
                bounds.origin_x = area.left();
                bounds.origin_y = area.top();
            })
            .children(TABS.map(|tab| self.tab(tab, named, cx)))
            .when_some(marker, |row, x| {
                row.child(
                    div()
                        .absolute()
                        .left(x)
                        .bottom(px(1.))
                        .w(px(MARKER_W))
                        .h(px(3.))
                        .rounded_full()
                        .bg(accent),
                )
            });
        h_flex()
            .id("app-navbar")
            .w_full()
            .h(tokens::NAVBAR_HEIGHT)
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .gap_2()
            .pl_1()
            .pr_3()
            .child(tabs)
            .child(controls.row)
            .into_any_element()
    }

    /// The open page's name and controls, on top of the page.
    pub(super) fn pagebar(&self, inset: Pixels, cx: &mut Context<Self>) -> Div {
        let controls = self.page_controls(cx);
        h_flex()
            .w_full()
            .h(tokens::NAVBAR_HEIGHT)
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .gap_2()
            .px(inset)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(tokens::NAV_TEXT)
                    .font_semibold()
                    .child(self.active_tab.label().0),
            )
            .child(controls.row)
    }

    /// Left edge of the accent line under the open page's tab.
    fn tab_marker(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<Pixels> {
        let target = {
            let bounds = self.nav_bounds.borrow();
            let tab = bounds.tabs[self.active_tab as usize];
            if tab.size.width <= px(0.) {
                return None;
            }
            f32::from(tab.center().x - bounds.origin_x) - MARKER_W / 2.
        };
        let animate = self.animations && !cx.reduce_motion();
        let policy = Transition::new(Duration::from_millis(if animate {
            tokens::nav_slide_ms()
        } else {
            0
        }))
        .ease(cubic_bezier(0.33, 0., 0.1, 1.));
        let motion = transition_with_status("nav-marker-x", target, policy, window, cx);
        if matches!(motion.status, MotionStatus::Delayed | MotionStatus::Running) {
            window.request_animation_frame();
        }
        Some(px(motion.value))
    }

    fn tab(&self, tab: NavTab, named: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let (label, icon) = tab.label();
        let active = self.active_tab == tab;
        let named = named || active;
        let theme = cx.theme();
        let (hover_bg, fg) = (theme.secondary_hover, theme.foreground);
        let bounds = self.nav_bounds.clone();
        let index = tab as usize;
        div()
            .id(("nav", index))
            .role(Role::Tab)
            .aria_selected(active)
            .aria_label(if active {
                tr::current_page(label)
            } else {
                label.to_owned()
            })
            .tab_index(0)
            .focus_visible(|s| s.border_1().border_color(theme.primary))
            .h(px(32.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(tokens::ROW_RADIUS)
            .cursor_pointer()
            .text_size(tokens::NAV_TEXT)
            .text_color(if active { fg } else { theme.muted_foreground })
            .when(active, |s| s.font_medium())
            .hover(move |s| s.bg(hover_bg).text_color(fg))
            .on_prepaint(move |area, _, _| {
                bounds.borrow_mut().tabs[index] = area;
            })
            .map(|s| {
                if named {
                    s.px(px(TAB_PAD))
                        .child(crate::ui::widgets::label::label(label).text_size(tokens::NAV_TEXT))
                } else {
                    s.w(px(ICON_TAB))
                        .child(Icon::new(icon).with_size(px(16.)))
                        .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                }
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.open_page(tab);
                if !event.is_keyboard() {
                    window.blur(cx);
                }
                cx.notify();
            }))
    }

    /// Go to a page from the tabs, the sidebar or a shortcut. Tools opens at
    /// its table, not inside the tool used last.
    pub(super) fn open_page(&mut self, tab: NavTab) {
        self.navigate(tab);
        if tab == NavTab::Tools {
            self.show_tool(crate::ui::ToolTab::Home);
        }
    }

    pub(super) fn nav_on_top(&self) -> bool {
        self.desk.nav == NavPlace::Top
    }
}

#[cfg(test)]
mod tests {
    use super::{labels_fit, TABS};
    use crate::i18n::{with_locale, Locale};
    use std::collections::HashSet;

    #[test]
    fn every_page_has_one_tab() {
        assert_eq!(TABS.iter().collect::<HashSet<_>>().len(), 9);
        for (index, tab) in TABS.iter().enumerate().take(8) {
            assert!((*tab as usize) < 9, "{index}");
        }
    }

    #[test]
    fn labels_show_in_the_default_window_in_every_language() {
        for locale in Locale::ALL {
            with_locale(locale, || {
                let labels = TABS.map(|tab| tab.label().0);
                assert!(labels_fit(&labels, 1200., 250.), "{locale:?}");
                assert!(!labels_fit(&labels, 420., 100.), "{locale:?}");
            });
        }
    }
}
