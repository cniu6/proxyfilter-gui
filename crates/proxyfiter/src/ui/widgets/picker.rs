//! One trigger button for every picker, so a dropdown reads as part of the
//! same control family as the segmented track and the filter chips.
//!
//! The kit's `Button::outline()` paints the trigger with `input_background()`
//! (the window colour) and the darker `input` stroke, so a picker looked like a
//! text field dropped onto a card. Windows 11 instead draws a raised neutral
//! with the shared 1 px stroke. This module keeps the kit button — its menu,
//! caret, keyboard handling and accessibility all intact — and replaces only
//! the two colours: the raised `checked` fill and the `border` stroke, at the
//! same height and radius as a checked segmented option.
//!
//! A picker is one button, not a split: the whole control opens the menu, which
//! is what a combo box does. A split would give the label half a click target
//! that does nothing.
use crate::ui::palette;
use gpui_kit::component::button::Button;
use gpui_kit::component::theme::ActiveTheme;
use gpui_kit::component::Sizable;
use gpui_kit::*;

/// Start a picker: small, one shared stroke, one raised fill. Add `.label()`,
/// `.icon()`, `.tooltip()` and finally `.dropdown_menu(…)`.
pub(crate) fn trigger(id: impl Into<ElementId>, cx: &App) -> Button {
    let theme = cx.theme();
    Button::new(id)
        .small()
        .dropdown_caret(true)
        .bg(palette::checked(cx))
        .border_color(theme.border)
        .text_color(theme.foreground)
}
