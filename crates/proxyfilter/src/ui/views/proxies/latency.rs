//! The one address every node and chain is timed against, edited in place
//! above the node table.
use crate::i18n::{common, nodes as tr};
use crate::ui::widgets::control::ControlExt;
use crate::ui::{components::hint, fields::Field, ProxyFilterApp};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, v_flex, IconName,
};
use gpui_kit::*;
use proxyfilter_core::DEFAULT_LATENCY_TEST_URL;

/// Open the editor with the address in use, or close it again.
pub(super) fn toggle(
    app: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    if app.latency_url.take().is_some() {
        return;
    }
    let current = app
        .core
        .config
        .read()
        .latency_test_url
        .clone()
        .unwrap_or_else(|| DEFAULT_LATENCY_TEST_URL.to_owned());
    app.latency_url = Some(Field::new_no_space(current, tr::latency_url, window, cx));
}

pub(super) fn strip(field: &Field, cx: &mut Context<ProxyFilterApp>) -> Div {
    v_flex()
        .flex_shrink_0()
        .gap_1()
        .child(
            h_flex()
                .items_end()
                .gap_2()
                .flex_wrap()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(240.))
                        .child(field.render(tr::latency_url(), cx)),
                )
                .child(
                    Button::new("latency-url-save")
                        .primary()
                        .text_label(tr::latency_url_save())
                        .on_click(cx.listener(|this, _, window, cx| {
                            let Some(field) = &this.latency_url else {
                                return;
                            };
                            let text = field.text(cx).trim().to_owned();
                            save(this, text, window, cx);
                        })),
                )
                .child(
                    Button::new("latency-url-default")
                        .text_label(tr::latency_url_default())
                        .on_click(cx.listener(|this, _, window, cx| {
                            save(this, DEFAULT_LATENCY_TEST_URL.to_owned(), window, cx);
                        })),
                )
                .child(
                    Button::new("latency-url-close")
                        .ghost()
                        .icon(IconName::Close)
                        .accessibility_label(common::close())
                        .tooltip(common::close())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.latency_url = None;
                            cx.notify();
                        })),
                ),
        )
        .child(hint(tr::latency_url_hint(), cx))
}

/// Store the address and time everything against it straight away.
fn save(
    app: &mut ProxyFilterApp,
    text: String,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let frame = app.frame();
    if !app.allows(frame) {
        return;
    }
    let mut cfg = app.core.config.read().clone();
    cfg.latency_test_url = (text != DEFAULT_LATENCY_TEST_URL).then_some(text);
    app.apply_async(
        frame,
        cfg,
        tr::latency_url_saved(),
        window,
        cx,
        |app, ok, _| {
            if !ok {
                return;
            }
            app.latency_url = None;
            let has_nodes = !app.core.config.read().proxies.is_empty();
            if has_nodes {
                if let Err(err) = app.core.probe_all_nodes(&[]) {
                    app.problem(&err);
                }
            }
        },
    );
    cx.notify();
}
