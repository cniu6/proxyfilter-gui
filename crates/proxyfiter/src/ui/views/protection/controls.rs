//! Controlled settings: render the saved value, edit only the selected field on a fresh profile.
use crate::i18n::protection as tr;
use crate::ui::{components::setting_switch_row, ProxyFiterApp};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, IconName, Sizable, StyledExt,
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
        cx.listener(move |app, next: &bool, _, cx| {
            app.change_config(tr::saved(), |cfg| update(cfg, *next));
            cx.notify();
        }),
        cx,
    )
}

/// Keep each choice explicit, including its group and selection for accessible labels.
pub(super) fn choices<T: Copy + Eq + 'static, const N: usize>(
    id: &'static str,
    label: impl Into<SharedString>,
    current: T,
    values: [(T, &'static str); N],
    update: fn(&mut AppConfig, T),
    cx: &Context<ProxyFiterApp>,
) -> Div {
    let label = label.into();
    let mut row = h_flex()
        .items_center()
        .flex_wrap()
        .gap_2()
        .child(div().text_xs().font_semibold().child(label.clone()));
    for (index, (value, name)) in values.into_iter().enumerate() {
        let button = Button::new((id, index)).small().label(name);
        row = row.child(if value == current {
            button
                .primary()
                .icon(IconName::Check)
                .accessibility_label(tr::selected(&label, name))
        } else {
            button
                .outline()
                .accessibility_label(tr::choice(&label, name))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.change_config(tr::updated(), |cfg| update(cfg, value));
                    cx.notify();
                }))
        });
    }
    row
}
