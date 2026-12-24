//! The main Mixed port: where it listens, whether it starts with the routing
//! engine, and its optional password.
use super::auth::AuthDraft;
use crate::i18n::ports as tr;
use crate::ui::components::{card, engine_status_tag, hint, horizontal_rule};
use crate::ui::widgets::control::{self, ControlExt};
use crate::ui::{tokens, ProxyFilterApp};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    v_flex, Disableable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{AppConfig, EngineMode};
use proxyfilter_engine::EngineStatus;

pub(super) fn render(
    app: &ProxyFilterApp,
    cfg: &AppConfig,
    cx: &mut Context<ProxyFilterApp>,
) -> Div {
    let legacy = cfg.active_engine == EngineMode::MixedInbound;
    let status = if app.core.main_listener_running() {
        EngineStatus::Running
    } else {
        EngineStatus::Stopped
    };
    let title = h_flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .text_size(tokens::SECTION_TITLE)
                .font_semibold()
                .child(tr::main_port_title()),
        )
        .child(engine_status_tag(status, cx));
    let mut panel = card(cx)
        .gap_2()
        .child(title)
        .child(hint(tr::main_port_protocols(), cx));
    if legacy {
        panel = panel.child(crate::ui::views::engines::legacy_port(app, cx));
    } else {
        panel = panel
            .child(follow_row(cfg, cx))
            .child(address_row(app, cfg, cx));
    }
    let used = app.core.main_address(cfg);
    if used
        != cfg
            .mixed_listen_addr
            .replacen("localhost:", "127.0.0.1:", 1)
    {
        panel = panel.child(hint(
            tr::main_port_moved(cfg.mixed_listen_addr.clone(), used),
            cx,
        ));
    }
    panel
        .child(horizontal_rule(cx))
        .child(password(app, cfg, cx))
}

fn labelled(title: &'static str, note: String, control: impl IntoElement, cx: &App) -> Div {
    h_flex()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(div().text_size(tokens::BODY).child(title))
                .child(hint(note, cx)),
        )
        .child(div().flex_shrink_0().child(control))
}

fn follow_row(cfg: &AppConfig, cx: &mut Context<ProxyFilterApp>) -> Div {
    let served = cfg.port_serves_main_listener();
    let note = if served {
        tr::main_port_served(cfg.mixed_listen_addr.clone())
    } else {
        tr::main_port_follow_note().to_owned()
    };
    let switch = Switch::new("main-port-follow")
        .accessibility_label(tr::main_port_follow())
        .checked(!served && cfg.stacked_engines.contains(&EngineMode::MixedInbound))
        .disabled(served)
        .on_change(cx.listener(|app, on: &bool, window, cx| {
            let on = *on;
            app.change_config(
                tr::saved(),
                window,
                cx,
                move |cfg| cfg.set_stacked(EngineMode::MixedInbound, on),
                |_, _, _| {},
            );
        }));
    labelled(tr::main_port_follow(), note, switch, cx)
}

fn address_row(app: &ProxyFilterApp, cfg: &AppConfig, cx: &mut Context<ProxyFilterApp>) -> Div {
    let dirty = app.listener.text(cx).trim() != cfg.mixed_listen_addr;
    h_flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(control::input(&app.listener.entity(), tr::field_listen())),
        )
        .child(
            Button::new("main-port-save")
                .text_label(tr::save())
                .disabled(!dirty)
                .on_click(cx.listener(|app, _, window, cx| {
                    let address = app.listener.text(cx).trim().to_owned();
                    app.change_config(
                        tr::saved(),
                        window,
                        cx,
                        move |cfg| cfg.mixed_listen_addr = address,
                        |_, _, _| {},
                    );
                })),
        )
}

fn password(app: &ProxyFilterApp, cfg: &AppConfig, cx: &mut Context<ProxyFilterApp>) -> Div {
    let editing = app.ports.main_auth.as_ref();
    let required = cfg.mixed_auth.is_some() || editing.is_some();
    let switch = Switch::new("main-port-password")
        .accessibility_label(tr::auth_title())
        .checked(required)
        .on_change(cx.listener(|app, on: &bool, window, cx| {
            if *on {
                app.ports.main_auth = Some(AuthDraft::new(None, window, cx));
                cx.notify();
                return;
            }
            app.ports.main_auth = None;
            if app.core.config.read().mixed_auth.is_some() {
                app.change_config(
                    tr::saved(),
                    window,
                    cx,
                    |cfg| cfg.mixed_auth = None,
                    |_, _, _| {},
                );
            }
            cx.notify();
        }));
    let mut block = v_flex().gap_2().child(labelled(
        tr::auth_title(),
        tr::auth_note().to_owned(),
        switch,
        cx,
    ));
    if let Some(draft) = editing {
        block = block.child(draft.render(cx)).child(
            h_flex().justify_end().child(
                Button::new("main-port-password-save")
                    .primary()
                    .text_label(tr::save())
                    .on_click(cx.listener(|app, _, window, cx| {
                        let Some(draft) = &app.ports.main_auth else {
                            return;
                        };
                        let auth = draft.value(cx);
                        app.change_config(
                            tr::saved(),
                            window,
                            cx,
                            move |cfg| cfg.mixed_auth = Some(auth),
                            |app, ok, _| {
                                if ok {
                                    app.ports.main_auth = None;
                                }
                            },
                        );
                    })),
            ),
        );
    }
    block.when_some(
        cfg.mixed_auth.as_ref().filter(|_| editing.is_none()),
        |block, auth| {
            let saved = auth.clone();
            block.child(
                h_flex().justify_end().child(
                    Button::new("main-port-password-edit")
                        .text_label(tr::auth_change(auth.username.clone()))
                        .on_click(cx.listener(move |app, _, window, cx| {
                            app.ports.main_auth = Some(AuthDraft::new(Some(&saved), window, cx));
                            cx.notify();
                        })),
                ),
            )
        },
    )
}
