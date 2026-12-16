//! Window frame behaviour shared by the titlebar.
//!
//! Windows hands dragging and the caption buttons to the system through
//! `WindowControlArea` hit testing. Linux has no such hook: the window asks
//! for client-side decorations (see `main.rs`), and this module moves,
//! zooms, minimizes and closes the window itself. Root's `window_border`
//! adds the shadow and the resize edges once the compositor grants client
//! decorations.
use super::ProxyFilterApp;
use gpui_kit::*;

/// Which of our own caption buttons to draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Captions {
    pub min: bool,
    pub max: bool,
    pub close: bool,
}

impl Captions {
    const ALL: Self = Self {
        min: true,
        max: true,
        close: true,
    };
    const NONE: Self = Self {
        min: false,
        max: false,
        close: false,
    };

    /// On Linux, draw our buttons only when we draw the frame. Under
    /// server-side decorations (X11 without a compositor, or a compositor
    /// that insists) the window manager already shows its own set.
    pub(super) fn for_window(window: &Window) -> Self {
        if cfg!(target_os = "linux") {
            let controls = window.window_controls();
            Self::pick(
                matches!(window.window_decorations(), Decorations::Client { .. }),
                controls.minimize,
                controls.maximize,
            )
        } else {
            Self::ALL
        }
    }

    fn pick(client_drawn: bool, can_min: bool, can_max: bool) -> Self {
        if !client_drawn {
            return Self::NONE;
        }
        Self {
            min: can_min,
            max: can_max,
            close: true,
        }
    }
}

/// Make the titlebar row move the window on Linux: arm on press, start the
/// system move on the first motion so a double click can still zoom, and
/// offer the window menu on right click. Interactive children stop
/// propagation on mouse down, so presses on them never reach this row.
#[cfg(target_os = "linux")]
pub(super) fn drag_row(row: Stateful<Div>, cx: &mut Context<ProxyFilterApp>) -> Stateful<Div> {
    use gpui_kit::component::InteractiveElementExt as _;
    row.on_mouse_down(
        MouseButton::Left,
        cx.listener(|this, _, _, _| this.title_drag = true),
    )
    .on_mouse_up(
        MouseButton::Left,
        cx.listener(|this, _, _, _| this.title_drag = false),
    )
    .on_mouse_down_out(cx.listener(|this, _, _, _| this.title_drag = false))
    .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, window, _| {
        if this.title_drag {
            this.title_drag = false;
            window.start_window_move();
        }
    }))
    .on_double_click(|_, window, _| window.zoom_window())
    .on_mouse_down(MouseButton::Right, |event, window, _| {
        if matches!(window.window_decorations(), Decorations::Client { .. }) {
            window.show_window_menu(event.position);
        }
    })
}

#[cfg(not(target_os = "linux"))]
pub(super) fn drag_row(row: Stateful<Div>, _: &mut Context<ProxyFilterApp>) -> Stateful<Div> {
    row
}

/// Give a caption button its action. Windows keeps the native hit test
/// (Snap Layouts on maximize); Linux runs the action on click.
pub(super) fn caption_action(button: Stateful<Div>, area: WindowControlArea) -> Stateful<Div> {
    let button = button.window_control_area(area);
    if !cfg!(target_os = "linux") {
        return button;
    }
    button
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            match area {
                WindowControlArea::Min => window.minimize_window(),
                WindowControlArea::Max => window.zoom_window(),
                // The tray is Windows-only, so closing on Linux always quits.
                WindowControlArea::Close => window.remove_window(),
                WindowControlArea::Drag => {}
            }
        })
}

#[cfg(test)]
mod tests {
    use super::Captions;

    #[test]
    fn our_buttons_follow_who_draws_the_frame() {
        assert_eq!(Captions::pick(false, true, true), Captions::NONE);
        assert_eq!(Captions::pick(true, true, true), Captions::ALL);
        let tiling = Captions::pick(true, false, false);
        assert!(!tiling.min && !tiling.max && tiling.close);
    }
}
