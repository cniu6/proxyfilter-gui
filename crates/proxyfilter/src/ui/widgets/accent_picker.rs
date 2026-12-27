//! The accent colour row shared by the welcome dialog and the settings page:
//! one round swatch per choice, the last one following the system.
use crate::i18n::{settings as tr, shell as shell_tr};
use crate::ui::components::setting_icon_row;
use crate::ui::prefs::AccentChoice;
use crate::ui::{palette, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{h_flex, theme::ActiveTheme, tooltip::Tooltip, Icon, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// The choice's name in the display language.
pub(crate) fn accent_name(choice: AccentChoice) -> &'static str {
    match choice {
        AccentChoice::Blue => tr::accent_blue(),
        AccentChoice::Purple => tr::accent_purple(),
        AccentChoice::Pink => tr::accent_pink(),
        AccentChoice::Orange => tr::accent_orange(),
        AccentChoice::Green => tr::accent_green(),
        AccentChoice::System => tr::follow_system(),
    }
}

/// The "Accent colour" setting; `id` keeps the two places apart.
pub(crate) fn accent_row(
    id: &'static str,
    app: &ProxyFilterApp,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let selected = app.accent;
    let dark = cx.theme().is_dark();
    let foreground = cx.theme().foreground;
    let ring = cx.theme().ring;
    let swatches = AccentChoice::ALL.into_iter().enumerate().fold(
        h_flex().flex_wrap().gap_1(),
        |row, (index, choice)| {
            let active = choice == selected;
            let (fill, label) = palette::accent_colors(choice, dark);
            let tip = SharedString::from(accent_name(choice));
            let accessible = if active {
                shell_tr::segment_selected(accent_name(choice))
            } else {
                shell_tr::segment_unselected(accent_name(choice))
            };
            row.child(
                div()
                    .id((id, index))
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_2()
                    .border_color(if active {
                        foreground
                    } else {
                        transparent_black()
                    })
                    .cursor_pointer()
                    .tab_index(0)
                    .focus_visible(|s| s.border_color(ring))
                    .role(Role::RadioButton)
                    .aria_toggled(if active {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                    .aria_selected(active)
                    .aria_label(accessible)
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    // GPUI delivers mouse, Enter, Space and AccessKit activation here.
                    .on_click(cx.listener(move |app, _, _, cx| app.set_accent(choice, cx)))
                    .child(
                        div()
                            .size(px(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(fill)
                            .when(choice == AccentChoice::System, |dot| {
                                dot.child(
                                    Icon::new(AssetIcon::Monitor)
                                        .with_size(px(12.))
                                        .text_color(label),
                                )
                            }),
                    ),
            )
        },
    );
    setting_icon_row(
        AssetIcon::Paintbrush,
        tr::accent(),
        tr::accent_summary(accent_name(selected)),
        swatches,
        cx,
    )
}
