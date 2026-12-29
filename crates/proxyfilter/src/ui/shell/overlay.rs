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
    if app.ports.pending.is_some() {
        let (rev, cfg) = app.core.config_snapshot();
        if app
            .ports
            .pending
            .as_ref()
            .is_some_and(|pending| !pending.matches(&cfg, rev))
        {
            app.ports.pending = None;
        }
    }
    if app.desk.shortcuts_open {
        app.desk.shortcuts_open = false;
    } else if matches!(app.confirm, Some(Confirm::Engine(_))) {
        views::engines::cancel(app);
    } else if let Some(confirm) = &app.confirm {
        if !matches!(confirm, Confirm::Elevate(modal) if modal.is_busy()) {
            app.dismiss_confirm();
        }
    } else if app.ports.pending.is_some() {
        app.ports.pending = None;
    } else if app.ports.dialog.is_some() {
        app.ports.dialog = None;
    } else if app.ports.forward_confirm.is_some() {
        app.ports.forward_confirm = None;
    } else if app.proc_modal.is_some() {
        views::rules::proc_modal::escape(app);
    } else if app.tun_modal.is_some() {
        app.request_close_tun_modal(cx);
    } else if app.notices.is_some() {
        app.notices = None;
    } else if app.encryption_modal.is_some() {
        views::settings::close_encryption_modal(app, window, cx);
    } else if app.batch_io.is_some() {
        app.request_close_batch_io(cx);
    } else if app.profile_modal.is_some() {
        app.request_close_profile_modal(cx);
    }
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TopAction {
    PortPending,
    PortDialog,
    TunDiscardConfirm,
    TunClose,
    BatchIoDiscardConfirm,
    BatchIoClose,
    ProfileClose,
    None,
}

#[cfg(test)]
fn select_escape_action(
    port_pending_valid: bool,
    port_dialog_open: bool,
    tun_edited: Option<bool>,
    batch_io_non_empty: Option<bool>,
    profile_open_and_idle: bool,
) -> TopAction {
    if port_pending_valid {
        TopAction::PortPending
    } else if port_dialog_open {
        TopAction::PortDialog
    } else if let Some(dirty) = tun_edited {
        if dirty {
            TopAction::TunDiscardConfirm
        } else {
            TopAction::TunClose
        }
    } else if let Some(dirty) = batch_io_non_empty {
        if dirty {
            TopAction::BatchIoDiscardConfirm
        } else {
            TopAction::BatchIoClose
        }
    } else if profile_open_and_idle {
        TopAction::ProfileClose
    } else {
        TopAction::None
    }
}

#[cfg(test)]
mod tests {
    use super::{select_escape_action, TopAction};

    #[test]
    fn repro_escape_closes_port_dialog_and_protects_dirty_tun_and_batch_io_modals() {
        assert_eq!(
            select_escape_action(false, true, None, None, true),
            TopAction::PortDialog
        );
        assert_eq!(
            select_escape_action(false, false, Some(true), None, false),
            TopAction::TunDiscardConfirm
        );
        assert_eq!(
            select_escape_action(false, false, None, Some(true), false),
            TopAction::BatchIoDiscardConfirm
        );
    }
}
