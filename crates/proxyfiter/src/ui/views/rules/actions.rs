//! Change action button — shared by the pinned table row and the quick bar.
//! The pickers themselves live in `editor/action.rs`.
mod row_ops;

pub(super) use row_ops::*;

use crate::i18n::rules as tr;
use crate::ui::ProxyFiterApp;
use gpui_kit::component::button::Button;
use gpui_kit::component::Sizable;
use gpui_kit::*;

/// Change button for the default action — shared by the pinned table row and
/// the quick bar (P3).
pub(super) fn edit_default_action(cx: &Context<ProxyFiterApp>) -> Button {
    Button::new("edit-default-action")
        .small()
        .outline()
        .label(tr::change_ellipsis())
        .tooltip(tr::edit_default_tooltip())
        .on_click(cx.listener(|this, _, window, cx| {
            if this.rule.is_some() {
                return;
            }
            let action = this.core.config.read().default_action.clone();
            this.begin_rule(None, String::new(), action, window, cx);
            if let Some(draft) = &mut this.rule {
                draft.is_default = true;
            }
        }))
}
