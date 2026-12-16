use super::{Fault, Phase, ProxyFilterApp, Updates};
use crate::format::format_bytes;
use crate::i18n::{common, update as tr};
use crate::ui::{
    components::{card, hint},
    palette,
    tokens::BODY,
    widgets::control::ControlExt,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    progress::Progress,
    theme::ActiveTheme,
    Disableable, Selectable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::sync::atomic::Ordering;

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

fn percentage(bytes: u64, total: u64) -> u64 {
    (bytes.min(total) * 100)
        .checked_div(total)
        .unwrap_or_default()
}

impl Updates {
    fn status(&self, received: u64) -> String {
        match &self.phase {
            Phase::Idle | Phase::Checking => tr::checking().into(),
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

    fn size(&self) -> u64 {
        self.release
            .as_ref()
            .and_then(|r| r.asset.as_ref())
            .map_or(0, |a| a.size)
    }
}

pub(in crate::ui) fn panel(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let state = &app.updates;
    let received = match &state.phase {
        Phase::Downloading(count) => Some(count.load(Ordering::Relaxed)),
        _ => None,
    };
    let status = state.status(received.unwrap_or(0));
    let actions = h_flex()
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
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.updates.cancel_download();
                        cx.notify();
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
    card(cx)
        .gap_2()
        .child(
            h_flex()
                .items_center()
                .flex_wrap()
                .justify_between()
                .gap_2()
                .child(div().font_semibold().text_size(BODY).child(tr::title()))
                .child(actions),
        )
        .child(
            div()
                .id("update-status")
                .role(Role::Status)
                .aria_label(status.clone())
                .text_size(BODY)
                .when(matches!(state.phase, Phase::Failed(_)), |el| {
                    el.text_color(cx.theme().danger)
                })
                .child(status.clone()),
        )
        .when_some(received, |body, count| {
            body.child(
                Progress::new("release-progress")
                    .color(palette::progress(cx))
                    .value(percentage(count, state.size()) as f32)
                    .accessibility_label(status),
            )
        })
        .when(state.proxy_visible && state.can_check(), |body| {
            body.child(app.update_proxy.render(tr::proxy(), cx))
                .child(hint(tr::proxy_hint(), cx))
        })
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
}
