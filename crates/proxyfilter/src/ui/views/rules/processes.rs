//! One-shot frozen process snapshot modal trigger shared by toolbar & editor.
use super::proc_modal::ProcModalTarget;
use crate::i18n::rules as tr;
use crate::ui::widgets::control::ControlExt;
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{button::Button, Disableable, IconName};
use gpui_kit::*;

/// Toggles the compact inline process snapshot table for `target`.
pub(super) fn read_button_for(
    app: &ProxyFilterApp,
    target: ProcModalTarget,
    cx: &Context<ProxyFilterApp>,
) -> Button {
    let open_here = app.proc_modal.as_ref().is_some_and(|m| m.target == target);
    let busy = app.proc_modal.as_ref().is_some_and(|m| m.loading);
    let label = if busy {
        tr::reading()
    } else if open_here {
        tr::close_processes()
    } else {
        tr::read_processes()
    };
    Button::new("enumerate-processes")
        .icon(if open_here && !busy {
            IconName::ChevronUp
        } else {
            IconName::RefreshCw
        })
        .text_label(label)
        .disabled(busy)
        .on_click(cx.listener(move |this, _, window, cx| {
            this.open_proc_modal(target, window, cx);
        }))
}
