//! Review the release first and ask separately before replacing or opening anything.
use super::{
    view::{percentage, route_name, update_glow},
    Kind, Phase, ProxyFilterApp,
};
use crate::format::format_bytes;
use crate::i18n::{common, update as tr};
use crate::ui::widgets::prose::prose;
use crate::ui::widgets::resizable::{self, Spec};
use crate::ui::{components::hint, tokens::BODY, widgets::control::ControlExt};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    progress::Progress,
    scroll::ScrollableElement,
    v_flex, Disableable, WindowExt,
};
use gpui_kit::*;
use std::sync::atomic::Ordering;

const AVAILABLE: Spec = Spec::small("update", 480.);
const DOWNLOADING: Spec = Spec::small("update_download", 480.);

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
        let notes = release.notes.clone();
        let asset = release.asset.clone();
        let blocked = ready && self.install_blocked(cx);
        let route_text = self
            .updates
            .route
            .as_ref()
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
                body = body.aria_description(description).child(details);
                if ready {
                    body = body.child(prose(tr::verified())).child(warning);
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
                        .role(Role::Label)
                        .aria_value(notes.clone())
                        .w_full()
                        .min_w_0()
                        .max_h(px(155.))
                        .overflow_y_scrollbar()
                        .child(prose(notes.clone())),
                );
            }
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
        let Phase::Downloading(count) = &self.updates.phase else {
            return;
        };
        let count = count.clone();
        let version = self
            .updates
            .release
            .as_ref()
            .map_or_else(String::new, |r| r.version.clone());
        let total = self.updates.size();
        let title = tr::downloading(&version);
        let route_text = self
            .updates
            .route
            .as_ref()
            .map(|r| tr::route_label(route_name(r)));
        let weak = cx.weak_entity();
        let request = self.updates.request;
        window.open_dialog(cx, move |dialog, _, cx| {
            let received = count.load(Ordering::Relaxed);
            let status = tr::progress(
                percentage(received, total),
                format_bytes(received),
                format_bytes(total),
            );
            let mut content = v_flex()
                .id("update-downloading")
                .role(Role::Group)
                .aria_label(title.clone())
                .aria_description(status.clone())
                .w_full()
                .min_w_0()
                .gap_3()
                .text_size(BODY)
                .child(status.clone())
                .child(
                    Progress::new("update-download-progress")
                        .color(crate::ui::palette::progress(cx))
                        .value(percentage(received, total) as f32)
                        .accessibility_label(status),
                );
            if let Some(route) = &route_text {
                content = content.child(hint(route.clone(), cx));
            }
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
                .child(update_glow(content, cx));
            resizable::message(dialog, DOWNLOADING, &weak, footer, cx)
        });
    }
}
