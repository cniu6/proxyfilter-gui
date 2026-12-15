//! Change action button — shared by the pinned table row and the quick bar.
//! The pickers themselves live in `editor/action.rs`.
mod row_ops;

pub(super) use row_ops::*;

use crate::i18n::rules::{self as tr, actions as a_tr};
use crate::ui::ProxyFilterApp;
use gpui_kit::component::button::Button;
use gpui_kit::component::Sizable;
use gpui_kit::*;

/// Shared helper to launch the Default fallback rule editor.
pub(super) fn open_default_editor(
    app: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    if app.rule.is_some() {
        return;
    }
    let action = app.core.config.read().default_action.clone();
    app.begin_rule(None, String::new(), action, window, cx);
    if let Some(draft) = &mut app.rule {
        draft.is_default = true;
    }
}

/// Change button for the default action — shared by the pinned table row and
/// cards/flow rows.
pub(super) fn edit_default_action(cx: &Context<ProxyFilterApp>) -> Button {
    Button::new("edit-default-action")
        .small()
        .outline()
        .label(tr::change_ellipsis())
        .tooltip(tr::edit_default_tooltip())
        .on_click(cx.listener(|this, _, window, cx| open_default_editor(this, window, cx)))
}

/// Toolbar 「编辑」 button when the built-in Default rule row is selected.
pub(super) fn edit_default_toolbar_button(cx: &Context<ProxyFilterApp>) -> Button {
    Button::new("tb-edit-default")
        .small()
        .outline()
        .label(a_tr::edit())
        .tooltip(tr::edit_default_tooltip())
        .on_click(cx.listener(|this, _, window, cx| open_default_editor(this, window, cx)))
}
