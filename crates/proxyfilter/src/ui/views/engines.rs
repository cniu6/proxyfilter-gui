//! The engine page: host compatibility strip, compact listening-port card
//! (with exit IP check and opt-in OS system proxy), routing layers with live
//! readiness badges & switches, and the hierarchy guide matrix.
mod commands;
mod descriptor;
mod listener;
#[cfg(test)]
mod localization;
mod matrix;
mod state;

use self::{
    commands::{click, toggle, Event},
    state::{Action, View},
};
use crate::i18n::{common, engines as tr};
use crate::ui::widgets::control::ControlExt;
use crate::ui::{
    components::{card, hint, stage_tag},
    tokens,
    widgets::{data_table, pill::semantic_badge},
    ProxyFilterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    theme::ActiveTheme,
    v_flex, Disableable, IconName, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{EngineMode, ImplementationStage};
use proxyfilter_engine::{assess_engine, probe_host, ReadinessLevel};
pub(in crate::ui) use state::Review;

/// Application layer (top) -> system hook / virtual NIC -> lowest kernel driver (bottom).
fn layer_rank(mode: EngineMode) -> u8 {
    match mode {
        EngineMode::MixedInbound => 1,
        EngineMode::SystemProxyPac => 2,
        EngineMode::WinsockHook => 3,
        EngineMode::DirectNic => 4,
        EngineMode::Tun => 5,
        EngineMode::WfpCalloutRedirect => 6,
        EngineMode::WfpFirewall => 7,
        EngineMode::WinDivert => 8,
    }
}

fn layer_label(mode: EngineMode) -> &'static str {
    match mode {
        EngineMode::MixedInbound => tr::layer_l7(),
        EngineMode::SystemProxyPac => tr::layer_pac(),
        EngineMode::WinsockHook => tr::layer_hook(),
        EngineMode::DirectNic => tr::layer_nic(),
        EngineMode::Tun => tr::layer_tun(),
        EngineMode::WfpCalloutRedirect => tr::layer_wfp_redirect(),
        EngineMode::WfpFirewall => tr::layer_wfp_fw(),
        EngineMode::WinDivert => tr::layer_kernel(),
    }
}

fn readiness_badge(level: &ReadinessLevel, cx: &App) -> Div {
    let theme = cx.theme();
    let (label, color) = match level {
        ReadinessLevel::Ready => (tr::ready_ready(), theme.success),
        ReadinessLevel::NeedsElevation => (tr::ready_admin(), theme.warning),
        ReadinessLevel::MissingDriver => (tr::ready_driver(), theme.warning),
        ReadinessLevel::BlockedByPolicy => (tr::ready_policy(), theme.danger),
        ReadinessLevel::UnsupportedOs => (tr::ready_unsupported(), theme.muted_foreground),
    };
    semantic_badge(label, color, cx)
}

fn host_compat_strip(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    let theme = cx.theme().clone();
    let env = &app.host_env;
    let priv_badge = if env.is_elevated {
        semantic_badge(tr::host_elevated_yes(), theme.success, cx)
    } else {
        semantic_badge(tr::host_elevated_no(), theme.warning, cx)
    };
    let mut badges = h_flex()
        .items_center()
        .gap_1p5()
        .flex_wrap()
        .child(semantic_badge(
            format!("{} · {}", env.os_version, env.arch),
            theme.info,
            cx,
        ))
        .child(priv_badge);
    if cfg!(windows) {
        let wintun = if env.wintun_dll.is_some() {
            semantic_badge(tr::host_driver_ready("wintun.dll"), theme.success, cx)
        } else {
            semantic_badge(
                tr::host_driver_missing("wintun.dll"),
                theme.muted_foreground,
                cx,
            )
        };
        let divert = if env.windivert_dll.is_some() && env.windivert_sys.is_some() {
            semantic_badge(tr::host_driver_ready("WinDivert"), theme.success, cx)
        } else {
            semantic_badge(
                tr::host_driver_missing("WinDivert"),
                theme.muted_foreground,
                cx,
            )
        };
        badges = badges.child(wintun).child(divert);
    }

    card(cx).child(
        h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .justify_between()
            .gap_2()
            .flex_wrap()
            .child(
                v_flex()
                    .gap_1()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .text_size(tokens::CAPTION)
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child(tr::host_compat_title()),
                    )
                    .child(badges),
            )
            .child(
                Button::new("refresh-host-compat")
                    .dense()
                    .icon(IconName::Undo2)
                    .text_label(tr::host_compat_refresh())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.host_env = probe_host(Some(&this.core.data_dir));
                        cx.notify();
                    })),
            ),
    )
}

/// Every control observes one committed selection and the current live status.
pub(crate) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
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
    v_flex()
        .gap_2p5()
        .child(host_compat_strip(app, cx))
        .child(listener::render(app, view, &address, auto_start, cx))
        .child(layers(app, view, cx))
        .child(matrix::render(cx))
}

/// Whether a layer's switch is on, and whether the user can flip it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LayerSwitch {
    /// Mixed: the base every stacking layer runs on when Mixed/PAC is selected.
    Base,
    /// Manual PAC: an opt-in layer on top of the running Mixed port.
    Optional { on: bool },
    /// Standalone implemented engine (DirectNIC, TUN, WFP, WinDivert) that switches exclusively.
    Exclusive { mode: EngineMode, on: bool },
    /// Not implemented yet: off, and cannot be turned on.
    Reserved,
}

fn layer_switch(mode: EngineMode, stage: ImplementationStage, view: View) -> LayerSwitch {
    match (mode, stage) {
        (EngineMode::MixedInbound, ImplementationStage::Real) => {
            if matches!(
                view.mode,
                EngineMode::MixedInbound | EngineMode::SystemProxyPac
            ) {
                LayerSwitch::Base
            } else {
                LayerSwitch::Exclusive {
                    mode: EngineMode::MixedInbound,
                    on: false,
                }
            }
        }
        (EngineMode::SystemProxyPac, ImplementationStage::Real) => LayerSwitch::Optional {
            on: view.mode == EngineMode::SystemProxyPac && view.granted,
        },
        (other, ImplementationStage::Real) => LayerSwitch::Exclusive {
            mode: other,
            on: view.mode == other,
        },
        _ => LayerSwitch::Reserved,
    }
}

fn layers(app: &ProxyFilterApp, view: View, cx: &mut Context<ProxyFilterApp>) -> Div {
    let mut ordered: Vec<_> = app.descriptors.iter().collect();
    ordered.sort_by_key(|desc| layer_rank(desc.mode));
    let theme = cx.theme().clone();
    let rows = ordered.into_iter().enumerate().map(|(i, desc)| {
        let switch = layer_switch(desc.mode, desc.stage, view);
        let readiness = assess_engine(desc.mode, &app.host_env);
        let on = matches!(
            switch,
            LayerSwitch::Base
                | LayerSwitch::Optional { on: true }
                | LayerSwitch::Exclusive { on: true, .. }
        );
        let stackable = matches!(
            desc.mode,
            EngineMode::MixedInbound | EngineMode::SystemProxyPac
        );
        let implemented = desc.stage == ImplementationStage::Real;
        let (url, copy) = if desc.mode == EngineMode::SystemProxyPac {
            super::pac::layer_extras(app, cx)
        } else {
            (None, None)
        };
        let title = descriptor::title(desc.mode);
        let control = Switch::new(("layer", i))
            .accessibility_label(title)
            .checked(on)
            .map(|s| match switch {
                LayerSwitch::Base => s.disabled(true).tooltip(tr::base_layer()),
                LayerSwitch::Optional { .. } => {
                    s.on_change(toggle(view, Action::Pac, Action::Mixed, cx))
                }
                LayerSwitch::Exclusive { mode, .. } => {
                    let on_action = if mode == EngineMode::MixedInbound {
                        Action::Mixed
                    } else {
                        Action::Switch(mode)
                    };
                    s.on_change(toggle(view, on_action, Action::Mixed, cx))
                }
                LayerSwitch::Reserved => s.disabled(true).tooltip(tr::reserved_layer()),
            });
        h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap_2p5()
            .px_3()
            .py_2()
            .when(i > 0, |r| r.border_t_1().border_color(theme.border))
            .when(i % 2 == 1, |r| r.bg(data_table::zebra_bg(cx)))
            .child(data_table::row_rail(on, theme.primary))
            .child(
                v_flex()
                    .gap_0p5()
                    .min_w_0()
                    .flex_1()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .flex_wrap()
                            .child(
                                div()
                                    .text_size(tokens::TABLE_TEXT)
                                    .font_semibold()
                                    .text_color(if implemented {
                                        theme.foreground
                                    } else {
                                        theme.muted_foreground
                                    })
                                    .child(title),
                            )
                            .child(semantic_badge(
                                layer_label(desc.mode),
                                theme.muted_foreground,
                                cx,
                            ))
                            .when(stackable, |r| {
                                r.child(semantic_badge(tr::concurrent_badge(), theme.info, cx))
                            })
                            .child(stage_tag(desc.stage, cx))
                            .child(readiness_badge(&readiness.level, cx)),
                    )
                    .child(hint(descriptor::description(desc), cx))
                    .when_some(url, |col, url| {
                        col.child(
                            div()
                                .text_size(tokens::CAPTION)
                                .text_color(theme.foreground)
                                .child(url),
                        )
                    }),
            )
            .children(copy)
            .child(div().flex_shrink_0().child(control))
    });
    data_table::table_card(cx)
        .child(
            data_table::table_header(cx)
                .child(div().flex_1().min_w_0().child(tr::layers_title()))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(tokens::CAPTION)
                        .font_normal()
                        .child(tr::matrix_axis_badge()),
                ),
        )
        .children(rows)
}

pub(super) fn review_warning(review: &Review) -> Option<String> {
    review.action.warning()
}

pub(super) fn cancel_listener(
    review: &Review,
    cx: &Context<ProxyFilterApp>,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    let weak = cx.weak_entity();
    let frame = review.source.frame;
    move |_, _, cx| {
        let _ = weak.update(cx, |app, cx| {
            let _ = frame;
            app.gate.invalidate();
            app.confirm = None;
            app.message(tr::cancelled());
            cx.notify();
        });
    }
}

pub(super) fn confirm_modal_actions(
    review: &Review,
    cx: &Context<ProxyFilterApp>,
) -> (&'static str, bool, Div) {
    let view = review.source;
    let (title, danger) = match &review.action {
        Action::Stop => (tr::stop(), true),
        Action::Pac => (tr::enable_pac(), false),
        Action::Rebind(_) => (tr::save(), false),
        Action::Start => (tr::start(), false),
        Action::Mixed => (tr::use_mixed(), false),
        Action::Switch(_) => (tr::switch_engine(), false),
    };
    let buttons = h_flex()
        .justify_end()
        .gap_2()
        .items_center()
        .child(
            Button::new("cancel-engine")
                .text_label(common::cancel())
                .on_click(click(view, Event::Cancel, cx)),
        )
        .child({
            let btn = Button::new("confirm-engine")
                .text_label(tr::confirm_action())
                .on_click(click(view, Event::Confirm(review.clone()), cx));
            if danger {
                btn.danger()
            } else {
                btn.primary()
            }
        });
    (title, danger, buttons)
}

#[cfg(test)]
mod tests {
    use super::{layer_switch, LayerSwitch, View};
    use crate::ui::gate::Gate;
    use proxyfilter_core::{EngineMode, ImplementationStage::*};
    use proxyfilter_engine::EngineStatus;

    #[test]
    fn mixed_is_the_base_pac_stacks_on_it_and_reserved_layers_stay_off() {
        let view = |mode, granted| View {
            frame: Gate::default().frame(1),
            mode,
            granted,
            status: EngineStatus::Running,
        };
        let mixed = view(EngineMode::MixedInbound, false);
        let pac = view(EngineMode::SystemProxyPac, true);
        let unconfirmed = view(EngineMode::SystemProxyPac, false);
        for v in [mixed, pac, unconfirmed] {
            assert_eq!(
                layer_switch(EngineMode::MixedInbound, Real, v),
                LayerSwitch::Base
            );
            assert_eq!(
                layer_switch(EngineMode::Tun, PreRegisteredStub, v),
                LayerSwitch::Reserved
            );
        }
        let pac_on = |v| layer_switch(EngineMode::SystemProxyPac, Real, v);
        assert_eq!(pac_on(mixed), LayerSwitch::Optional { on: false });
        assert_eq!(pac_on(pac), LayerSwitch::Optional { on: true });
        // A PAC selection nobody confirmed is shown off until confirmed here.
        assert_eq!(pac_on(unconfirmed), LayerSwitch::Optional { on: false });
        // A layer that is not implemented never offers a working switch.
        assert_eq!(
            layer_switch(EngineMode::SystemProxyPac, PreRegisteredStub, pac),
            LayerSwitch::Reserved
        );
        // Real standalone engines offer an exclusive switch.
        assert_eq!(
            layer_switch(EngineMode::Tun, Real, mixed),
            LayerSwitch::Exclusive {
                mode: EngineMode::Tun,
                on: false
            }
        );
        assert_eq!(
            layer_switch(EngineMode::Tun, Real, view(EngineMode::Tun, false)),
            LayerSwitch::Exclusive {
                mode: EngineMode::Tun,
                on: true
            }
        );
    }
}
