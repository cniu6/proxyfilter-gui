//! Lightweight header bar above the rules toolbar: active profile, config
//! modal trigger and compact listener control.
mod engine;
mod profile;
mod save;

use crate::ui::{components::vertical_rule, ProxyFilterApp};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

pub(super) fn render(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    let mut column = v_flex().gap_1().child(
        h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .px_1()
            .child(
                h_flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(profile::group(app, cx))
                    .child(vertical_rule(cx).h(px(16.)))
                    .child(engine::group(app, cx)),
            ),
    );
    if let Some(form) = save::render(app, cx) {
        column = column.child(form);
    }
    column
}
