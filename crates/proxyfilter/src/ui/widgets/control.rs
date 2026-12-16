//! One control family for every page, dialog and table row.
//!
//! Every clickable control is the kit `Button` (so menus, focus rings, keyboard
//! handling and accessibility stay intact) with three things fixed here:
//!
//! - **Height:** `CONTROL_H` (32 px) everywhere — toolbars, filter rows,
//!   forms, dialog footers, pickers, inputs and segmented tracks. Only controls
//!   that sit inside a 30 px table or list row use `CONTROL_DENSE_H` (24 px),
//!   via [`ControlExt::dense`].
//! - **Text:** the label is drawn at [`BODY`] (13 px), the same size as the rest
//!   of the page. The kit would draw it at 14 px.
//! - **Look:** one secondary style for plain buttons and pickers alike (the
//!   panel fill with the shared input stroke), so a dropdown is not a different
//!   kind of button. `primary()`, `danger()` and `ghost()` stay the only other
//!   variants.
//!
//! Dropdown menus opened from a picker are at least as wide as their trigger,
//! and every item is [`MENU_ITEM_H`] high with body text.
use crate::ui::tokens::{BODY, CONTROL_DENSE_H, MENU_ITEM_H, MENU_MIN_W};
use gpui_kit::base::ElementExt;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{DropdownMenu, PopupMenu, PopupMenuItem};
use gpui_kit::component::Sizable;
use gpui_kit::*;
use std::cell::Cell;
use std::rc::Rc;

/// Builder steps every button in the app uses instead of the kit's own
/// `.label()`, `.small()` and `.xsmall()`.
pub(crate) trait ControlExt: Sized {
    /// The visible label, drawn at body size. Also the accessible name.
    fn text_label(self, label: impl Into<SharedString>) -> Self;
    /// 24 px: only for controls inside a 30 px table or list row.
    fn dense(self) -> Self;
    /// Open a menu that is never narrower than this trigger.
    fn picker_menu(
        self,
        build: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) -> Div;
}

impl ControlExt for Button {
    fn text_label(self, label: impl Into<SharedString>) -> Self {
        let label: SharedString = label.into();
        self.accessibility_label(label.clone()).child(
            div()
                .min_w_0()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(BODY)
                .child(label),
        )
    }

    fn dense(self) -> Self {
        self.small().h(CONTROL_DENSE_H)
    }

    fn picker_menu(
        self,
        build: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) -> Div {
        let width = Rc::new(Cell::new(Pixels::ZERO));
        let measured = width.clone();
        div()
            .flex_shrink_0()
            .on_prepaint(move |bounds, _, _| measured.set(bounds.size.width))
            .child(self.dropdown_menu(move |menu, window, cx| {
                build(menu.min_w(width.get().max(MENU_MIN_W)), window, cx)
            }))
    }
}

/// A picker trigger: the standard secondary button with a caret. Chain
/// `.icon()`, `.text_label()`, `.tooltip()` and finally `.picker_menu(…)`.
pub(crate) fn picker(id: impl Into<ElementId>) -> Button {
    Button::new(id).dropdown_caret(true)
}

/// One dropdown item: [`MENU_ITEM_H`] high, body text. Chain `.checked()`,
/// `.disabled()`, `.icon()` and `.on_click()` as on a kit item.
pub(crate) fn menu_item(label: impl Into<SharedString>) -> PopupMenuItem {
    let label: SharedString = label.into();
    PopupMenuItem::element(move |_, _| {
        div()
            .h(MENU_ITEM_H)
            .flex()
            .items_center()
            .min_w_0()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(BODY)
            .child(label.clone())
    })
}

/// Every single-line text field: the kit's medium field is `CONTROL_H`
/// high; only the text drops to body size. (`Input::h` sizes multi-line
/// editors only, so it can't be used here.)
pub(crate) fn input(state: &Entity<InputState>, label: impl Into<SharedString>) -> Input {
    Input::new(state).text_size(BODY).aria_label(label)
}

#[cfg(test)]
mod tests {
    use crate::ui::tokens::{CONTROL_DENSE_H, CONTROL_H, MENU_ITEM_H, TABLE_ROW_H};

    #[test]
    fn heights_form_one_scale() {
        // Page controls and menu items share one height; row controls fit a row.
        assert_eq!(CONTROL_H, MENU_ITEM_H);
        assert!(CONTROL_DENSE_H < TABLE_ROW_H);
        assert_eq!(f32::from(CONTROL_H) - f32::from(CONTROL_DENSE_H), 8.);
    }
}
