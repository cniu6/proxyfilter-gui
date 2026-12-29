//! The engine page: host compatibility strip, the current mode card (with the
//! loopback port, exit IP check and opt-in system proxy only for modes that
//! open a port), the modes this system offers with live readiness and
//! switches, and below them what each mode does and when to use it.
use crate::ui::widgets::prose::prose;
pub(in crate::ui) mod availability;
mod commands;
pub(in crate::ui) mod console;
mod dependencies;
mod descriptor;
mod listener;
#[cfg(test)]
mod localization;
mod matrix;
mod platform;
mod state;
pub(crate) mod tun_modal;

use self::{
    commands::{click, toggle, Event},
    state::{Action, View},
};
use crate::i18n::{common, engines as tr, shell};
use crate::ui::widgets::control::{refresh_button, ControlExt};
use crate::ui::{
    components::{card, hint, horizontal_rule},
    palette, tokens, Confirm, ProxyFilterApp,
};
use availability::{readiness_label, FADED};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    theme::ActiveTheme,
    v_flex, Disableable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{EngineMode, ImplementationStage};
use proxyfilter_engine::{
    assess_engine, probe_host, EngineDescriptor, EngineStatus, ReadinessLevel,
};
pub(in crate::ui) use state::Review;
pub(in crate::ui) use tun_modal::TunModalState;

pub(in crate::ui) use availability::Fix;
pub(in crate::ui) use commands::{check_rebind, quick_action};
pub(in crate::ui) use dependencies::{dialog_text, InstallRequest};

pub(in crate::ui) fn offered_here(mode: EngineMode) -> bool {
    platform::offered(mode, platform::HostOs::current())
}

fn host_compat_strip(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    let theme = cx.theme().clone();
    let env = &app.host_env;
    // Plain facts in one line; only what is missing is coloured.
    let privilege = if env.is_elevated {
        (tr::host_elevated_yes().to_owned(), false)
    } else {
        (tr::host_elevated_no().to_owned(), true)
    };
    let mut facts = vec![
        (format!("{} · {}", env.os_version, env.arch), false),
        privilege,
    ];
    if crate::core::os_is("windows") {
        for (name, present) in [
            ("wintun.dll", env.has_wintun()),
            ("WinDivert", env.has_windivert()),
        ] {
            facts.push(if present {
                (tr::host_driver_ready(name), false)
            } else {
                (tr::host_driver_missing(name), true)
            });
        }
    }
    let facts = h_flex()
        .flex_wrap()
        .gap_x_3()
        .gap_y_0p5()
        .text_size(tokens::CAPTION)
        .children(facts.into_iter().map(|(text, warn)| {
            div()
                .whitespace_nowrap()
                .text_color(if warn {
                    theme.warning
                } else {
                    theme.muted_foreground
                })
                .child(text)
        }));

    let missing_drivers = crate::core::os_is("windows")
        && (!env.has_wintun() || (env.arch != "aarch64" && !env.has_windivert()));
    let mut actions = h_flex().items_center().gap_1p5().flex_wrap();
    if crate::core::os_is("windows") && !env.is_elevated {
        actions = actions.child(
            Button::new("request-elevation-btn")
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
                .icon(AssetIcon::Download)
                .text_label(if app.drivers_downloading {
                    tr::console_progress()
                } else {
                    tr::drivers_download_btn()
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm = Some(if this.drivers_downloading {
                        Confirm::InstallConsole
                    } else {
                        Confirm::InstallDrivers
                    });
                    cx.notify();
                })),
        );
    }
    actions = actions.children(dependencies::button(app, cx));
    actions = actions.child(refresh_button(
        "refresh-host-compat-spin",
        Button::new("refresh-host-compat")
            .icon(AssetIcon::RefreshCw)
            .text_label(tr::host_compat_refresh()),
        cx.listener(|this, _, _, cx| {
            this.host_env = probe_host(Some(&this.core.data_dir));
            this.elevated = this.host_env.is_elevated;
            cx.notify();
        }),
        AssetIcon::RefreshCw,
        false,
        cx,
    ));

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
                    // Below this the buttons move under the facts.
                    .min_w(px(260.))
                    .flex_1()
                    .child(
                        div()
                            .text_size(tokens::CAPTION)
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child(tr::host_compat_title()),
                    )
                    .child(facts),
            )
            .child(actions),
    )
}

/// Every control observes one committed selection and the current live status.
pub(crate) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let (frame, mode, address, auto_start) = {
        let cfg = app.core.config.read();
        (
            app.frame(),
            cfg.active_engine,
            cfg.mixed_listen_addr.clone(),
            cfg.auto_start_listener,
        )
    };
    let view = View {
        frame,
        mode,
        status: app.core.engine_status(),
    };
    v_flex()
        .gap_2p5()
        .child(host_compat_strip(app, cx))
        // A profile left on the loopback listener has no mode card here: its
        // port is managed on the Proxy ports page.
        .when(mode != EngineMode::MixedInbound, |page| {
            page.child(listener::render(app, view, &address, auto_start, cx))
        })
        .when(mode == EngineMode::MixedInbound, |page| {
            page.child(capture_off(cx))
        })
        .when(mode == EngineMode::Tun, |page| {
            page.child(ipv6_control(app, view, cx))
        })
        .child(layers(app, view, cx))
        .child(matrix::render(app, view, cx))
}

/// Every mode switched off: say so, and where the local port is started.
fn capture_off(cx: &Context<ProxyFilterApp>) -> Div {
    card(cx).child(
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .child(hint(tr::capture_off(), cx).flex_1().min_w_0())
            .child(
                Button::new("capture-off-ports")
                    .icon(AssetIcon::EthernetPort)
                    .text_label(crate::i18n::shell::ports())
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.navigate(crate::ui::NavTab::Ports);
                        cx.notify();
                    })),
            ),
    )
}

pub(in crate::ui) fn legacy_port(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let cfg = app.core.config.read();
    let view = View {
        mode: cfg.active_engine,
        frame: app.frame(),
        status: app.core.engine_status(),
    };
    listener::render(
        app,
        view,
        &cfg.mixed_listen_addr,
        cfg.auto_start_listener,
        cx,
    )
}

pub(super) fn parse_tun_mtu(raw: &str, ipv6: bool) -> Result<u16, &'static str> {
    use proxyfilter_core::tun_tuning::{TUN_MTU_IPV6_MIN, TUN_MTU_MAX, TUN_MTU_MIN};
    let mtu = raw
        .trim()
        .parse::<u16>()
        .ok()
        .filter(|&v| (TUN_MTU_MIN..=TUN_MTU_MAX).contains(&v))
        .ok_or_else(tr::tun_invalid_mtu)?;
    if ipv6 && mtu < TUN_MTU_IPV6_MIN {
        return Err(tr::tun_invalid_ipv6_mtu());
    }
    Ok(mtu)
}

fn ipv6_control(app: &ProxyFilterApp, view: View, cx: &Context<ProxyFilterApp>) -> Div {
    use crate::i18n::{shell as text, tun_modal as modal_tr};
    let stopped = view.status == EngineStatus::Stopped;
    let (enabled, saved_name, saved_mtu, profile, peak_bytes) = {
        let cfg = app.core.config.read();
        let buf = &cfg.advanced_protection.tun_buffer;
        let flows = cfg
            .advanced_protection
            .max_concurrent_flows
            .min(proxyfilter_core::protection::TUN_FLOW_CAP);
        (
            cfg.tun_ipv6,
            cfg.tun_name.clone(),
            cfg.tun_mtu,
            buf.profile,
            buf.estimate_peak_ring_bytes(flows),
        )
    };
    let peak_mib = format!("{:.0} MiB", peak_bytes as f64 / (1024.0 * 1024.0));
    let summary = modal_tr::summary_line(
        saved_name,
        saved_mtu,
        tun_modal::profile_label(profile),
        peak_mib,
    );
    card(cx)
        .gap_2()
        .child(crate::ui::components::setting_icon_row(
            AssetIcon::Network,
            text::ipv6_capture(),
            text::ipv6_note(),
            Switch::new("capture-ipv6")
                .checked(enabled)
                .accessibility_label(text::ipv6_capture())
                .disabled(!stopped)
                .on_change(cx.listener(move |app, value: &bool, window, cx| {
                    if app.allows(view.frame) && app.core.engine_status() == EngineStatus::Stopped {
                        let selected = *value;
                        app.change_config(
                            tr::saved(),
                            window,
                            cx,
                            move |cfg| cfg.tun_ipv6 = selected,
                            |_, _, _| {},
                        );
                    }
                })),
            cx,
        ))
        .child(horizontal_rule(cx))
        .child(
            h_flex()
                .when(app.compact, |row| row.flex_wrap())
                .items_center()
                .justify_between()
                .gap_2()
                .child(hint(summary, cx).flex_1().min_w_0())
                .child(
                    Button::new("open-tun-modal")
                        .icon(AssetIcon::SlidersHorizontal)
                        .text_label(modal_tr::open_btn())
                        .on_click(cx.listener(|app, _, window, cx| {
                            let modal = TunModalState::from_app(app, window, cx);
                            if app.core.engine_status() == EngineStatus::Stopped {
                                modal
                                    .tun_name
                                    .entity()
                                    .read(cx)
                                    .focus_handle(cx)
                                    .focus(window, cx);
                            }
                            app.tun_modal = Some(modal);
                            cx.notify();
                        })),
                ),
        )
}

/// Whether a mode's switch is on, and whether the user can flip it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LayerSwitch {
    /// A mode that runs on its own. Turning it off leaves only the local port.
    Exclusive { mode: EngineMode, on: bool },
    /// Runs beside the selected engine instead of replacing it.
    Stacked { mode: EngineMode, on: bool },
    /// Not implemented yet: off, and cannot be turned on.
    Reserved,
}

fn layer_switch(
    mode: EngineMode,
    stage: ImplementationStage,
    view: View,
    stack: &[EngineMode],
) -> LayerSwitch {
    if !stage.runnable() {
        return LayerSwitch::Reserved;
    }
    // The Mixed port has no row here; chosen on its own it replaces the engine.
    if mode == EngineMode::WfpFirewall && view.mode != mode && view.mode.can_stack(mode) {
        return LayerSwitch::Stacked {
            mode,
            on: stack.contains(&mode),
        };
    }
    LayerSwitch::Exclusive {
        mode,
        on: view.mode == mode,
    }
}

/// The modes both lists on this page show, shallowest first. A profile
/// imported from another system keeps its own mode visible.
fn listed(app: &ProxyFilterApp, view: View) -> Vec<&EngineDescriptor> {
    let os = platform::HostOs::current();
    let mut ordered: Vec<_> = app
        .descriptors
        .iter()
        .filter(|desc| {
            desc.mode != EngineMode::MixedInbound
                && (platform::offered(desc.mode, os) || desc.mode == view.mode)
        })
        .collect();
    ordered.sort_by_key(|desc| platform::display_rank(desc.mode));
    ordered
}

/// What is true of a mode right now, as one line of words: whether it runs,
/// whether it is stacked or recommended, and why it can or cannot start.
fn row_state(
    app: &ProxyFilterApp,
    view: View,
    desc: &EngineDescriptor,
    switch: LayerSwitch,
    blocked: Option<String>,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    let title = descriptor::title(desc.mode);
    let word = |text: SharedString, color: Hsla| div().text_color(color).child(text);
    let mut line = h_flex()
        .w_full()
        .flex_wrap()
        .items_center()
        .gap_x_3()
        .gap_y_0p5()
        .text_size(tokens::CAPTION);
    // Runtime status belongs only to the selected mode. Readiness answers a
    // different question.
    if desc.mode == view.mode {
        let (label, color) = match view.status {
            EngineStatus::Running => (shell::running(), theme.success),
            EngineStatus::Degraded => (shell::degraded(), theme.danger),
            EngineStatus::StubReady => (tr::reserved_layer(), theme.warning),
            EngineStatus::Stopped => (tr::engine_not_running(), theme.muted_foreground),
        };
        line = line.child(
            h_flex()
                .id(("engine-runtime", desc.mode as usize))
                .items_center()
                .gap_1()
                .role(Role::Status)
                .aria_label(format!("{title} · {label}"))
                .child(
                    div()
                        .w(px(6.))
                        .h(px(6.))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(color),
                )
                .child(word(label.into(), theme.foreground)),
        );
    }
    if matches!(switch, LayerSwitch::Stacked { on: true, .. }) {
        line = line.child(word(tr::stacked_badge().into(), theme.success));
    }
    if platform::recommended(desc.mode) && blocked.is_none() {
        line = line.child(word(tr::recommended_badge().into(), theme.success));
    }
    let (label, color) = match blocked {
        Some(reason) => (reason, theme.warning),
        None => {
            let readiness = assess_engine(desc.mode, &app.host_env);
            // Needing administrator is ordinary; the app asks when switched on.
            let color = match readiness.level {
                ReadinessLevel::Ready | ReadinessLevel::NeedsElevation => theme.muted_foreground,
                _ => theme.warning,
            };
            (readiness_label(&readiness), color)
        }
    };
    line.child(
        div()
            .id(("engine-readiness", desc.mode as usize))
            .role(Role::Status)
            .aria_label(format!("{title} · {label}"))
            .flex_shrink_0()
            .whitespace_nowrap()
            .text_color(color)
            .child(label),
    )
}

/// The switches only: what each mode does is explained in the guide below,
/// under the same icons.
fn layers(app: &ProxyFilterApp, view: View, cx: &mut Context<ProxyFilterApp>) -> Div {
    let theme = cx.theme().clone();
    let stack = app.core.config.read().stacked_engines.clone();
    let rows = listed(app, view).into_iter().enumerate().map(|(i, desc)| {
        let switch = layer_switch(desc.mode, desc.stage, view, &stack);
        let on = matches!(
            switch,
            LayerSwitch::Exclusive { on: true, .. } | LayerSwitch::Stacked { on: true, .. }
        );
        let blocked = availability::blocker(desc, &app.host_env);
        let fix = availability::fix(desc, &app.host_env)
            .map(|fix| availability::install_button(("layer-fix", i), fix, app, cx));
        // A blocked mode that is still on keeps its switch in full colour.
        let dim = blocked.is_some();
        let title = descriptor::title(desc.mode);
        let control = Switch::new(("layer", i))
            .accessibility_label(title)
            .checked(on)
            .map(|s| match switch {
                LayerSwitch::Exclusive { mode, .. } => {
                    s.on_change(toggle(view, Action::Switch(mode), Action::Mixed, cx))
                }
                LayerSwitch::Stacked { mode, .. } => s.tooltip(tr::stacked_hint()).on_change(
                    cx.listener(move |app, on: &bool, window, cx| {
                        if app.allows(view.frame) {
                            app.set_stacked(mode, *on, window, cx);
                        }
                    }),
                ),
                LayerSwitch::Reserved => s.disabled(true).tooltip(tr::reserved_layer()),
            })
            // Switching one off stays possible whatever it is missing.
            .when(!on && dim && switch != LayerSwitch::Reserved, |s| {
                s.disabled(true).tooltip(tr::mode_not_ready())
            });
        h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap_2p5()
            .px_3()
            .py_2()
            .when(i > 0, |r| r.border_t_1().border_color(theme.border))
            .when(dim, |r| r.bg(availability::shade(cx)))
            .child(
                div()
                    .w(px(3.))
                    .h(px(32.))
                    .rounded_full()
                    .flex_shrink_0()
                    .when(on, |rail| rail.bg(theme.primary)),
            )
            .child(availability::icon_tile(desc.mode, on, dim, cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        div()
                            .text_size(tokens::TABLE_TEXT)
                            .font_semibold()
                            .text_color(theme.foreground)
                            .opacity(if dim { FADED } else { 1. })
                            .child(title),
                    )
                    .child(row_state(app, view, desc, switch, blocked, cx)),
            )
            .children(fix)
            .child(
                div()
                    .flex_shrink_0()
                    .opacity(if dim && !on { FADED } else { 1. })
                    .child(control),
            )
    });
    v_flex()
        .relative()
        .overflow_hidden()
        .min_w_0()
        .w_full()
        .rounded(tokens::CARD_RADIUS)
        .bg(theme.secondary)
        .border_1()
        .border_color(theme.border)
        .gap_0()
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(1.))
                .bg(palette::card_top_sheen(cx)),
        )
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                // Grows when the title wraps in a narrow window.
                .min_h(tokens::TABLE_HEADER_H)
                .py_1()
                .items_center()
                .gap_2()
                .px_3()
                .bg(theme.muted.opacity(0.32))
                .border_b_1()
                .border_color(theme.border)
                .text_size(tokens::CAPTION)
                .font_semibold()
                .text_color(theme.muted_foreground)
                .child(div().w(px(3.)).flex_shrink_0())
                .child(div().flex_1().min_w_0().child(prose(tr::layers_title()))),
        )
        .children(rows)
}

pub(super) fn review_warning(review: &Review) -> Option<String> {
    review.action.warning()
}

pub(super) fn cancel_listener(
    cx: &Context<ProxyFilterApp>,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    let weak = cx.weak_entity();
    move |_, _, cx| {
        let _ = weak.update(cx, |app, cx| {
            cancel(app);
            cx.notify();
        });
    }
}

/// Give up a reviewed engine change.
pub(in crate::ui) fn cancel(app: &mut ProxyFilterApp) {
    app.gate.invalidate();
    app.confirm = None;
    app.message(tr::cancelled());
}

pub(super) fn confirm_modal_actions(
    review: &Review,
    cx: &Context<ProxyFilterApp>,
) -> (&'static str, bool, Div) {
    let view = review.source;
    let (title, danger) = match &review.action {
        Action::Stop => (tr::stop(), true),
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

    fn view(mode: EngineMode) -> View {
        View {
            frame: Gate::default().frame(1),
            mode,
            status: EngineStatus::Running,
        }
    }

    #[test]
    fn every_mode_can_be_switched_off() {
        let tun = EngineMode::Tun;
        let mixed = EngineMode::MixedInbound;
        let sw = |mode, stage, v| layer_switch(mode, stage, v, &[]);
        // The default mode switches off like any other: the local port is left.
        assert_eq!(
            sw(tun, Real, view(tun)),
            LayerSwitch::Exclusive {
                mode: tun,
                on: true
            }
        );
        assert_eq!(
            sw(tun, Real, view(mixed)),
            LayerSwitch::Exclusive {
                mode: tun,
                on: false
            }
        );
        // A mode that is not implemented never offers a working switch.
        for mode in [tun, EngineMode::WinDivert] {
            assert_eq!(
                sw(mode, PreRegisteredStub, view(tun)),
                LayerSwitch::Reserved
            );
        }
        // An experimental engine can be switched on like a real one.
        assert_eq!(
            sw(EngineMode::PfRedirect, Experimental, view(tun)),
            LayerSwitch::Exclusive {
                mode: EngineMode::PfRedirect,
                on: false
            }
        );
    }

    #[test]
    fn a_mode_that_stacks_is_switched_beside_the_selected_one() {
        let (tun, wfp) = (EngineMode::Tun, EngineMode::WfpFirewall);
        assert_eq!(
            layer_switch(wfp, Real, view(tun), &[wfp]),
            LayerSwitch::Stacked {
                mode: wfp,
                on: true
            }
        );
        // Alone, it is a mode of its own.
        assert_eq!(
            layer_switch(wfp, Real, view(wfp), &[wfp]),
            LayerSwitch::Exclusive {
                mode: wfp,
                on: true
            }
        );
        // Two capture engines never stack.
        assert!(matches!(
            layer_switch(EngineMode::WinDivert, Real, view(tun), &[]),
            LayerSwitch::Exclusive { .. }
        ));
    }

    #[test]
    fn tun_mtu_validation_matches_core_bounds() {
        assert_eq!(super::parse_tun_mtu("1500", false), Ok(1500));
        assert_eq!(super::parse_tun_mtu("576", false), Ok(576));
        assert!(super::parse_tun_mtu("575", false).is_err());
        assert!(super::parse_tun_mtu("abc", false).is_err());
        assert!(super::parse_tun_mtu("1279", true).is_err());
        assert_eq!(super::parse_tun_mtu("1280", true), Ok(1280));
    }
}
