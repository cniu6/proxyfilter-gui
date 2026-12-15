//! Independent of the normal header, page scroll handle and all live core data.
use super::NavTab;
use crate::core::CommandState;
use crate::i18n::shell as tr;
use crate::ui::{
    components::{card, hint},
    tokens,
};
use gpui_kit::component::{v_flex, StyledExt};
use gpui_kit::*;

pub(super) fn render(tab: NavTab, state: CommandState, inset: Pixels, cx: &App) -> Div {
    let status = match state {
        CommandState::Applying => tr::applying(),
        CommandState::Switching => tr::switching(),
        CommandState::Starting => tr::starting(),
        CommandState::Stopping => tr::stopping(),
        CommandState::Closing => tr::closing(),
        CommandState::Idle => tr::updating(),
    };
    let note = if state == CommandState::Closing {
        tr::close_note()
    } else {
        tr::busy_note()
    };
    v_flex()
        .p(inset)
        .gap_3()
        .child(
            div()
                .text_size(tokens::PAGE_TITLE)
                .font_bold()
                .child(tab.label().0),
        )
        .child(
            card(cx)
                .child(div().font_semibold().child(status))
                .child(hint(note, cx)),
        )
}
