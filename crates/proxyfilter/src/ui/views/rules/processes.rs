//! One-shot frozen process snapshot modal trigger shared by toolbar & editor.
use super::proc_modal::ProcModalTarget;
use crate::i18n::rules as tr;
use crate::ui::widgets::control::ControlExt;
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{button::Button, Disableable, IconName};
use gpui_kit::*;

/// Opens the scrollable point-in-time process snapshot modal.
pub(super) fn read_button_for(
    app: &ProxyFilterApp,
    target: ProcModalTarget,
    cx: &Context<ProxyFilterApp>,
) -> Button {
    let busy = app.proc_modal.as_ref().is_some_and(|m| m.loading);
    Button::new("enumerate-processes")
        .icon(IconName::RefreshCw)
        .text_label(if busy {
            tr::reading()
        } else {
            tr::read_processes()
        })
        .disabled(busy)
        .on_click(cx.listener(move |this, _, window, cx| {
            this.open_proc_modal(target, window, cx);
        }))
}
