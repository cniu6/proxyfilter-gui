use super::{Fault, Phase, ProxyFilterApp, Transfer, UpdateRoute, Updates};
use crate::format::format_bytes;
use crate::i18n::{common, update as tr};
use crate::ui::{
    components::{card, hint},
    fields::choice,
    palette,
    tokens::{BODY, CAPTION},
    widgets::control::ControlExt,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    progress::Progress,
    theme::ActiveTheme,
    v_flex, Disableable, Selectable, StyledExt, WindowExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::sync::atomic::Ordering;

fn fault_text(fault: Fault) -> String {
    format!("{} · {}", fault.message(), fault.code())
}

pub(super) fn route_name(route: &UpdateRoute) -> String {
    match route {
        UpdateRoute::Direct => tr::route_direct().into(),
        UpdateRoute::Proxy => tr::route_proxy().into(),
        UpdateRoute::Mirror(host) => host.clone(),
    }
}

pub(super) fn percentage(bytes: u64, total: u64) -> u64 {
    (bytes.min(total) * 100)
        .checked_div(total)
        .unwrap_or_default()
}

/// A download under way, the same in the card and in its window: how far,
/// how fast, which route, and that a slow one was left.
pub(super) fn transfer_view(id: &'static str, transfer: &Transfer, total: u64, cx: &App) -> Div {
    let received = transfer.received.load(Ordering::Relaxed);
    let speed = transfer.speed.load(Ordering::Relaxed);
    let route = transfer.route.lock().clone();
    let percent = percentage(received, total);
    let status = tr::progress(percent, format_bytes(received), format_bytes(total));
    let muted = cx.theme().muted_foreground;
    v_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_baseline()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_size(px(24.))
                        .font_semibold()
                        .child(format!("{percent}%")),
                )
                .child(div().text_size(CAPTION).text_color(muted).child(format!(
                    "{} / {}",
                    format_bytes(received),
                    format_bytes(total)
                ))),
        )
        .child(
            Progress::new(id)
                .h(px(8.))
                .color(palette::progress(cx))
                .value(percent as f32)
                .accessibility_label(status),
        )
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .justify_between()
                .gap_2()
                .text_size(CAPTION)
                .text_color(muted)
                .child(
                    route
                        .as_ref()
                        .map_or_else(String::new, |route| tr::route_label(route_name(route))),
                )
                .child(format!("{}/s", format_bytes(speed))),
        )
        .when(transfer.left.load(Ordering::Relaxed) > 0, |view| {
            view.when_some(route.as_ref(), |view, route| {
                view.child(hint(tr::switched(route_name(route)), cx))
            })
        })
}

impl Updates {
    fn status(&self, received: u64) -> String {
        match &self.phase {
            Phase::Idle => String::new(),
            Phase::Checking => tr::checking().into(),
            Phase::Unpublished => tr::unavailable().into(),
            Phase::Current(version) => tr::current(version),
            Phase::Available => self.release.as_ref().map_or_else(String::new, |release| {
                let name = tr::available(&release.version);
                if release.asset.is_none() {
                    format!("{name} · {}", tr::missing())
                } else {
                    name
                }
            }),
            Phase::Downloading(_) => {
                let size = self.size();
                tr::progress(
                    percentage(received, size),
                    format_bytes(received),
                    format_bytes(size),
                )
            }
            Phase::Ready(_) => tr::verified().into(),
            Phase::Installing => tr::installing().into(),
            Phase::Replaced => tr::installed().into(),
            Phase::Failed(fault) => fault_text(*fault),
        }
    }

    pub(super) fn size(&self) -> u64 {
        self.release
            .as_ref()
            .and_then(|r| r.asset.as_ref())
            .map_or(0, |a| a.size)
    }
}

pub(in crate::ui) fn panel(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> AnyElement {
    let state = &app.updates;
    let transfer = match &state.phase {
        Phase::Downloading(transfer) => Some(transfer.clone()),
        _ => None,
    };
    let status = match &transfer {
        // The progress below says it all.
        Some(_) => String::new(),
        None => state.status(0),
    };
    let route_text = state
        .route
        .as_ref()
        .filter(|_| transfer.is_none() && !state.kept)
        .map(|route| tr::route_label(route_name(route)));
    let actions = h_flex()
        .min_w_0()
        .max_w_full()
        .items_center()
        .flex_wrap()
        .gap_2()
        .when(
            matches!(state.phase, Phase::Available | Phase::Ready(_)),
            |row| {
                row.child(
                    Button::new("update-review")
                        .primary()
                        .text_label(tr::review())
                        .on_click(
                            cx.listener(|this, _, window, cx| this.review_update(window, cx)),
                        ),
                )
            },
        )
        .when(matches!(state.phase, Phase::Downloading(_)), |row| {
            row.child(
                Button::new("update-cancel")
                    .text_label(common::cancel())
                    .on_click(cx.listener(|this, _, window, cx| {
                        window.close_dialog(cx);
                        this.cancel_update_download(cx);
                    })),
            )
        })
        .when(state.can_retry(), |row| {
            row.child(
                Button::new("update-retry")
                    .primary()
                    .text_label(tr::retry())
                    .on_click(cx.listener(|this, _, window, cx| this.retry_download(window, cx))),
            )
        })
        .when(
            !matches!(
                state.phase,
                Phase::Downloading(_) | Phase::Installing | Phase::Replaced
            ),
            |row| {
                row.child(
                    Button::new("update-proxy")
                        .text_label(tr::proxy())
                        .selected(state.proxy_visible)
                        .disabled(!state.can_check())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.updates.proxy_visible = !this.updates.proxy_visible;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("update-check")
                        .text_label(tr::check())
                        .disabled(!state.can_check())
                        .on_click(
                            cx.listener(|this, _, window, cx| this.check_updates(window, cx)),
                        ),
                )
            },
        );
    let show_status = !status.is_empty() || route_text.is_some();
    let body = card(cx)
        .gap_2()
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .flex_wrap()
                .justify_between()
                .gap_2()
                .child(div().font_semibold().text_size(BODY).child(tr::title()))
                .child(actions),
        )
        .when(show_status, |body| {
            body.child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .id("update-status")
                            .role(Role::Status)
                            .aria_label(status.clone())
                            .min_w_0()
                            .text_size(BODY)
                            .when(matches!(state.phase, Phase::Failed(_)), |el| {
                                el.text_color(cx.theme().danger)
                            })
                            .child(crate::ui::widgets::prose::prose(status.clone())),
                    )
                    .when_some(route_text, |row, label| row.child(hint(label, cx))),
            )
        })
        .when_some(transfer, |body, transfer| {
            body.child(transfer_view(
                "release-progress",
                &transfer,
                state.size(),
                cx,
            ))
        })
        .when(state.proxy_visible && state.can_check(), |body| {
            let current = app.update_proxy.text(cx);
            let normalized = current.trim().trim_end_matches('/');
            let is_auto = normalized.is_empty() || normalized.eq_ignore_ascii_case("auto");
            let is_direct = normalized.eq_ignore_ascii_case("direct");
            let mut chips = h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .flex_wrap()
                .gap_1()
                .child(
                    choice("update-route-auto", tr::route_auto(), is_auto, cx).on_click(
                        cx.listener(|this, _, window, cx| {
                            this.update_proxy.set_text("", window, cx);
                            this.updates.route = None;
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    choice("update-route-direct", tr::route_direct(), is_direct, cx).on_click(
                        cx.listener(|this, _, window, cx| {
                            this.update_proxy.set_text("direct", window, cx);
                            this.updates.route = None;
                            cx.notify();
                        }),
                    ),
                );
            for (id, label, url) in [
                (
                    "update-route-gh-proxy-com",
                    "gh-proxy.com",
                    "https://gh-proxy.com/",
                ),
                (
                    "update-route-ghproxy-net",
                    "ghproxy.net",
                    "https://ghproxy.net/",
                ),
                (
                    "update-route-gitclone-com",
                    "gitclone.com",
                    "https://gitclone.com/",
                ),
            ] {
                let active = normalized.eq_ignore_ascii_case(url.trim_end_matches('/'));
                chips = chips.child(choice(id, label, active, cx).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.update_proxy.set_text(url, window, cx);
                        this.updates.route = None;
                        cx.notify();
                    },
                )));
            }
            body.child(app.update_proxy.render(tr::proxy(), cx))
                .child(chips)
                .child(hint(tr::proxy_hint(), cx))
        });
    body.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{percentage, Fault, Phase, Updates};
    use crate::i18n::{self, Locale};

    #[test]
    fn active_language_is_used_for_async_results_and_errors() {
        let mut state = Updates::default();
        state.phase = Phase::Unpublished;
        assert!(i18n::with_locale(Locale::Zh, || state.status(0)).contains("尚未发布"));
        assert!(i18n::with_locale(Locale::En, || state.status(0)).contains("No stable release"));
        state.phase = Phase::Failed(Fault::Network);
        for language in Locale::ALL {
            let text = i18n::with_locale(language, || state.status(0));
            assert!(text.contains("GitHub") && text.contains("PF5402"));
        }
    }

    #[test]
    fn progress_never_rounds_up_or_overflows_the_bar() {
        assert_eq!(percentage(0, 0), 0);
        assert_eq!(percentage(26, 52), 50);
        assert_eq!(percentage(999, 1000), 99);
        assert_eq!(percentage(1001, 1000), 100);
    }

    #[test]
    fn route_label_uses_active_language_and_mirror_host() {
        use super::{route_name, tr, UpdateRoute};
        let zh_direct = i18n::with_locale(Locale::Zh, || {
            tr::route_label(route_name(&UpdateRoute::Direct))
        });
        assert!(zh_direct.contains("直连"));
        let en_direct = i18n::with_locale(Locale::En, || {
            tr::route_label(route_name(&UpdateRoute::Direct))
        });
        assert!(en_direct.contains("Direct"));
        let mirror = i18n::with_locale(Locale::Zh, || {
            tr::route_label(route_name(&UpdateRoute::Mirror("gh-proxy.com".into())))
        });
        assert!(mirror.contains("gh-proxy.com"));
    }
}
