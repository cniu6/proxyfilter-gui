//! Native, keyboard-focusable navigation with a non-destructive active style.
use super::{NavTab, ProxyFiterApp};
use crate::i18n::shell as tr;
use crate::ui::{components::hint, palette, tokens};
use gpui_kit::component::{
    button::{Button, ButtonCustomVariant, ButtonVariants},
    h_flex,
    scroll::ScrollableElement,
    theme::{ActiveTheme, Theme, ThemeMode},
    v_flex, IconName, Selectable, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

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

impl ProxyFiterApp {
    pub(super) fn sidebar(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let width = if self.compact {
            tokens::COMPACT_SIDEBAR_WIDTH
        } else {
            tokens::SIDEBAR_WIDTH
        };
        let groups = GROUPS.iter().map(|&(name, tabs)| {
            v_flex()
                .flex_shrink_0()
                .gap_1()
                .child(hint(name(), cx).px_2().font_medium())
                .children(tabs.iter().map(|&tab| self.nav_button(tab, cx)))
        });
        v_flex()
            .w(width)
            .h_full()
            .flex_shrink_0()
            .py_3()
            .gap_3()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .child(
                h_flex()
                    .items_center()
                    .px_3()
                    .gap_2()
                    .text_size(tokens::BODY)
                    .font_bold()
                    .text_color(theme.sidebar_foreground)
                    .child(
                        h_flex()
                            .size_7()
                            .rounded(tokens::SUBCARD_RADIUS)
                            .bg(theme.primary)
                            .text_color(theme.primary_foreground)
                            .items_center()
                            .justify_center()
                            .child(IconName::Network),
                    )
                    .child("ProxyFiter"),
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
            .child(
                div()
                    .border_t_1()
                    .border_color(theme.sidebar_border)
                    .px_2()
                    .pt_2()
                    .gap_1()
                    .child(self.nav_button(NavTab::Settings, cx))
                    .child(theme_switch(theme)),
            )
    }

    fn nav_button(&self, tab: NavTab, cx: &Context<Self>) -> Button {
        let (label, icon) = tab.label();
        let active = self.active_tab == tab;
        let theme = cx.theme();
        let selected = ButtonCustomVariant::new(cx)
            .color(theme.sidebar_accent)
            .foreground(theme.sidebar_accent_foreground)
            .active(theme.sidebar_accent)
            .hover(theme.sidebar_accent);
        Button::new(("nav", tab as usize))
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
                    .gap_2()
                    .text_size(tokens::BODY)
                    .when(active, |row| row.font_semibold())
                    .child(icon)
                    .child(label),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.navigate(tab);
                cx.notify();
            }))
    }
}

fn theme_switch(theme: &Theme) -> Button {
    let (icon, label, next) = if theme.is_dark() {
        (IconName::Sun, tr::light(), ThemeMode::Light)
    } else {
        (IconName::Moon, tr::dark(), ThemeMode::Dark)
    };
    Button::new("theme")
        .ghost()
        .w_full()
        .icon(icon)
        .accessibility_label(label)
        .label(label)
        .on_click(move |_, window, cx| {
            Theme::change(next, Some(window), cx);
            palette::apply(cx);
        })
}

#[cfg(test)]
mod tests {
    use super::GROUPS;
    use crate::ui::NavTab;

    #[test]
    fn each_page_keeps_one_unique_navigation_target() {
        let mut tabs: Vec<_> = GROUPS
            .iter()
            .flat_map(|(_, group)| group.iter().map(|tab| *tab as usize))
            .collect();
        tabs.push(NavTab::Settings as usize);
        assert_eq!(tabs, (0..9).collect::<Vec<_>>());
    }
}
