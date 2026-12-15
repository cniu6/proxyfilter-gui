//! Stop, PAC consent and rebind require a second step. Reserved engines stay read-only.
mod commands;
mod descriptor;
#[cfg(test)]
mod localization;
mod state;

use self::{
    commands::{click, Event},
    state::{Action, View},
};
use crate::i18n::{common, engines as tr};
use crate::ui::{
    components::{card, hint, section_header, setting_icon_switch_row, stage_tag, subcard_hover},
    mode_label, Confirm, ProxyFiterApp,
};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::{EngineMode, ImplementationStage};
pub(in crate::ui) use state::Review;

/// Every control observes one committed selection and the current live status.
pub(crate) fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> Div {
    let (frame, mode, granted, address, auto_start) = {
        let cfg = app.core.config.read();
        (
            app.frame(),
            cfg.active_engine,
            cfg.manual_pac_enabled,
            cfg.mixed_listen_addr.clone(),
            cfg.auto_start_listener,
        )
    };
    let view = View {
        frame,
        mode,
        granted,
        status: app.core.engine_status(),
    };
    let list = app.descriptors.iter().enumerate().map(|(i, desc)| {
        let selected = view.mode == desc.mode;
        let mut row = subcard_hover(cx).child(
            v_flex()
                .gap_1()
                .min_w_0()
                .flex_1()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .flex_wrap()
                        .child(div().text_sm().child(descriptor::title(desc.mode)))
                        .child(stage_tag(desc.stage, cx))
                        .when(selected, |row| row.child(hint(tr::selected(), cx))),
                )
                .child(hint(descriptor::description(desc), cx)),
        );
        if desc.stage == ImplementationStage::Real && (!selected || view.needs_consent()) {
            let (label, action) = match desc.mode {
                EngineMode::MixedInbound => (tr::use_mixed(), Action::Mixed),
                EngineMode::SystemProxyPac => (tr::enable_pac(), Action::Pac),
                _ => return row,
            };
            row = row.child(
                Button::new(("activate", i))
                    .small()
                    .outline()
                    .label(label)
                    .on_click(click(view, Event::Select(action), cx)),
            );
        }
        row
    });
    v_flex()
        .gap_2()
        .child(listener(app, view, &address, auto_start, cx))
        .when(
            view.mode == EngineMode::SystemProxyPac && view.granted,
            |page| page.child(super::pac::render(app, cx)),
        )
        .children(list)
}

fn listener(
    app: &ProxyFiterApp,
    view: View,
    address: &str,
    auto_start: bool,
    cx: &Context<ProxyFiterApp>,
) -> Div {
    let control = view.control().filter(|_| {
        app.descriptors
            .iter()
            .any(|d| d.mode == view.mode && d.stage == ImplementationStage::Real)
    });
    let status_button = control.map(|action| {
        Button::new("engine-control")
            .small()
            .outline()
            .label(if action == Action::Stop {
                tr::stop()
            } else {
                tr::start()
            })
            .on_click(click(view, Event::Select(action), cx))
            .into_any_element()
    });
    let mut panel = card(cx)
        .child(section_header(
            tr::listener(mode_label(view.mode), address),
            if view.needs_consent() {
                tr::needs_consent()
            } else {
                tr::manual_setup()
            },
            status_button,
            cx,
        ))
        .child(
            h_flex()
                .when(app.compact, |row| row.flex_col().items_stretch())
                .when(!app.compact, |row| row.items_end())
                .gap_2()
                .child(app.listener.render(tr::endpoint(), cx))
                .child(
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            Button::new("revert-listener")
                                .small()
                                .outline()
                                .label(tr::discard())
                                .on_click(click(view, Event::Revert, cx)),
                        )
                        .child(
                            Button::new("check-listener")
                                .small()
                                .outline()
                                .label(tr::review())
                                .on_click(click(view, Event::Check, cx)),
                        ),
                ),
        )
        .when_some(app.listener_failure, |panel, reason| {
            let label = tr::previous_failure(reason.text(), reason.code());
            panel.child(hint(label, cx).text_color(cx.theme().danger))
        });
    if let Some(Confirm::Engine(review)) = &app.confirm {
        if let Some(warning) = review.action.warning() {
            panel = panel.child(confirm(view, review, warning, cx));
        }
    }
    panel = panel
        .child(div().h(px(1.)).bg(cx.theme().border))
        .child(setting_icon_switch_row(
            "engines-auto-start",
            AssetIcon::Power,
            tr::auto_start_title(),
            tr::auto_start_summary(),
            auto_start,
            cx.listener(|app, next: &bool, window, cx| {
                let enabled = *next;
                app.change_config(
                    tr::saved(),
                    window,
                    cx,
                    move |cfg| cfg.auto_start_listener = enabled,
                    |_, _, _, _| {},
                );
                cx.notify();
            }),
            cx,
        ));
    panel.child(super::pac::render(app, cx))
}

fn confirm(view: View, review: &Review, warning: String, cx: &Context<ProxyFiterApp>) -> Div {
    h_flex()
        .gap_2()
        .items_center()
        .flex_wrap()
        .child(hint(warning, cx))
        .child(
            Button::new("cancel-engine")
                .small()
                .outline()
                .label(common::cancel())
                .on_click(click(view, Event::Cancel, cx)),
        )
        .child(
            Button::new("confirm-engine")
                .small()
                .danger()
                .label(tr::confirm_action())
                .on_click(click(view, Event::Confirm(review.clone()), cx)),
        )
}
