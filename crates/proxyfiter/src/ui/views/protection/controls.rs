//! Controlled settings: render the saved value, edit only the selected field on a fresh profile.
use crate::i18n::protection as tr;
use crate::ui::{
    components::{choice_group, setting_switch_row},
    ProxyFiterApp,
};
use gpui_kit::*;
use proxyfiter_core::AppConfig;

/// Route switches through the same validated save path as the other settings pages.
pub(super) fn toggle(
    id: &'static str,
    title: &'static str,
    detail: &'static str,
    checked: bool,
    update: fn(&mut AppConfig, bool),
    cx: &Context<ProxyFiterApp>,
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

/// One shared segmented control for every choice on the page.
pub(super) fn choices<T: Copy + Eq + 'static, const N: usize>(
    id: &'static str,
    label: impl Into<SharedString>,
    current: T,
    values: [(T, &'static str); N],
    update: fn(&mut AppConfig, T),
    cx: &Context<ProxyFiterApp>,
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
