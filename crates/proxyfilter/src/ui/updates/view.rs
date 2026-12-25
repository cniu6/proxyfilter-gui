use super::{Fault, Phase, ProxyFilterApp, UpdateRoute, Updates};
use crate::format::format_bytes;
use crate::i18n::{common, update as tr};
use crate::ui::{
    animations_enabled,
    components::{card, hint},
    fields::choice,
    palette,
    tokens::{BODY, CARD_RADIUS},
    widgets::control::ControlExt,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    progress::Progress,
    theme::ActiveTheme,
    Disableable, Selectable, StyledExt, WindowExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::{sync::atomic::Ordering, time::Duration};

fn fault_text(fault: Fault) -> String {
    let text = match fault {
        Fault::Proxy => tr::invalid_proxy(),
        Fault::Network => tr::network(),
        Fault::RateLimit => tr::limit(),
        Fault::Metadata => tr::metadata(),
        Fault::InvalidAsset => tr::integrity(),
        Fault::Storage => tr::storage(),
        Fault::Elevated => tr::elevated(),
        Fault::Install => tr::launch(),
    };
    format!("{text} · {}", fault.code())
}

/// Chrome-like multi-color rim around an update surface.
///
/// The pinned GPUI gradient has only two stops, so four short gradients are
/// stacked around the perimeter. The caller's own themed surface stays inside;
/// only the two-pixel edge and a soft colored halo are added.
pub(in crate::ui) fn update_glow(content: impl IntoElement, cx: &mut App) -> AnyElement {
    let stroke = px(2.);
    let blue: Hsla = rgb(0x4285F4).into();
    let red: Hsla = rgb(0xEA4335).into();
    let yellow: Hsla = rgb(0xFBBC05).into();
    let green: Hsla = rgb(0x34A853).into();
    // Each strip ends on a matching rounded corner. Only the outside shadow
    // changes intensity, keeping progress text and controls fully opaque.
    let background = cx.theme().tokens.background;
    let gradient = |angle, from, to| {
        linear_gradient(
            angle,
            linear_color_stop(from, 0.),
            linear_color_stop(to, 1.),
        )
    };
    let horizontal = || {
        div()
            .absolute()
            .left(CARD_RADIUS)
            .right(CARD_RADIUS)
            .h(stroke)
    };
    let vertical = || {
        div()
            .absolute()
            .top(CARD_RADIUS)
            .bottom(CARD_RADIUS)
            .w(stroke)
    };
    let corner = || div().absolute().size(CARD_RADIUS * 2.).rounded_full();
    let shell = div()
        .relative()
        .p(stroke)
        .rounded(CARD_RADIUS)
        .bg(background)
        .child(corner().top_0().left_0().bg(blue))
        .child(corner().top_0().right_0().bg(red))
        .child(corner().bottom_0().right_0().bg(yellow))
        .child(corner().bottom_0().left_0().bg(green))
        .child(horizontal().top_0().bg(gradient(90., blue, red)))
        .child(horizontal().bottom_0().bg(gradient(90., green, yellow)))
        .child(vertical().left_0().bg(gradient(180., blue, green)))
        .child(vertical().right_0().bg(gradient(180., red, yellow)))
        .child(
            div()
                .relative()
                .min_w_0()
                .rounded(CARD_RADIUS - stroke)
                .bg(background)
                .child(content),
        );
    let halo = move |strength: f32| {
        [
            (blue, -4., -4.),
            (red, 4., -4.),
            (yellow, 4., 4.),
            (green, -4., 4.),
        ]
        .into_iter()
        .map(|(color, x, y)| {
            BoxShadow::new(px(x), px(y), color.opacity(0.19 * strength))
                .blur_radius(px(12. * strength))
        })
        .collect::<Vec<_>>()
    };
    if animations_enabled() && !cx.reduce_motion() {
        shell
            .with_animation(
                "update-glow",
                Animation::new(Duration::from_secs(2)).repeat(),
                move |el, delta| {
                    let breath = 1. - 0.15 * (std::f32::consts::TAU * delta).cos();
                    el.shadow(halo(breath))
                },
            )
            .into_any_element()
    } else if super::super::render_env::low_overhead() {
        // Skip four Gaussian blur shadow passes on software/remote renderers.
        shell.into_any_element()
    } else {
        shell.shadow(halo(1.)).into_any_element()
    }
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
    let received = match &state.phase {
        Phase::Downloading(count) => Some(count.load(Ordering::Relaxed)),
        _ => None,
    };
    let status = state.status(received.unwrap_or(0));
    let route_text = state
        .route
        .as_ref()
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
        .when_some(received, |body, count| {
            body.child(
                Progress::new("release-progress")
                    .color(palette::progress(cx))
                    .value(percentage(count, state.size()) as f32)
                    .accessibility_label(status),
            )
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
    if matches!(state.phase, Phase::Downloading(_)) {
        update_glow(body, cx)
    } else {
        body.into_any_element()
    }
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
