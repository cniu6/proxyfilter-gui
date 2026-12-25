//! The main port as the first row of the list: the same columns and icon
//! buttons as the ports added here, without reordering, copy or delete.
use super::{account, kind, rows};
use crate::i18n::ports as tr;
use crate::ui::components::engine_status_tag;
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::reorder;
use crate::ui::{tokens, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, Disableable, Icon, Selectable, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{AppConfig, EngineMode};
use proxyfilter_engine::EngineStatus;

pub(super) fn row(app: &ProxyFilterApp, cfg: &AppConfig, cx: &mut Context<ProxyFilterApp>) -> Div {
    let theme = cx.theme();
    let status = if app.core.main_listener_running() {
        EngineStatus::Running
    } else {
        EngineStatus::Stopped
    };
    let caption = |text: String, color: Hsla| {
        div()
            .min_w_0()
            .text_size(tokens::CAPTION)
            .text_color(color)
            .child(text)
    };
    let used = app.core.main_address(cfg);
    let configured = cfg
        .mixed_listen_addr
        .replacen("localhost:", "127.0.0.1:", 1);
    let mut detail = h_flex()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(caption(used.clone(), theme.muted_foreground))
        .child(caption(
            tr::route_follow().to_owned(),
            theme.muted_foreground,
        ));
    if let Some(auth) = &cfg.mixed_auth {
        detail = detail.child(rows::account_tag(&auth.username, cx));
    }
    let mut body = v_flex()
        .flex_1()
        .min_w_0()
        .gap_1()
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_size(tokens::BODY)
                        .font_medium()
                        .child(tr::main_port_title()),
                )
                .child(engine_status_tag(status, cx)),
        )
        .child(detail);
    if used != configured {
        let note = tr::main_port_moved(cfg.mixed_listen_addr.clone(), used);
        body = body.child(caption(note, theme.warning));
    }
    let served = cfg.port_serves_main_listener();
    if served {
        let note = tr::main_port_served(cfg.mixed_listen_addr.clone());
        body = body.child(caption(note, theme.muted_foreground));
    }

    let row = h_flex()
        .w_full()
        .min_h(px(rows::ROW_H))
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .rounded(tokens::ROW_RADIUS)
        .border_1()
        .border_color(theme.border)
        .bg(theme.secondary)
        // Keeps the text in line with the rows that have a grip and a box.
        .child(div().invisible().child(reorder::grip(cx)))
        .child(
            div()
                .flex()
                .justify_center()
                .w(tokens::CONTROL_DENSE_H)
                .child(Icon::new(AssetIcon::EthernetPort).with_size(px(16.))),
        )
        .child(body)
        .child(actions(cfg, served, cx));
    v_flex().gap_1p5().child(row).when(
        cfg.active_engine == EngineMode::MixedInbound,
        // Old profiles that run the port as the engine keep its exit check.
        |block| block.child(crate::ui::views::engines::legacy_port(app, cx)),
    )
}

fn actions(cfg: &AppConfig, served: bool, cx: &Context<ProxyFilterApp>) -> Div {
    let name = tr::main_port_title();
    let follows = !served && cfg.stacked_engines.contains(&EngineMode::MixedInbound);
    let primary = cfg.active_engine == EngineMode::MixedInbound;
    let follow_tip = format!(
        "{} · {}",
        tr::main_port_follow(),
        tr::main_port_follow_note()
    );
    h_flex()
        .flex_shrink_0()
        .gap_1p5()
        .items_center()
        .child(
            Button::new("main-port-follow")
                .dense()
                .ghost()
                // Coloured while the port starts with the engine.
                .icon(
                    Icon::new(AssetIcon::Power).when(follows || primary, |icon| {
                        icon.text_color(cx.theme().primary)
                    }),
                )
                .selected(follows || primary)
                .disabled(served || primary)
                .accessibility_label(tr::main_port_follow())
                .tooltip(follow_tip)
                .on_click(cx.listener(move |app, _, window, cx| {
                    app.change_config(
                        tr::saved(),
                        window,
                        cx,
                        move |cfg| cfg.set_stacked(EngineMode::MixedInbound, !follows),
                        |_, _, _| {},
                    );
                })),
        )
        .child(
            Button::new("main-port-address")
                .dense()
                .ghost()
                .icon(AssetIcon::SquarePen)
                .accessibility_label(format!("{} · {name}", tr::edit()))
                .tooltip(tr::edit())
                .on_click(
                    cx.listener(|app, _, window, cx| account::open_main_address(app, window, cx)),
                ),
        )
        .child(kind::row_button(
            "main-port-type",
            None,
            cfg.mixed_protocol,
            name,
            cx,
        ))
        .child(rows::lock_button(
            "main-port-account",
            None,
            cfg.mixed_auth.is_some(),
            name,
            cx,
        ))
}
