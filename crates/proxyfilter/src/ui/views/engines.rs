//! The engine page: host compatibility strip, the current mode card (with the
//! loopback port, exit IP check and opt-in system proxy only for modes that
//! open a port), the modes this system offers with live readiness badges and
//! switches, and a guide to which mode to use here.
mod commands;
mod descriptor;
mod listener;
#[cfg(test)]
mod localization;
mod matrix;
mod platform;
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
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    theme::ActiveTheme,
    v_flex, Disableable, IconName, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{EngineMode, ImplementationStage, DEFAULT_ENGINE};
use proxyfilter_engine::{assess_engine, probe_host, EngineStatus, ReadinessLevel};
pub(in crate::ui) use state::Review;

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

    let missing_drivers = cfg!(windows)
        && (env.wintun_dll.is_none()
            || (env.arch != "aarch64"
                && (env.windivert_dll.is_none() || env.windivert_sys.is_none())));
    let mut actions = h_flex().items_center().gap_1p5().flex_wrap();
    if cfg!(windows) && !env.is_elevated {
        actions = actions.child(
            Button::new("request-elevation-btn")
                .dense()
                .primary()
                .icon(AssetIcon::ShieldAlert)
                .text_label(tr::elevate_btn())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open_elevation_modal(crate::elevation::ElevationTarget::ElevateOnly, cx);
                })),
        );
    }
    if missing_drivers {
        actions = actions.child(
            Button::new("download-drivers-btn")
                .dense()
                .icon(AssetIcon::Download)
                .text_label(if app.drivers_downloading {
                    tr::drivers_downloading()
                } else {
                    tr::drivers_download_btn()
                })
                .disabled(app.drivers_downloading)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.download_drivers_now(window, cx);
                })),
        );
    }
    actions = actions.child(
        Button::new("refresh-host-compat")
            .dense()
            .icon(IconName::Undo2)
            .text_label(tr::host_compat_refresh())
            .on_click(cx.listener(|this, _, _, cx| {
                this.host_env = probe_host(Some(&this.core.data_dir));
                this.elevated = this.host_env.is_elevated;
                cx.notify();
            })),
    );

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
            .child(actions),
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
        .child(matrix::render(app, cx))
}

/// Whether a mode's switch is on, and whether the user can flip it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LayerSwitch {
    /// The local port while PAC runs on it: on, and PAC has to go first.
    Base,
    /// Manual PAC: an opt-in addition to the local port.
    Optional { on: bool },
    /// A mode that runs on its own. Turning it off returns to the fallback.
    Exclusive { mode: EngineMode, on: bool },
    /// The fallback mode while it is selected: there is nothing to turn back to.
    Default,
    /// Not implemented yet: off, and cannot be turned on.
    Reserved,
}

/// The mode a switch returns to when the user turns the current one off:
/// the default when it is built here, otherwise the always-available local port.
fn fallback(app: &ProxyFilterApp) -> EngineMode {
    let built = app
        .descriptors
        .iter()
        .any(|d| d.mode == DEFAULT_ENGINE && d.stage == ImplementationStage::Real);
    if built && platform::offered(DEFAULT_ENGINE, platform::HostOs::current()) {
        DEFAULT_ENGINE
    } else {
        EngineMode::MixedInbound
    }
}

fn layer_switch(
    mode: EngineMode,
    stage: ImplementationStage,
    view: View,
    fallback: EngineMode,
) -> LayerSwitch {
    if stage != ImplementationStage::Real {
        return LayerSwitch::Reserved;
    }
    match mode {
        EngineMode::MixedInbound if view.mode == EngineMode::SystemProxyPac => LayerSwitch::Base,
        EngineMode::SystemProxyPac => LayerSwitch::Optional {
            on: view.mode == EngineMode::SystemProxyPac && view.granted,
        },
        other if other == fallback && view.mode == other => LayerSwitch::Default,
        other => LayerSwitch::Exclusive {
            mode: other,
            on: view.mode == other,
        },
    }
}

fn switch_action(mode: EngineMode) -> Action {
    if mode == EngineMode::MixedInbound {
        Action::Mixed
    } else {
        Action::Switch(mode)
    }
}

fn layers(app: &ProxyFilterApp, view: View, cx: &mut Context<ProxyFilterApp>) -> Div {
    let os = platform::HostOs::current();
    let back = fallback(app);
    let mut ordered: Vec<_> = app
        .descriptors
        .iter()
        // A profile imported from another system keeps its mode visible.
        .filter(|desc| platform::offered(desc.mode, os) || desc.mode == view.mode)
        .collect();
    ordered.sort_by_key(|desc| platform::display_rank(desc.mode));
    let theme = cx.theme().clone();
    let rows = ordered.into_iter().enumerate().map(|(i, desc)| {
        let switch = layer_switch(desc.mode, desc.stage, view, back);
        let readiness = assess_engine(desc.mode, &app.host_env);
        let on = matches!(
            switch,
            LayerSwitch::Base
                | LayerSwitch::Default
                | LayerSwitch::Optional { on: true }
                | LayerSwitch::Exclusive { on: true, .. }
        );
        let implemented = desc.stage == ImplementationStage::Real;
        let (url, copy) = if desc.mode == EngineMode::SystemProxyPac {
            super::pac::layer_extras(app, cx)
        } else {
            (None, None)
        };
        let pac_sys_proxy_btn = if desc.mode == EngineMode::SystemProxyPac
            && view.mode == EngineMode::SystemProxyPac
            && view.granted
            && view.status == EngineStatus::Running
        {
            let applied = app.core.is_os_system_proxy_applied();
            let btn = Button::new("pac-row-sys-proxy")
                .dense()
                .icon(IconName::Globe)
                .text_label(if applied {
                    tr::sys_proxy_applied_badge()
                } else {
                    tr::sys_proxy_apply_pac()
                })
                .tooltip(tr::sys_proxy_summary())
                .on_click(cx.listener(move |this, _, _, cx| {
                    let enable = !this.core.is_os_system_proxy_applied();
                    match this.core.set_os_system_proxy(enable) {
                        Ok(()) => {
                            this.message(if enable {
                                tr::sys_proxy_enabled()
                            } else {
                                tr::sys_proxy_restored()
                            });
                        }
                        Err(err) => this.problem(&err),
                    }
                    cx.notify();
                }));
            Some(if applied {
                btn.primary().into_any_element()
            } else {
                btn.into_any_element()
            })
        } else {
            None
        };
        let title = descriptor::title(desc.mode);
        let control = Switch::new(("layer", i))
            .accessibility_label(title)
            .checked(on)
            .map(|s| match switch {
                LayerSwitch::Base => s.disabled(true).tooltip(tr::base_layer()),
                LayerSwitch::Default => s.disabled(true).tooltip(tr::default_layer()),
                LayerSwitch::Optional { .. } => {
                    s.on_change(toggle(view, Action::Pac, Action::Mixed, cx))
                }
                LayerSwitch::Exclusive { mode, .. } => {
                    s.on_change(toggle(view, switch_action(mode), switch_action(back), cx))
                }
                LayerSwitch::Reserved => s.disabled(true).tooltip(tr::reserved_layer()),
            });
        let port_badge = if platform::opens_port(desc.mode) {
            semantic_badge(tr::port_badge(), theme.warning, cx)
        } else {
            semantic_badge(tr::no_port_badge(), theme.info, cx)
        };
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
                            .when(platform::recommended(desc.mode) && implemented, |r| {
                                r.child(semantic_badge(tr::recommended_badge(), theme.success, cx))
                            })
                            .child(port_badge)
                            .child(stage_tag(desc.stage, cx))
                            .child(readiness_badge(&readiness.level, cx)),
                    )
                    .child(hint(descriptor::description(desc), cx))
                    .child(hint(platform::usage(desc.mode), cx).text_color(theme.foreground))
                    .when_some(url, |col, url| {
                        col.child(
                            div()
                                .text_size(tokens::CAPTION)
                                .text_color(theme.foreground)
                                .child(url),
                        )
                    }),
            )
            .children(pac_sys_proxy_btn)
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

    fn view(mode: EngineMode, granted: bool) -> View {
        View {
            frame: Gate::default().frame(1),
            mode,
            granted,
            status: EngineStatus::Running,
        }
    }

    #[test]
    fn tun_is_the_default_the_port_is_opt_in_and_pac_stacks_on_it() {
        let tun = EngineMode::Tun;
        let mixed = EngineMode::MixedInbound;
        let pac = EngineMode::SystemProxyPac;
        let sw = |mode, stage, v| layer_switch(mode, stage, v, tun);
        // The default mode cannot be switched off: there is nothing to return to.
        assert_eq!(sw(tun, Real, view(tun, false)), LayerSwitch::Default);
        // The local port is off by default and switches on like any other mode.
        assert_eq!(
            sw(mixed, Real, view(tun, false)),
            LayerSwitch::Exclusive {
                mode: mixed,
                on: false
            }
        );
        assert_eq!(
            sw(mixed, Real, view(mixed, false)),
            LayerSwitch::Exclusive {
                mode: mixed,
                on: true
            }
        );
        assert_eq!(
            sw(tun, Real, view(mixed, false)),
            LayerSwitch::Exclusive {
                mode: tun,
                on: false
            }
        );
        // PAC runs on the port, so the port stays on under it.
        assert_eq!(sw(mixed, Real, view(pac, true)), LayerSwitch::Base);
        assert_eq!(sw(mixed, Real, view(pac, false)), LayerSwitch::Base);
        assert_eq!(
            sw(pac, Real, view(tun, false)),
            LayerSwitch::Optional { on: false }
        );
        assert_eq!(
            sw(pac, Real, view(pac, true)),
            LayerSwitch::Optional { on: true }
        );
        // A PAC selection nobody confirmed is shown off until confirmed here.
        assert_eq!(
            sw(pac, Real, view(pac, false)),
            LayerSwitch::Optional { on: false }
        );
        // A mode that is not implemented never offers a working switch.
        for mode in [tun, pac, EngineMode::WfpCalloutRedirect] {
            assert_eq!(
                sw(mode, PreRegisteredStub, view(tun, false)),
                LayerSwitch::Reserved
            );
        }
        // Where TUN is not built, the local port is the fallback and stays on.
        assert_eq!(
            layer_switch(mixed, Real, view(mixed, false), mixed),
            LayerSwitch::Default
        );
    }
}
