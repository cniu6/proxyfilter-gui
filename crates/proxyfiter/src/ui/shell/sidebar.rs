//! Native, keyboard-focusable navigation with a non-destructive active style.
use super::{NavTab, ProxyFiterApp};
use crate::ui::{components::hint, palette, tokens};
use gpui_kit::component::{
    button::{Button, ButtonCustomVariant, ButtonVariants},
    h_flex,
    scroll::ScrollableElement,
    theme::{ActiveTheme, Theme, ThemeMode},
    v_flex, IconName, Selectable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

const GROUPS: &[(&str, &[NavTab])] = &[
    ("监控", &[NavTab::Overview, NavTab::Connections]),
    (
        "分流",
        &[NavTab::Rules, NavTab::Proxies, NavTab::NicBinding],
    ),
    (
        "系统",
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
                .child(hint(name, cx).px_2().font_medium())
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
                    .id("navigation")
                    .flex_1()
                    .min_h_0()
                    .p_2()
                    .gap_3()
                    .overflow_y_scrollbar()
                    .children(groups),
            )
            .child(
                div()
                    .border_t_1()
                    .border_color(theme.sidebar_border)
                    .px_2()
                    .pt_2()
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
                format!("当前页面：{label}")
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
        (IconName::Sun, "切换到浅色", ThemeMode::Light)
    } else {
        (IconName::Moon, "切换到深色", ThemeMode::Dark)
    };
    Button::new("theme")
        .ghost()
        .w_full()
        .icon(icon)
        .label(label)
        .on_click(move |_, window, cx| {
            Theme::change(next, Some(window), cx);
            palette::apply(cx);
        })
}

#[cfg(test)]
mod tests {
    use super::GROUPS;

    #[test]
    fn each_page_keeps_one_unique_navigation_target() {
        let tabs: Vec<_> = GROUPS
            .iter()
            .flat_map(|(_, group)| group.iter().map(|tab| *tab as usize))
            .collect();
        assert_eq!(tabs, (0..8).collect::<Vec<_>>());
    }
}
