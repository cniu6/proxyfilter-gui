//! The engine page: host compatibility strip, the current mode card (with the
//! loopback port, exit IP check and opt-in system proxy only for modes that
//! open a port), the modes this system offers with live readiness badges and
//! switches, and a guide to which mode to use here.
mod commands;
mod descriptor;
mod independent;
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
use crate::i18n::{common, engines as tr, shell};
use crate::ui::widgets::control::{self, refresh_button, ControlExt};
use crate::ui::{
    components::{card, hint, horizontal_rule},
    palette, tokens,
    widgets::pill::semantic_badge,
    ProxyFilterApp,
};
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
use proxyfilter_core::{EngineMode, ImplementationStage, DEFAULT_ENGINE};
use proxyfilter_engine::{assess_engine, probe_host, EngineStatus, ReadinessLevel};
pub(in crate::ui) use state::Review;

pub(in crate::ui) use commands::quick_action;

pub(in crate::ui) fn offered_here(mode: EngineMode) -> bool {
    platform::offered(mode, platform::HostOs::current())
}

fn readiness_badge(readiness: &proxyfilter_engine::EngineReadiness, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let (label, color) = match readiness.level {
        ReadinessLevel::Ready => (tr::ready_ready().to_owned(), theme.success),
        ReadinessLevel::NeedsElevation => (tr::ready_admin().to_owned(), theme.warning),
        ReadinessLevel::MissingDriver => (tr::ready_driver().to_owned(), theme.warning),
        ReadinessLevel::MissingComponent => (
            readiness
                .search_hint
                .as_deref()
                .map(tr::host_driver_missing)
                .unwrap_or_else(|| tr::unavailable().to_owned()),
            theme.warning,
        ),
        ReadinessLevel::BlockedByPolicy => (tr::ready_policy().to_owned(), theme.danger),
        ReadinessLevel::UnsupportedOs => {
            (tr::ready_unsupported().to_owned(), theme.muted_foreground)
        }
    };
    let description = format!("{} · {label}", descriptor::title(readiness.mode));
    semantic_badge(label, color, cx)
        .id(("engine-readiness", readiness.mode as usize))
        .role(Role::Status)
        .aria_label(description)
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
        let wintun = if env.has_wintun() {
            semantic_badge(tr::host_driver_ready("wintun.dll"), theme.success, cx)
        } else {
            semantic_badge(
                tr::host_driver_missing("wintun.dll"),
                theme.muted_foreground,
                cx,
            )
        };
        let divert = if env.has_windivert() {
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

    let missing_drivers =
        cfg!(windows) && (!env.has_wintun() || (env.arch != "aarch64" && !env.has_windivert()));
    let mut actions = h_flex().items_center().gap_1p5().flex_wrap();
    if cfg!(windows) && !env.is_elevated {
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
        .map(|page| {
            if mode == EngineMode::MixedInbound {
                page.child(
                    card(cx)
                        .child(hint(crate::i18n::shell::legacy_capture(), cx))
                        .child(
                            Button::new("manage-legacy-port")
                                .text_label(crate::i18n::shell::ports())
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.navigate(crate::ui::NavTab::Ports);
                                    cx.notify();
                                })),
                        ),
                )
            } else {
                page.child(listener::render(app, view, &address, auto_start, cx))
            }
        })
        .when(mode == EngineMode::Tun, |page| {
            page.child(ipv6_control(app, view, cx))
        })
        .when(mode == EngineMode::DirectNic, |page| {
            page.child(independent::render(app, view, cx))
        })
        .child(layers(app, view, cx))
        .child(matrix::render(app, cx))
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

fn parse_tun_mtu(raw: &str, ipv6: bool) -> Result<u16, &'static str> {
    let mtu = raw
        .trim()
        .parse::<u16>()
        .ok()
        .filter(|&v| v >= 576)
        .ok_or_else(tr::tun_invalid_mtu)?;
    if ipv6 && mtu < 1280 {
        return Err(tr::tun_invalid_ipv6_mtu());
    }
    Ok(mtu)
}

fn ipv6_control(app: &ProxyFilterApp, view: View, cx: &Context<ProxyFilterApp>) -> Div {
    use crate::i18n::shell as text;
    let stopped = view.status == EngineStatus::Stopped;
    let (enabled, saved_name, saved_mtu) = {
        let cfg = app.core.config.read();
        (cfg.tun_ipv6, cfg.tun_name.clone(), cfg.tun_mtu)
    };
    let name_text = app.tun_name_input.text(cx);
    let mtu_text = app.tun_mtu_input.text(cx);
    let name_dirty = name_text != saved_name;
    let saved_mtu_str = saved_mtu.to_string();
    let mtu_dirty = mtu_text != saved_mtu_str;
    let reset_name = saved_name.clone();
    let reset_mtu = saved_mtu_str.clone();
    let theme = cx.theme();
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
                .gap_2()
                .child(
                    div()
                        .w(px(140.))
                        .flex_shrink_0()
                        .text_size(tokens::BODY)
                        .font_medium()
                        .text_color(theme.foreground)
                        .child(tr::tun_name_label()),
                )
                .child(div().flex_1().min_w(px(180.)).child(control::input(
                    &app.tun_name_input.entity(),
                    tr::tun_name_placeholder(),
                )))
                .when(name_dirty && stopped, |row| {
                    row.child(
                        Button::new("revert-tun-name")
                            .ghost()
                            .text_label(tr::discard())
                            .on_click(cx.listener(move |app, _, window, cx| {
                                app.tun_name_input.set_text(reset_name.clone(), window, cx);
                                cx.notify();
                            })),
                    )
                })
                .child(
                    Button::new("save-tun-name")
                        .text_label(tr::save())
                        .disabled(!stopped || !name_dirty)
                        .on_click(cx.listener(move |app, _, window, cx| {
                            if !app.allows(view.frame)
                                || app.core.engine_status() != EngineStatus::Stopped
                            {
                                return;
                            }
                            let next = app.tun_name_input.text(cx);
                            if next.trim().is_empty() || next.chars().any(char::is_control) {
                                app.message(tr::tun_invalid_name());
                                cx.notify();
                                return;
                            }
                            app.change_config(
                                tr::saved(),
                                window,
                                cx,
                                move |cfg| cfg.tun_name = next.clone(),
                                |_, _, _| {},
                            );
                        })),
                ),
        )
        .child(
            h_flex()
                .when(app.compact, |row| row.flex_wrap())
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(140.))
                        .flex_shrink_0()
                        .text_size(tokens::BODY)
                        .font_medium()
                        .text_color(theme.foreground)
                        .child(tr::tun_mtu_label()),
                )
                .child(div().flex_1().min_w(px(120.)).child(control::input(
                    &app.tun_mtu_input.entity(),
                    tr::tun_mtu_placeholder(),
                )))
                .when(mtu_dirty && stopped, |row| {
                    row.child(
                        Button::new("revert-tun-mtu")
                            .ghost()
                            .text_label(tr::discard())
                            .on_click(cx.listener(move |app, _, window, cx| {
                                app.tun_mtu_input.set_text(reset_mtu.clone(), window, cx);
                                cx.notify();
                            })),
                    )
                })
                .child(
                    Button::new("save-tun-mtu")
                        .text_label(tr::save())
                        .disabled(!stopped || !mtu_dirty)
                        .on_click(cx.listener(move |app, _, window, cx| {
                            if !app.allows(view.frame)
                                || app.core.engine_status() != EngineStatus::Stopped
                            {
                                return;
                            }
                            let ipv6 = app.core.config.read().tun_ipv6;
                            let mtu = match parse_tun_mtu(&app.tun_mtu_input.text(cx), ipv6) {
                                Ok(v) => v,
                                Err(msg) => {
                                    app.message(msg);
                                    cx.notify();
                                    return;
                                }
                            };
                            app.change_config(
                                tr::saved(),
                                window,
                                cx,
                                move |cfg| cfg.tun_mtu = mtu,
                                |_, _, _| {},
                            );
                        })),
                ),
        )
}

/// Whether a mode's switch is on, and whether the user can flip it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LayerSwitch {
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
        .any(|d| d.mode == DEFAULT_ENGINE && d.stage.runnable());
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
    if !stage.runnable() {
        return LayerSwitch::Reserved;
    }
    if mode == fallback && view.mode == mode {
        LayerSwitch::Default
    } else {
        LayerSwitch::Exclusive {
            mode,
            on: view.mode == mode,
        }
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
        .filter(|desc| {
            desc.mode != EngineMode::MixedInbound
                && (platform::offered(desc.mode, os) || desc.mode == view.mode)
        })
        .collect();
    ordered.sort_by_key(|desc| platform::display_rank(desc.mode));
    let theme = cx.theme().clone();
    let rows = ordered.into_iter().enumerate().map(|(i, desc)| {
        let switch = layer_switch(desc.mode, desc.stage, view, back);
        let readiness = assess_engine(desc.mode, &app.host_env);
        let on = matches!(
            switch,
            LayerSwitch::Default | LayerSwitch::Exclusive { on: true, .. }
        );
        let implemented = desc.stage.runnable();
        let title = descriptor::title(desc.mode);
        let control = Switch::new(("layer", i))
            .accessibility_label(title)
            .checked(on)
            .map(|s| match switch {
                LayerSwitch::Default => s.disabled(true).tooltip(tr::default_layer()),
                LayerSwitch::Exclusive { mode, .. } => {
                    s.on_change(toggle(view, switch_action(mode), switch_action(back), cx))
                }
                LayerSwitch::Reserved => s.disabled(true).tooltip(tr::reserved_layer()),
            });
        // Only the opt-in port mode advertises its port. "No port" is the
        // default for every mode here and adds no decision-relevant info.
        let port_badge = platform::opens_port(desc.mode)
            .then(|| semantic_badge(tr::port_badge(), theme.warning, cx));
        h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap_2p5()
            .px_3()
            .py_2()
            .when(i > 0, |r| r.border_t_1().border_color(theme.border))
            .when(i % 2 == 1, |r| r.bg(theme.muted.opacity(0.24)))
            .child(
                div()
                    .w(px(3.))
                    .h_full()
                    .rounded_full()
                    .flex_shrink_0()
                    .when(on, |rail| rail.bg(theme.primary)),
            )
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
                            .when_some(port_badge, |r, badge| r.child(badge))
                            // Runtime status belongs only to the selected mode.
                            // Readiness below answers a different question.
                            .when(desc.mode == view.mode, |r| {
                                let (label, color) = match view.status {
                                    EngineStatus::Running => (shell::running(), theme.success),
                                    EngineStatus::Degraded => (shell::degraded(), theme.danger),
                                    EngineStatus::StubReady => {
                                        (tr::reserved_layer(), theme.warning)
                                    }
                                    EngineStatus::Stopped => {
                                        (tr::engine_not_running(), theme.muted_foreground)
                                    }
                                };
                                r.child(
                                    h_flex()
                                        .id(("engine-runtime", desc.mode as usize))
                                        .gap_1()
                                        .role(Role::Status)
                                        .aria_label(format!("{} · {label}", title))
                                        .child(
                                            div()
                                                .w(px(6.))
                                                .h(px(6.))
                                                .flex_shrink_0()
                                                .rounded_full()
                                                .bg(color),
                                        )
                                        .child(semantic_badge(label, color, cx)),
                                )
                            })
                            .child(readiness_badge(&readiness, cx)),
                    )
                    .child(hint(descriptor::description(desc), cx))
                    .child(hint(platform::usage(desc.mode), cx).text_color(theme.foreground)),
            )
            .child(div().flex_shrink_0().child(control))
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
                .h(tokens::TABLE_HEADER_H)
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
                .child(div().flex_1().min_w_0().child(tr::layers_title())),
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
    fn tun_is_the_default_and_local_port_switches_exclusively() {
        let tun = EngineMode::Tun;
        let mixed = EngineMode::MixedInbound;
        let sw = |mode, stage, v| layer_switch(mode, stage, v, tun);
        // The default mode cannot be switched off: there is nothing to return to.
        assert_eq!(sw(tun, Real, view(tun)), LayerSwitch::Default);
        // The local port is off by default and switches on like any other mode.
        assert_eq!(
            sw(mixed, Real, view(tun)),
            LayerSwitch::Exclusive {
                mode: mixed,
                on: false
            }
        );
        assert_eq!(
            sw(mixed, Real, view(mixed)),
            LayerSwitch::Exclusive {
                mode: mixed,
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
        // Where TUN is not built, the local port is the fallback and stays on.
        assert_eq!(
            layer_switch(mixed, Real, view(mixed), mixed),
            LayerSwitch::Default
        );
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
