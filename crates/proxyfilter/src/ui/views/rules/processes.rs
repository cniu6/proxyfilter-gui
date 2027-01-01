//! The button that opens the program picker, shared by toolbar and editor.
use super::proc_modal::ProcModalTarget;
use crate::i18n::rules::programs as tr;
use crate::ui::widgets::control::ControlExt;
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::Button;
use gpui_kit::*;

pub(super) fn open_button(
    target: ProcModalTarget,
    small: bool,
    cx: &Context<ProxyFilterApp>,
) -> Button {
    Button::new("choose-programs")
        .icon(AssetIcon::Crosshair)
        .label_or_icon(small, tr::open_picker())
        .on_click(cx.listener(move |this, _, window, cx| {
            this.open_proc_modal(target, window, cx);
        }))
}
