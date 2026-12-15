//! Controlled settings: render the saved value, edit only the selected field on a fresh profile.
use crate::i18n::protection as tr;
use crate::ui::{
    components::{choice_group, setting_switch_row},
    tokens::BODY,
    widgets::picker,
    ProxyFilterApp,
};
use gpui_kit::component::{
    h_flex,
    menu::{DropdownMenu, PopupMenuItem},
    theme::ActiveTheme,
    StyledExt,
};
use gpui_kit::*;
use proxyfilter_core::AppConfig;

/// Route switches through the same validated save path as the other settings pages.
pub(super) fn toggle(
    id: &'static str,
    title: &'static str,
    detail: &'static str,
    checked: bool,
    update: fn(&mut AppConfig, bool),
    cx: &Context<ProxyFilterApp>,
) -> Div {
    setting_switch_row(
        id,
        title,
        detail,
        checked,
        cx.listener(move |app, next: &bool, window, cx| {
            let checked = *next;
            app.change_config(
                tr::saved(),
                window,
                cx,
                move |cfg| update(cfg, checked),
                |_, _, _, _| {},
            );
            cx.notify();
        }),
        cx,
    )
}

/// Unified Windows 11 dropdown row matching Settings language selector.
pub(super) fn dropdown<T: Copy + Eq + 'static, const N: usize>(
    id: &'static str,
    title: impl Into<SharedString>,
    current: T,
    values: [(T, &'static str); N],
    update: fn(&mut AppConfig, T),
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let label = values
        .iter()
        .find(|(item, _)| *item == current)
        .map(|(_, text)| *text)
        .unwrap_or(values[0].1);
    let entity = cx.entity().downgrade();
    let trigger = picker::trigger(id, cx)
        .label(label)
        .dropdown_menu(move |mut menu, _, _| {
            for (value, text) in values {
                let handle = entity.clone();
                menu = menu.item(PopupMenuItem::new(text).checked(value == current).on_click(
                    move |_, window, cx| {
                        let _ = handle.update(cx, |this, cx| {
                            this.change_config(
                                tr::updated(),
                                window,
                                cx,
                                move |cfg| update(cfg, value),
                                |_, _, _, _| {},
                            );
                            cx.notify();
                        });
                    },
                ));
            }
            menu
        });
    h_flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_3()
        .py_1()
        .child(
            div()
                .text_size(BODY)
                .font_medium()
                .text_color(cx.theme().foreground)
                .child(title.into()),
        )
        .child(trigger)
}

/// One shared segmented control for every short choice on the page.
pub(super) fn choices<T: Copy + Eq + 'static, const N: usize>(
    id: &'static str,
    label: impl Into<SharedString>,
    current: T,
    values: [(T, &'static str); N],
    update: fn(&mut AppConfig, T),
    cx: &Context<ProxyFilterApp>,
) -> Div {
    choice_group(
        id,
        Some(label.into()),
        &values,
        current,
        move |app, value, window, cx| {
            app.change_config(
                tr::updated(),
                window,
                cx,
                move |cfg| update(cfg, value),
                |_, _, _, _| {},
            );
        },
        cx,
    )
}
