//! Independent of the normal header, page scroll handle and all live core data.
use super::NavTab;
use crate::core::CommandState;
use crate::ui::{
    components::{card, hint},
    tokens,
};
use gpui_kit::component::{v_flex, StyledExt};
use gpui_kit::*;

pub(super) fn render(tab: NavTab, state: CommandState, inset: Pixels, cx: &App) -> Div {
    let status = match state {
        CommandState::Applying => "正在应用配置…",
        CommandState::Switching => "正在切换监听引擎…",
        CommandState::Starting => "正在启动监听…",
        CommandState::Stopping => "正在停止监听…",
        CommandState::Closing => "正在关闭应用…",
        CommandState::Idle => "正在更新操作结果…",
    };
    let note = if state == CommandState::Closing {
        "正在等待已受理的操作结束并保存用量。"
    } else {
        "可以切换页面。操作结束后将显示最新状态，未提交的编辑仍会保留。"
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
