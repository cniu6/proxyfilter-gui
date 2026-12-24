//! Strict mode: block the network from boot until the app routes it. Turning
//! it on cuts other programs off at once, so it asks a second time.
use crate::i18n::protection as tr;
use crate::ui::components::{card, hint, horizontal_rule};
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::pill::semantic_badge;
use crate::ui::{tokens, ProxyFilterApp};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    theme::ActiveTheme,
    v_flex, Disableable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

pub(super) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let status = app.core.strict_status();
    let theme = cx.theme();
    let badge = status.on.then(|| {
        if status.routing {
            semantic_badge(tr::strict_routing(), theme.success, cx)
        } else {
            semantic_badge(tr::strict_blocking(), theme.warning, cx)
        }
    });
    let note = if status.supported {
        tr::strict_summary()
    } else {
        tr::strict_unsupported()
    };
    let switch = Switch::new("strict-mode")
        .accessibility_label(tr::strict_title())
        .checked(status.on || app.strict_confirm)
        .disabled(!status.supported)
        .on_change(cx.listener(|app, on: &bool, _, cx| {
            app.strict_confirm = *on && !app.core.strict_status().on;
            if !*on && app.core.strict_status().on {
                apply(app, false);
            }
            cx.notify();
        }));
    card(cx)
        .gap_2()
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(tokens::SECTION_TITLE)
                                        .font_semibold()
                                        .child(tr::strict_title()),
                                )
                                .children(badge),
                        )
                        .child(hint(note, cx)),
                )
                .child(div().flex_shrink_0().child(switch)),
        )
        .when(app.strict_confirm, |panel| {
            panel.child(horizontal_rule(cx)).child(
                v_flex()
                    .gap_2()
                    .child(hint(tr::strict_warning(), cx).text_color(cx.theme().warning))
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("strict-cancel")
                                    .text_label(crate::i18n::common::cancel())
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.strict_confirm = false;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("strict-confirm")
                                    .danger()
                                    .text_label(tr::strict_confirm())
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.strict_confirm = false;
                                        apply(app, true);
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
        })
        .when(status.on, |panel| {
            let script = app.core.data_dir.join("strict-recovery.cmd");
            panel.child(hint(tr::strict_recovery(script.display()), cx))
        })
}

fn apply(app: &mut ProxyFilterApp, on: bool) {
    match app.core.set_strict(on) {
        Ok(()) if on => app.message(tr::strict_enabled()),
        Ok(()) => app.message(tr::strict_disabled()),
        Err(error) => app.problem(&error),
    }
}
