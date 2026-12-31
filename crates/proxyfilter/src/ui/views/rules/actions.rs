//! Change action button — shared by the pinned table row and the quick bar.
//! The pickers themselves live in `editor/action.rs`.
mod row_ops;

pub(super) use row_ops::*;

use crate::i18n::rules as tr;
use crate::ui::widgets::control::ControlExt;
use crate::ui::ProxyFilterApp;
use gpui_kit::component::button::Button;
use gpui_kit::*;

/// Shared helper to launch the Default fallback rule editor.
pub(super) fn open_default_editor(
    app: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    if !app.give_up_untouched_rule(cx) {
        return;
    }
    let (action, enabled) = {
        let cfg = app.core.config.read();
        (cfg.default_action.clone(), cfg.default_rule_enabled)
    };
    app.begin_rule(None, String::new(), action, window, cx);
    if let Some(draft) = &mut app.rule {
        draft.configure_default(enabled);
    }
}

/// Change button for the default action — shared by the pinned table row and
/// cards/flow rows.
pub(super) fn edit_default_action(cx: &Context<ProxyFilterApp>) -> Button {
    Button::new("edit-default-action")
        .text_label(tr::change_ellipsis())
        .tooltip(tr::edit_default_tooltip())
        .on_click(cx.listener(|this, _, window, cx| open_default_editor(this, window, cx)))
}
