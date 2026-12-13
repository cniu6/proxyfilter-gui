//! Stop, PAC consent and rebind require a second step. Reserved engines stay read-only.
mod commands;
mod state;

use self::{
    commands::{click, Event},
    state::{Action, View},
};
use crate::ui::{
    components::{card, hint, section_header, stage_tag, subcard},
    mode_label, Confirm, ProxyFiterApp,
};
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
    let (frame, mode, granted, address) = {
        let cfg = app.core.config.read();
        (
            app.frame(),
            cfg.active_engine,
            cfg.manual_pac_enabled,
            cfg.mixed_listen_addr.clone(),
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
        let mut row = subcard(cx).child(
            v_flex()
                .gap_1()
                .min_w_0()
                .flex_1()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .flex_wrap()
                        .child(div().text_sm().child(desc.name))
                        .child(stage_tag(desc.stage, cx))
                        .when(selected, |row| row.child(hint("当前选择", cx))),
                )
                .child(hint(desc.capabilities.notes.clone(), cx)),
        );
        if desc.stage == ImplementationStage::Real && (!selected || view.needs_consent()) {
            let (label, action) = match desc.mode {
                EngineMode::MixedInbound => ("使用此引擎", Action::Mixed),
                EngineMode::SystemProxyPac => ("启用手动 PAC", Action::Pac),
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
        .child(listener(app, view, &address, cx))
        .when(
            view.mode == EngineMode::SystemProxyPac && view.granted,
            |page| page.child(super::pac::render(app, cx)),
        )
        .children(list)
}

fn listener(app: &ProxyFiterApp, view: View, address: &str, cx: &Context<ProxyFiterApp>) -> Div {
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
                "停止监听"
            } else {
                "启动监听"
            })
            .on_click(click(view, Event::Select(action), cx))
            .into_any_element()
    });
    let mut panel = card(cx)
        .child(section_header(
            format!("{} · {address}", mode_label(view.mode)),
            if view.needs_consent() {
                "尚未确认手动 PAC，请在下方启用，或切换回 Mixed。"
            } else {
                "应用需手动接入 HTTP CONNECT 或 SOCKS5。仅接受回环地址，不修改系统代理。"
            },
            status_button,
            cx,
        ))
        .child(
            h_flex()
                .items_end()
                .gap_2()
                .child(
                    app.listener
                        .render("回环地址与端口（支持 IPv4、IPv6 或 localhost）", cx),
                )
                .child(
                    Button::new("revert-listener")
                        .small()
                        .outline()
                        .label("放弃编辑")
                        .on_click(click(view, Event::Revert, cx)),
                )
                .child(
                    Button::new("check-listener")
                        .small()
                        .outline()
                        .label("检查变更")
                        .on_click(click(view, Event::Check, cx)),
                ),
        )
        .when_some(app.listener_failure.clone(), |panel, reason| {
            panel.child(hint(reason, cx).text_color(cx.theme().danger))
        });
    if let Some(Confirm::Engine(review)) = &app.confirm {
        if let Some(warning) = review.action.warning() {
            panel = panel.child(confirm(view, review, warning, cx));
        }
    }
    panel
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
                .label("取消")
                .on_click(click(view, Event::Cancel, cx)),
        )
        .child(
            Button::new("confirm-engine")
                .small()
                .danger()
                .label("确认执行")
                .on_click(click(view, Event::Confirm(review.clone()), cx)),
        )
}
