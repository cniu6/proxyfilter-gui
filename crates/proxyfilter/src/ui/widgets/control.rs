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
use gpui_kit::base::{transition, ElementExt, Transition};
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{DropdownMenu, PopupMenu, PopupMenuItem};
use gpui_kit::component::theme::ActiveTheme;
use gpui_kit::component::{h_flex, Icon, IconName, Sizable};
use gpui_kit::*;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

/// One full rotation of a refresh icon at the app's animation speed.
const REFRESH_SPIN_MS: u64 = 750;

fn refresh_phase(elapsed: Duration, busy: bool) -> Option<f32> {
    let turn = Duration::from_millis(REFRESH_SPIN_MS);
    (busy || elapsed < turn).then(|| (elapsed.as_secs_f32() / turn.as_secs_f32()).fract())
}

type RefreshHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(IntoElement)]
struct RefreshButton {
    id: ElementId,
    button: Button,
    on_click: RefreshHandler,
    icon: Icon,
    busy: bool,
}

impl RenderOnce for RefreshButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let started = window.use_keyed_state(self.id, cx, |_, _| None::<web_time::Instant>);
        let now = web_time::Instant::now();
        let mut start = *started.read(cx);
        if self.busy && start.is_none() {
            start = Some(now);
            started.update(cx, |time, _| *time = start);
        }
        let mut button = self.button;
        if let Some(time) = start {
            if let Some(phase) = refresh_phase(now.saturating_duration_since(time), self.busy) {
                button = button.icon(self.icon.rotate(percentage(phase)));
                window.request_animation_frame();
            } else {
                started.update(cx, |time, _| *time = None);
            }
        }
        let action = self.on_click;
        button.on_click(move |event, window, cx| {
            started.write(cx, Some(web_time::Instant::now()));
            action(event, window, cx);
        })
    }
}

/// Start a turn on activation even if the operation completes before the next
/// frame. The animation never delays the result or keeps the button disabled.
pub(crate) fn refresh_button(
    id: impl Into<ElementId>,
    button: Button,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    icon: impl Into<Icon>,
    busy: bool,
    cx: &App,
) -> AnyElement {
    if !crate::ui::animations_enabled() || cx.reduce_motion() {
        return button.on_click(on_click).into_any_element();
    }
    RefreshButton {
        id: id.into(),
        button,
        on_click: Box::new(on_click),
        icon: icon.into(),
        busy,
    }
    .into_any_element()
}

/// Builder steps every button in the app uses instead of the kit's own
/// `.label()`, `.small()` and `.xsmall()`.
pub(crate) trait ControlExt: Sized {
    /// The visible label, drawn at body size. Also the accessible name.
    fn text_label(self, label: impl Into<SharedString>) -> Self;
    /// The small form of a button with an icon: when `small`, the label moves
    /// into the tooltip and stays the accessible name.
    fn label_or_icon(self, small: bool, label: impl Into<SharedString>) -> Self;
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

    fn label_or_icon(self, small: bool, label: impl Into<SharedString>) -> Self {
        let label: SharedString = label.into();
        if small {
            self.accessibility_label(label.clone()).tooltip(label)
        } else {
            self.text_label(label)
        }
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
/// `.disabled()` and `.on_click()` as on a kit item.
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

/// One dropdown item with a leading icon aligned inside the row so any check
/// mark keeps its own column.
pub(crate) fn menu_item_icon(
    icon: impl Into<Icon>,
    label: impl Into<SharedString>,
) -> PopupMenuItem {
    let icon: Icon = icon.into();
    let label: SharedString = label.into();
    PopupMenuItem::element(move |_, cx| {
        let muted = cx.theme().muted_foreground;
        h_flex()
            .h(MENU_ITEM_H)
            .min_w_0()
            .items_center()
            .gap_2()
            .child(icon.clone().with_size(px(14.)).text_color(muted))
            .child(super::label::label(label.clone()).text_size(BODY))
    })
}

/// Destructive dropdown item with danger-tinted icon and label.
pub(crate) fn menu_item_danger(
    icon: impl Into<Icon>,
    label: impl Into<SharedString>,
) -> PopupMenuItem {
    let icon: Icon = icon.into();
    let label: SharedString = label.into();
    PopupMenuItem::element(move |_, cx| {
        let danger = cx.theme().danger;
        h_flex()
            .h(MENU_ITEM_H)
            .min_w_0()
            .items_center()
            .gap_2()
            .child(icon.clone().with_size(px(14.)).text_color(danger))
            .child(
                super::label::label(label.clone())
                    .text_size(BODY)
                    .text_color(danger),
            )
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
    secret: bool,
    /// Key that focuses the field, shown at its end while it is empty.
    key: Option<SharedString>,
    /// Keep focus when a press lands inside an attached floating popup.
    keep_open_bounds: Option<Rc<Cell<Option<Bounds<Pixels>>>>>,
}

impl ManagedInput {
    pub(crate) fn key_hint(mut self, key: impl Into<SharedString>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Keep focus when a mouse-down lands inside an attached floating popup
    /// (such as an autocomplete list).
    pub(crate) fn keep_open_in(mut self, bounds: Rc<Cell<Option<Bounds<Pixels>>>>) -> Self {
        self.keep_open_bounds = Some(bounds);
        self
    }
}

fn show_ring(focused: bool, hovered: bool, keyboard: bool) -> bool {
    focused && (hovered || keyboard)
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
        let id = self.state.entity_id();
        let hover = window.use_keyed_state(("input-hover", id), cx, |_, _| false);
        let focused = self.state.read(cx).focus_handle(cx).is_focused(window)
            || scope.contains_focused(window, cx);
        // Keep the editor focused for typing and IME composition. Only the
        // pointer-created decoration goes away when the pointer leaves.
        let pointer =
            window.use_keyed_state(("input-pointer-focus", id), cx, |_, _| Cell::new(false));
        if !focused {
            pointer.read(cx).set(false);
        }
        let keyboard = !pointer.read(cx).get();
        let lit = show_ring(focused, *hover.read(cx), keyboard);
        let strength = transition(
            ElementId::from(("input-highlight", id)),
            if lit { 1.0_f32 } else { 0. },
            Transition::new(Duration::from_millis(if crate::ui::animations_enabled() {
                150
            } else {
                0
            })),
            window,
            cx,
        );
        let empty = self.state.read(cx).value().is_empty();
        let theme = cx.theme();
        let ring = theme.ring;
        let mut field = Input::new(&self.state)
            .focus_bordered(false)
            .border_color(theme.input.blend(ring.opacity(strength)))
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
        if self.secret {
            field = field.mask_toggle();
        }
        if let Some(key) = self.key.filter(|_| !focused && empty) {
            field = field.suffix(
                div()
                    .px_1p5()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(theme.border)
                    .text_size(crate::ui::tokens::BADGE_TEXT)
                    .text_color(theme.muted_foreground)
                    .child(key),
            );
        }
        let click_state = self.state.clone();
        let blur_scope = scope.clone();
        let blur_state = self.state.clone();
        let keep_open = self.keep_open_bounds;
        div()
            .id(("managed-input", id))
            .w_full()
            .min_w_0()
            .rounded(theme.radius)
            // Omit outer BoxShadow: gpui-kit's dark-mode Input fill is translucent,
            // so a spread shadow renders behind the interior and floods it with ring color.
            // Focus is indicated solely by the blended border on `Input` above.
            .track_focus(&scope)
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            .capture_any_mouse_down(move |_, _, cx| pointer.read(cx).set(true))
            .on_hover(move |inside, _, cx| hover.write(cx, *inside))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                window.prevent_default();
                // Clicking prefix icon or frame padding focuses the text editor
                // rather than stranding focus on InputBase's outer frame.
                if !click_state.read(cx).focus_handle(cx).is_focused(window) {
                    click_state.update(cx, |state, cx| {
                        state.focus(window, cx);
                    });
                }
            })
            .on_mouse_down_out(move |event: &MouseDownEvent, window, cx| {
                if keep_open
                    .as_ref()
                    .and_then(|slot| slot.get())
                    .is_some_and(|rect| rect.contains(&event.position))
                {
                    return;
                }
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
        secret: false,
        key: None,
        keep_open_bounds: None,
    }
}

/// Masked single-line password/key input with a visibility toggle.
pub(crate) fn secret_input(
    state: &Entity<InputState>,
    label: impl Into<SharedString>,
) -> ManagedInput {
    ManagedInput {
        state: state.clone(),
        label: label.into(),
        search: false,
        secret: true,
        key: None,
        keep_open_bounds: None,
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
        secret: false,
        key: None,
        keep_open_bounds: None,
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
    fn refresh_completes_a_turn_even_when_the_read_finishes_immediately() {
        use super::{refresh_phase, Duration, REFRESH_SPIN_MS};
        let half = Duration::from_millis(REFRESH_SPIN_MS / 2);
        assert_eq!(refresh_phase(half, false), Some(0.5));
        assert_eq!(refresh_phase(half * 2, false), None);
        assert_eq!(refresh_phase(half * 3, true), Some(0.5));
    }

    #[test]
    fn pointer_exit_hides_only_the_pointer_focus_ring() {
        assert!(super::show_ring(true, true, false));
        assert!(!super::show_ring(true, false, false));
        assert!(super::show_ring(true, false, true));
        assert!(!super::show_ring(false, true, true));
    }

    #[test]
    fn heights_form_one_scale() {
        // Page controls and menu items share one height; row controls fit a row.
        assert_eq!(CONTROL_H, MENU_ITEM_H);
        assert!(CONTROL_DENSE_H < TABLE_ROW_H);
        assert_eq!(f32::from(CONTROL_H) - f32::from(CONTROL_DENSE_H), 8.);
    }
}
