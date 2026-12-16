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
use gpui_kit::component::{Icon, IconName, Sizable};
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
        self.accessibility_label(label.clone())
            .child(super::label::label(label).text_size(BODY))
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
            .child(super::label::label(label.clone()).text_size(BODY))
    })
}

/// Managed single-line text input: guarantees clicking anywhere inside the
/// control (including search prefix icons and padding) focuses `InputState`,
/// and clicking anywhere outside cleanly blurs focus so the highlight ring
/// never stays stuck on empty-space clicks.
#[derive(IntoElement)]
pub(crate) struct ManagedInput {
    state: Entity<InputState>,
    label: SharedString,
    search: bool,
}

impl RenderOnce for ManagedInput {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let scope = window
            .use_keyed_state(
                ("managed-input-scope", self.state.entity_id()),
                cx,
                |_, cx| cx.focus_handle().tab_stop(false),
            )
            .read(cx)
            .clone();
        let mut field = Input::new(&self.state)
            .text_size(BODY)
            .pt(INPUT_PAD - INPUT_LIFT)
            .pb(INPUT_PAD + INPUT_LIFT)
            .aria_label(self.label);
        if self.search {
            field = field.cleanable(true).prefix(
                div()
                    .pt(INPUT_PREFIX_NUDGE)
                    .child(Icon::new(IconName::Search)),
            );
        }
        let click_state = self.state.clone();
        let blur_scope = scope.clone();
        let blur_state = self.state.clone();
        div()
            .w_full()
            .min_w_0()
            .track_focus(&scope)
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                // Clicking prefix icon or frame padding focuses the text editor
                // rather than stranding focus on InputBase's outer frame.
                if !click_state.read(cx).focus_handle(cx).is_focused(window) {
                    click_state.update(cx, |state, cx| {
                        state.focus(window, cx);
                    });
                }
            })
            .on_mouse_down_out(move |_, window, cx| {
                if blur_scope.contains_focused(window, cx)
                    || blur_state.read(cx).focus_handle(cx).is_focused(window)
                {
                    window.blur(cx);
                }
            })
            .child(field)
    }
}

/// Every single-line text field: the kit's medium field is `CONTROL_H`
/// high; only the text drops to body size. (`Input::h` sizes multi-line
/// editors only, so it can't be used here.)
///
/// The kit's editor can't take [`super::label`]'s optical shift, and its
/// Chinese text sits 1.5 px below the middle while Latin text sits 0.5 px
/// below it (the line takes the CJK font's ascent). One pixel more padding
/// below than above meets both within half a pixel. A prefix icon is moved
/// back down with [`INPUT_PREFIX_NUDGE`].
pub(crate) fn input(state: &Entity<InputState>, label: impl Into<SharedString>) -> ManagedInput {
    ManagedInput {
        state: state.clone(),
        label: label.into(),
        search: false,
    }
}

/// Search box variant of [`input`]: leading magnifier, clear button when
/// non-empty, and the same outside-click blur & height discipline.
pub(crate) fn search_input(
    state: &Entity<InputState>,
    label: impl Into<SharedString>,
) -> ManagedInput {
    ManagedInput {
        state: state.clone(),
        label: label.into(),
        search: true,
    }
}

/// The kit's medium vertical padding, and how far text is lifted out of it.
const INPUT_PAD: Pixels = px(8.);
const INPUT_LIFT: Pixels = px(1.);
/// Top padding that keeps a prefix icon on the field's middle after the lift.
const INPUT_PREFIX_NUDGE: Pixels = px(2.);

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
