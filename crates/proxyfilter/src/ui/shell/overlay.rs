//! What every dialog over the window shares: focus stays inside, and Escape
//! closes the top one.

use crate::ui::{views, Confirm, ProxyFilterApp};
use gpui_kit::base::FocusTrapElement;
use gpui_kit::*;

/// Keep `modal` in the tab cycle and let Escape close it.
pub(super) fn trap(
    app: &ProxyFilterApp,
    id: &'static str,
    modal: Stateful<Div>,
    cx: &Context<ProxyFilterApp>,
) -> impl IntoElement {
    modal
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" {
                close_top(this, window, cx);
                cx.stop_propagation();
                cx.notify();
            }
        }))
        .track_focus(&app.overlay_focus)
        .focus_trap(id, &app.overlay_focus)
}

/// For the dialog card: a click on its empty parts leaves the field being
/// edited but not the dialog, so Escape and Tab keep working.
pub(in crate::ui) fn keep_focus(
    cx: &Context<ProxyFilterApp>,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    let app = cx.weak_entity();
    move |_, window, cx| {
        if !window.default_prevented() {
            let _ = app.update(cx, |app, cx| app.overlay_focus.focus(window, cx));
        }
        cx.stop_propagation();
    }
}

/// The same as pressing the dialog's Cancel or close button.
fn close_top(app: &mut ProxyFilterApp, window: &mut Window, cx: &mut Context<ProxyFilterApp>) {
    if app.desk.shortcuts_open {
        app.desk.shortcuts_open = false;
    } else if matches!(app.confirm, Some(Confirm::Engine(_))) {
        views::engines::cancel(app);
    } else if let Some(confirm) = &app.confirm {
        if !matches!(confirm, Confirm::Elevate(modal) if modal.is_busy()) {
            app.confirm = None;
        }
    } else if app.ports.pending.is_some() {
        app.ports.pending = None;
    } else if app.proc_modal.is_some() {
        views::rules::proc_modal::escape(app);
    } else if app.tun_modal.is_some() {
        app.tun_modal = None;
    } else if app.encryption_modal.is_some() {
        views::settings::close_encryption_modal(app, window, cx);
    } else if app.batch_io.is_some() {
        app.batch_io = None;
    } else if app.profile_modal.is_some() {
        app.request_close_profile_modal(cx);
    }
}
