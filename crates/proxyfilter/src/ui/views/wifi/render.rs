//! Wi-Fi 页面布局。只从缓存快照/状态绘制，不做阻塞 OS 调用、不直接写盘。
//! 命令经按钮回调提交到控制器，由后台线程执行；失败如实显示，不冒充成功。

use super::{rows, SaveNotice};
use crate::core::net_check::parse_host_port;
use crate::core::wifi::{ConnectivityState, WifiStatus};
use crate::i18n::wifi as tr;
use crate::ui::components::{card, hint, horizontal_rule, section_header, setting_switch_row};
use crate::ui::tokens::{BODY, ROW_RADIUS};
use crate::ui::widgets::control::{refresh_button, ControlExt};
use crate::ui::widgets::segmented::segmented_wrap;
use crate::ui::ProxyFilterApp;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{h_flex, theme::ActiveTheme, v_flex, Disableable, IconName, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_engine::wifi::{ActionOutcome, UnavailableReason};

/// 稳定原因码到本地文案。错误不含原始系统文本、命令输出或网络名。
pub(in crate::ui) fn reason_text(reason: UnavailableReason) -> &'static str {
    match reason {
        UnavailableReason::UnsupportedPlatform => tr::reason_unsupported_platform(),
        UnavailableReason::NoAdapter => tr::reason_no_adapter(),
        UnavailableReason::AdapterDisabled => tr::reason_adapter_disabled(),
        UnavailableReason::AdapterNotReady => tr::reason_adapter_not_ready(),
        UnavailableReason::ToolMissing => tr::reason_tool_missing(),
        UnavailableReason::Timeout => tr::reason_timeout(),
        UnavailableReason::AccessDenied => tr::reason_access_denied(),
        UnavailableReason::PermissionDenied => tr::reason_permission_denied(),
        UnavailableReason::ServiceNotActive => tr::reason_service_not_active(),
        UnavailableReason::ProfileMissing => tr::reason_profile_missing(),
        UnavailableReason::ConnectFailed => tr::reason_connect_failed(),
        UnavailableReason::InvalidOutput => tr::reason_invalid_output(),
    }
}

/// 对可自行处理的原因给出明确的操作建议；其余原因不显示，避免误导。
pub(super) fn action_hint(reason: UnavailableReason) -> Option<&'static str> {
    match reason {
        UnavailableReason::PermissionDenied => {
            if crate::core::os_is("linux") {
                Some(tr::permission_hint_linux())
            } else {
                crate::system::location_blocker()
                    .and_then(location_blocker_text)
                    .or_else(|| Some(tr::permission_hint()))
            }
        }
        UnavailableReason::AccessDenied if crate::core::os_is("macos") => Some(tr::access_hint()),
        UnavailableReason::ServiceNotActive => {
            if crate::core::os_is("linux") {
                Some(tr::service_hint_linux())
            } else {
                Some(tr::service_hint())
            }
        }
        _ => None,
    }
}

/// 只在系统确有对应设置页的原因上提供一键跳转：Windows 的位置隐私设置，
/// 以及 macOS 的定位服务。其余平台和原因不显示，避免指向不存在的页面。
pub(super) fn offers_privacy_settings(reason: UnavailableReason) -> bool {
    match reason {
        UnavailableReason::PermissionDenied => crate::core::os_is("windows"),
        UnavailableReason::AccessDenied => crate::core::os_is("macos"),
        _ => false,
    }
}

pub(super) fn privacy_button(id: impl Into<ElementId>, cx: &Context<ProxyFilterApp>) -> Button {
    Button::new(id)
        .icon(IconName::Settings)
        .text_label(tr::open_privacy_settings())
        .on_click(cx.listener(|app, _, _, cx| {
            if crate::system::open_location_privacy().is_err() {
                app.message(tr::privacy_settings_failed());
            }
            cx.notify();
        }))
}

pub(super) fn location_blocker_text(
    outcome: crate::system::LocationAccessOutcome,
) -> Option<&'static str> {
    use crate::system::LocationAccessOutcome;
    match outcome {
        LocationAccessOutcome::SystemLocationOff => Some(tr::location_blocker_system()),
        LocationAccessOutcome::AppLocationOff => Some(tr::location_blocker_app()),
        LocationAccessOutcome::DesktopAppLocationOff => Some(tr::location_blocker_desktop()),
        _ => None,
    }
}

/// Compact wrapped action bar for location access: never stretches buttons to
/// 100% card width as a direct `v_flex()` child.
pub(super) fn location_actions(id_prefix: impl Into<String>, cx: &Context<ProxyFilterApp>) -> Div {
    let prefix = id_prefix.into();
    let request = Button::new(format!("{prefix}-request"))
        .primary()
        .icon(gpui_kit::assets::IconName::ShieldCheck)
        .text_label(tr::request_location_access())
        .on_click(cx.listener(|_, _, _, cx| {
            #[cfg(target_arch = "wasm32")]
            cx.spawn(async move |weak, cx| {
                let outcome = crate::system::request_location_access_async().await;
                let _ = weak.update(cx, |app, cx| {
                    use crate::system::LocationAccessOutcome;
                    match outcome {
                        LocationAccessOutcome::Granted => {
                            app.message(tr::location_access_granted());
                            if let Some(c) = app.wifi.controller_ref() {
                                c.refresh();
                            }
                        }
                        LocationAccessOutcome::Prompted => {
                            app.message(tr::location_access_prompted());
                            if let Some(c) = app.wifi.controller_ref() {
                                c.refresh();
                            }
                        }
                        LocationAccessOutcome::SystemLocationOff => {
                            app.message(tr::location_blocker_system());
                        }
                        LocationAccessOutcome::AppLocationOff => {
                            app.message(tr::location_blocker_app());
                        }
                        LocationAccessOutcome::DesktopAppLocationOff => {
                            app.message(tr::location_blocker_desktop());
                        }
                        LocationAccessOutcome::DeniedOpenSettings => {
                            app.message(tr::location_access_denied_settings());
                        }
                        LocationAccessOutcome::Unsupported => {
                            app.message(tr::location_access_unsupported());
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
            #[cfg(not(target_arch = "wasm32"))]
            {
                let job = cx
                    .background_executor()
                    .spawn(async { crate::system::request_location_access() });
                cx.spawn(async move |weak, cx| {
                    let outcome = job.await;
                    let _ = weak.update(cx, |app, cx| {
                        use crate::system::LocationAccessOutcome;
                        match outcome {
                            LocationAccessOutcome::Granted => {
                                app.message(tr::location_access_granted());
                                if let Some(c) = app.wifi.controller_ref() {
                                    c.refresh();
                                }
                            }
                            LocationAccessOutcome::Prompted => {
                                app.message(tr::location_access_prompted());
                                if let Some(c) = app.wifi.controller_ref() {
                                    c.refresh();
                                }
                            }
                            LocationAccessOutcome::SystemLocationOff => {
                                app.message(tr::location_blocker_system());
                            }
                            LocationAccessOutcome::AppLocationOff => {
                                app.message(tr::location_blocker_app());
                            }
                            LocationAccessOutcome::DesktopAppLocationOff => {
                                app.message(tr::location_blocker_desktop());
                            }
                            LocationAccessOutcome::DeniedOpenSettings => {
                                app.message(tr::location_access_denied_settings());
                            }
                            LocationAccessOutcome::Unsupported => {
                                app.message(tr::location_access_unsupported());
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            cx.notify();
        }));
    h_flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .pt_1()
        .child(request)
        .child(privacy_button(format!("{prefix}-settings"), cx))
}

/// 最近一次异步操作的稳定文案。只表达系统是否受理，不谎报已连接。
fn outcome_text(outcome: ActionOutcome) -> &'static str {
    match outcome {
        ActionOutcome::Accepted => tr::last_action_accepted(),
        ActionOutcome::NoOp => tr::last_action_noop(),
        ActionOutcome::Failed(_) => tr::last_action_failed(),
    }
}

/// 保存反馈文案。写盘失败时不显示「已保存」。
fn notice_text(notice: SaveNotice) -> &'static str {
    match notice {
        SaveNotice::Saved => tr::settings_saved(),
        SaveNotice::Failed => tr::settings_save_failed(),
    }
}

/// 构造整页。控制器尚未在后台加载完成时显示等待态，不查询、不写盘。
pub(in crate::ui) fn page(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let theme = cx.theme().clone();
    let Some(controller) = app.wifi.controller_ref() else {
        return v_flex().gap_2p5().child(
            card(cx)
                .child(section_header(tr::title(), tr::subtitle(), None, cx))
                .child(hint(tr::waiting_first_poll(), cx)),
        );
    };

    let snapshot = controller.snapshot();
    let status = controller.status();
    let toggle = setting_switch_row(
        "wifi-enable",
        tr::enable(),
        if status.enabled {
            tr::enabled_note()
        } else {
            tr::disabled_note()
        },
        status.enabled,
        cx.listener(|app, next: &bool, _, cx| {
            let value = *next;
            app.save_wifi(cx, move |controller| controller.set_enabled(value));
        }),
        cx,
    );

    let refresh = refresh_button(
        "wifi-refresh-spin",
        Button::new("wifi-refresh")
            .icon(IconName::RefreshCw)
            .text_label(if status.pending {
                tr::refreshing()
            } else {
                tr::refresh()
            })
            .disabled(status.pending),
        cx.listener(|app, _, _, cx| {
            if let Some(c) = app.wifi.controller_ref() {
                c.refresh();
            }
            cx.notify();
        }),
        IconName::RefreshCw,
        status.pending,
        cx,
    );

    let mut settings_card = card(cx)
        .gap_2()
        .child(section_header(
            tr::title(),
            tr::subtitle(),
            Some(refresh),
            cx,
        ))
        .child(horizontal_rule(cx))
        .child(toggle)
        .child(interval_row(app, status.poll_secs, cx))
        .child(horizontal_rule(cx))
        .child(connectivity_row(app, &status, cx));
    let mut feedback = Vec::new();
    if app.wifi.saving {
        feedback.push(tr::saving());
    } else if let Some(notice) = app.wifi.notice() {
        feedback.push(notice_text(notice));
    }
    if let Some(outcome) = status.last_outcome {
        feedback.push(outcome_text(outcome));
    }
    if !feedback.is_empty() {
        settings_card = settings_card.child(hint(feedback.join(" · "), cx));
    }
    let mut body = v_flex().gap_2p5().child(settings_card);

    if let Some(reason) = status.last_error.filter(|r| Some(*r) != snapshot.reason) {
        body = body.child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap_1()
                .p_2()
                .rounded(ROW_RADIUS)
                .bg(theme.danger.opacity(0.12))
                .child(
                    div()
                        .text_size(BODY)
                        .font_semibold()
                        .text_color(theme.danger)
                        .child(tr::unavailable_title()),
                )
                .child(hint(reason_text(reason), cx))
                .when_some(action_hint(reason), |card, text| card.child(hint(text, cx)))
                .when(offers_privacy_settings(reason), |card| {
                    card.child(location_actions("wifi-privacy-error", cx))
                }),
        );
    }

    if snapshot.adapters.is_empty() && status.pending {
        return body.child(card(cx).child(hint(tr::waiting_first_poll(), cx)));
    }
    if snapshot.adapters.is_empty() {
        let reason = snapshot.reason.unwrap_or(UnavailableReason::NoAdapter);
        body = body.child(
            card(cx).child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_1()
                    .child(
                        div()
                            .text_size(BODY)
                            .font_semibold()
                            .child(tr::unavailable_title()),
                    )
                    .child(hint(reason_text(reason), cx))
                    .when_some(action_hint(reason), |card, text| card.child(hint(text, cx)))
                    .when(offers_privacy_settings(reason), |card| {
                        card.child(location_actions("wifi-privacy-empty", cx))
                    }),
            ),
        );
    } else {
        for adapter in &snapshot.adapters {
            body = body.child(rows::adapter_card(adapter, &status, controller, cx));
        }
    }
    body
}

/// 检查间隔预设（默认 30 秒）。采用上下两行布局，与连通性检测行一致，
/// 避免半屏窄窗下将自定义输入框或应用按钮裁出右侧。
fn interval_row(app: &ProxyFilterApp, poll_secs: u16, cx: &mut Context<ProxyFilterApp>) -> Div {
    let choices: [(u16, String); 4] = [
        (15, format!("15 {}", tr::seconds())),
        (30, format!("30 {}", tr::seconds())),
        (60, format!("60 {}", tr::seconds())),
        (120, format!("120 {}", tr::seconds())),
    ];
    let presets = segmented_wrap(
        "wifi-poll",
        &choices,
        poll_secs,
        |app, secs, _, cx| {
            if !app.wifi.saving {
                app.save_wifi(cx, move |controller| controller.set_poll_secs(secs));
            }
        },
        cx,
    );
    let buttons = h_flex()
        .min_w_0()
        .w_full()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(presets)
        .child(
            div()
                .w(px(104.))
                .flex_shrink_0()
                .child(crate::ui::widgets::control::input(
                    &app.wifi.interval.entity(),
                    tr::custom_interval(),
                )),
        )
        .child(
            Button::new("wifi-interval-save")
                .text_label(tr::apply_interval())
                .disabled(app.wifi.saving)
                .on_click(cx.listener(|app, _, _, cx| {
                    let Some(seconds) = app
                        .wifi
                        .interval
                        .text(cx)
                        .parse::<u16>()
                        .ok()
                        .filter(|n| (5..=900).contains(n))
                    else {
                        app.message(tr::poll_hint());
                        cx.notify();
                        return;
                    };
                    app.save_wifi(cx, move |controller| controller.set_poll_secs(seconds));
                })),
        );
    v_flex()
        .min_w_0()
        .w_full()
        .gap_2()
        .py_1()
        .child(
            v_flex()
                .min_w_0()
                .w_full()
                .gap_0p5()
                .child(div().text_size(BODY).font_medium().child(format!(
                    "{} · {} {}",
                    tr::poll_interval(),
                    poll_secs,
                    tr::seconds()
                )))
                .child(hint(tr::poll_hint(), cx)),
        )
        .child(buttons)
}

/// 连通性检测开关、目标地址输入框、应用/立即检测按钮与结果徽标。
fn connectivity_row(
    app: &ProxyFilterApp,
    status: &WifiStatus,
    cx: &mut Context<ProxyFilterApp>,
) -> Div {
    let theme = cx.theme().clone();
    let toggle = setting_switch_row(
        "wifi-check-connectivity",
        tr::check_connectivity(),
        tr::check_connectivity_hint(),
        status.check_connectivity,
        cx.listener(|app, next: &bool, _, cx| {
            let value = *next;
            app.save_wifi(cx, move |controller| {
                controller.set_check_connectivity(value)
            });
        }),
        cx,
    );
    let badge = match status.connectivity {
        ConnectivityState::Idle => None,
        ConnectivityState::Checking => Some((tr::checking().to_owned(), theme.muted_foreground)),
        ConnectivityState::Reachable(ms) => {
            let text = if ms < 1 {
                tr::net_reachable_fast().to_owned()
            } else {
                tr::net_reachable(ms.to_string())
            };
            Some((text, theme.success))
        }
        ConnectivityState::Unreachable(n) => {
            let text = if n >= 2 {
                tr::net_unreachable_failover().to_owned()
            } else {
                tr::net_unreachable().to_owned()
            };
            Some((text, theme.danger))
        }
    };
    let checking = matches!(status.connectivity, ConnectivityState::Checking);
    let controls = h_flex()
        .min_w_0()
        .w_full()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(hint(tr::check_target(), cx))
        .child(div().flex_1().min_w(px(140.)).max_w(px(260.)).child(
            crate::ui::widgets::control::input(
                &app.wifi.check_target.entity(),
                tr::check_target_placeholder(),
            ),
        ))
        .child(
            Button::new("wifi-check-target-save")
                .text_label(tr::apply_interval())
                .disabled(app.wifi.saving)
                .on_click(cx.listener(|app, _, _, cx| {
                    let raw = app.wifi.check_target.text(cx);
                    if parse_host_port(&raw).is_none() {
                        app.message(tr::check_target_invalid());
                        cx.notify();
                        return;
                    }
                    app.save_wifi(cx, move |controller| controller.set_check_target(raw));
                })),
        )
        .child(
            Button::new("wifi-check-now")
                .text_label(if checking {
                    tr::checking()
                } else {
                    tr::check_now()
                })
                .disabled(checking)
                .on_click(cx.listener(|app, _, _, cx| {
                    if let Some(c) = app.wifi.controller_ref() {
                        c.test_connectivity();
                    }
                    cx.notify();
                })),
        )
        .when_some(badge, |row, (label, color)| {
            row.child(
                div()
                    .id("wifi-check-status")
                    .role(Role::Status)
                    .aria_label(label.clone())
                    .min_w_0()
                    .max_w_full()
                    .px_2()
                    .py_0p5()
                    .rounded(ROW_RADIUS)
                    .border_1()
                    .border_color(color.opacity(0.42))
                    .bg(crate::ui::palette::status_tint(color, theme.is_dark()))
                    .text_size(BODY)
                    .font_medium()
                    .text_color(theme.foreground)
                    .child(crate::ui::widgets::prose::prose(label)),
            )
        });
    v_flex()
        .min_w_0()
        .w_full()
        .gap_2()
        .child(toggle)
        .child(controls)
}

#[cfg(test)]
mod tests {
    use super::notice_text;
    use super::outcome_text;
    use super::reason_text;
    use super::SaveNotice;
    use crate::i18n::wifi as tr;
    use proxyfilter_engine::wifi::ActionOutcome;
    use proxyfilter_engine::wifi::UnavailableReason;

    #[test]
    fn every_failure_reason_has_a_stable_distinct_text() {
        let reasons = [
            UnavailableReason::UnsupportedPlatform,
            UnavailableReason::NoAdapter,
            UnavailableReason::AdapterDisabled,
            UnavailableReason::AdapterNotReady,
            UnavailableReason::ToolMissing,
            UnavailableReason::Timeout,
            UnavailableReason::AccessDenied,
            UnavailableReason::PermissionDenied,
            UnavailableReason::ServiceNotActive,
            UnavailableReason::ProfileMissing,
            UnavailableReason::ConnectFailed,
            UnavailableReason::InvalidOutput,
        ];
        for reason in reasons {
            let text = reason_text(reason);
            assert!(!text.is_empty());
            // Stable reason text never contains the enum identifier or raw data.
            assert!(!text.contains('{'));
            assert!(!text.contains("UnavailableReason"));
        }
        let mut unique = std::collections::HashSet::new();
        for reason in reasons {
            unique.insert(reason_text(reason));
        }
        assert_eq!(unique.len(), reasons.len());
    }

    #[test]
    fn accepted_is_not_reported_as_a_failure() {
        let accepted = outcome_text(ActionOutcome::Accepted);
        let failed = outcome_text(ActionOutcome::Failed(UnavailableReason::ConnectFailed));
        assert_ne!(accepted, failed);
        assert_eq!(outcome_text(ActionOutcome::NoOp), tr::last_action_noop());
    }

    #[test]
    fn save_failed_is_not_reported_as_saved() {
        assert_ne!(
            notice_text(SaveNotice::Saved),
            notice_text(SaveNotice::Failed)
        );
        assert_eq!(notice_text(SaveNotice::Saved), tr::settings_saved());
        assert_eq!(notice_text(SaveNotice::Failed), tr::settings_save_failed());
    }
}
