//! Review the release first and ask separately before replacing or opening anything.
use super::{
    notes,
    view::{percentage, route_name, transfer_view},
    Kind, Phase, ProxyFilterApp,
};
use crate::format::format_bytes;
use crate::i18n::{common, update as tr, Locale};
use crate::system::open_url;
use crate::ui::widgets::prose::prose;
use crate::ui::widgets::resizable::{self, Spec};
use crate::ui::{
    components::hint,
    tokens::{BODY, CARD_RADIUS},
    widgets::control::ControlExt,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    scroll::ScrollableElement,
    text::TextView,
    theme::ActiveTheme,
    v_flex, Disableable, Icon, IconName, Sizable, WindowExt,
};
use gpui_kit::*;
use std::sync::atomic::Ordering;

const AVAILABLE: Spec = Spec::small("update", 560.);
const DOWNLOADING: Spec = Spec::small("update_download", 440.);

/// The page of one release, where everything about it is written out.
fn release_page(version: &str) -> String {
    format!("{}/releases/tag/v{version}", env!("CARGO_PKG_REPOSITORY"))
}

impl ProxyFilterApp {
    /// GPUI's dialog handles Tab containment, Escape and restoring the opener's focus.
    pub(super) fn review_update(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.viewing_updates()
            || !matches!(self.updates.phase, Phase::Available | Phase::Ready(_))
            || window.has_active_dialog(cx)
        {
            return;
        }
        let Some(release) = self.updates.release.as_ref() else {
            return;
        };
        let ready = matches!(self.updates.phase, Phase::Ready(_));
        let request = self.updates.request;
        let weak = cx.weak_entity();
        let version = release.version.clone();
        let chinese = matches!(crate::i18n::current(), Locale::Zh | Locale::ZhTw);
        let notes: SharedString = notes::readable(&release.notes, chinese).into();
        let asset = release.asset.clone();
        let kept = self.updates.kept;
        let blocked = ready && self.install_blocked(cx);
        let route_text = self
            .updates
            .route
            .as_ref()
            .filter(|_| !kept)
            .map(|r| tr::route_label(route_name(r)));
        let app = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, cx| {
            let mut body = v_flex()
                .id("update-summary")
                .role(Role::Group)
                .aria_label(tr::available(&version))
                .w_full()
                .min_w_0()
                .gap_2()
                .text_size(BODY);
            let mut footer = h_flex()
                .justify_end()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(
                    Button::new("update-later")
                        .text_label(tr::later())
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                );
            if let Some(asset) = &asset {
                let (kind, warning, action) = match asset.kind {
                    // On Windows the program installs and opens again by itself.
                    Kind::Installer if cfg!(windows) => (
                        tr::installer(),
                        tr::restart_warning(),
                        tr::restart_install(),
                    ),
                    Kind::Installer => (tr::installer(), tr::installer_warning(), tr::open_setup()),
                    Kind::Portable => (tr::portable(), tr::portable_warning(), tr::replace()),
                };
                let details = format!("{kind} · {}", format_bytes(asset.size));
                let description = if ready {
                    let caution = if blocked { tr::save_drafts() } else { warning };
                    format!("{details} · {} {caution}", tr::verified())
                } else {
                    details.clone()
                };
                body = body.aria_description(description).child(hint(details, cx));
                if ready {
                    let said = if kept { tr::kept() } else { tr::verified() };
                    body = body
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap_2()
                                .items_center()
                                .child(
                                    Icon::new(IconName::CircleCheck)
                                        .with_size(px(16.))
                                        .text_color(cx.theme().success),
                                )
                                .child(div().flex_1().min_w_0().child(prose(said))),
                        )
                        .child(prose(warning));
                    if blocked {
                        body = body.child(hint(tr::save_drafts(), cx));
                    }
                }
                let weak = weak.clone();
                footer = footer.child(
                    Button::new("update-confirm")
                        .primary()
                        .text_label(if ready { action } else { tr::download() })
                        .disabled(blocked)
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            let _ = weak.update(cx, |app, cx| {
                                if app.updates.request != request {
                                    return;
                                }
                                if ready {
                                    app.apply_update(window, cx);
                                } else {
                                    app.download_update(window, cx);
                                }
                            });
                        }),
                );
            } else {
                body = body
                    .aria_description(tr::missing())
                    .child(prose(tr::missing()));
            }
            if let Some(route) = &route_text {
                body = body.child(hint(route.clone(), cx));
            }
            if !ready && !notes.is_empty() {
                body = body.child(
                    v_flex()
                        .id("update-notes")
                        .w_full()
                        .min_w_0()
                        .max_h(px(280.))
                        .border_1()
                        .border_color(cx.theme().border)
                        .rounded(CARD_RADIUS)
                        .overflow_hidden()
                        .child(
                            v_flex().w_full().min_w_0().overflow_y_scrollbar().child(
                                div().w_full().min_w_0().px_3().py_2().child(
                                    TextView::markdown("update-notes-text", notes.clone())
                                        .selectable(true)
                                        // The text has no links of its own;
                                        // a bare address is not followed.
                                        .on_link_click(|_, _, _, _| {}),
                                ),
                            ),
                        ),
                );
            }
            let page = release_page(&version);
            body = body.child(
                h_flex().child(
                    Button::new("update-full-notes")
                        .link()
                        .small()
                        .text_label(tr::full_notes())
                        .on_click(move |_, _, _| {
                            // The releases page is also linked from About.
                            let _ = open_url(&page);
                        }),
                ),
            );
            let dialog = dialog
                .centered()
                .title(tr::available(&version))
                .on_ok(|_, _, _| false)
                .overlay_closable(false)
                .child(body);
            resizable::message(dialog, AVAILABLE, &app, footer, cx)
        });
    }

    /// Modal progress mirror for an in-flight download. The counter is read
    /// on each render; the download task notifies the window about every 150 ms.
    pub(super) fn show_downloading(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Phase::Downloading(transfer) = &self.updates.phase else {
            return;
        };
        let transfer = transfer.clone();
        let version = self
            .updates
            .release
            .as_ref()
            .map_or_else(String::new, |r| r.version.clone());
        let total = self.updates.size();
        let title = tr::downloading(&version);
        let weak = cx.weak_entity();
        let request = self.updates.request;
        window.open_dialog(cx, move |dialog, _, cx| {
            let received = transfer.received.load(Ordering::Relaxed);
            let content = v_flex()
                .id("update-downloading")
                .role(Role::Group)
                .aria_label(title.clone())
                .aria_description(tr::progress(
                    percentage(received, total),
                    format_bytes(received),
                    format_bytes(total),
                ))
                .w_full()
                .min_w_0()
                .text_size(BODY)
                .child(transfer_view(
                    "update-download-progress",
                    &transfer,
                    total,
                    cx,
                ));
            // The dialog builder is `Fn`: it may re-run on layer rebuilds,
            // so each button gets its own weak handle.
            let footer = {
                let weak = weak.clone();
                h_flex().justify_end().child(
                    Button::new("update-download-cancel")
                        .text_label(common::cancel())
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            let _ = weak.update(cx, |app, cx| {
                                if app.updates.request == request {
                                    app.cancel_update_download(cx);
                                }
                            });
                        }),
                )
            };
            let dialog = dialog
                .centered()
                .title(title.clone())
                .on_ok(|_, _, _| false)
                .on_cancel(|_, _, _| false)
                .overlay_closable(false)
                .close_button(false)
                .child(content);
            resizable::message(dialog, DOWNLOADING, &weak, footer, cx)
        });
    }
}
