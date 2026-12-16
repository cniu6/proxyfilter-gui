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
pub(in crate::ui) struct Captions {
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

    /// Which caption set the platform already provides natively decides what we
    /// draw. macOS always has its traffic lights (our custom buttons would be
    /// dead duplicates: `WindowControlArea` hit testing only exists in the
    /// Windows backend). On Linux, draw our buttons only when we draw the frame:
    /// under server-side decorations the window manager already shows its own set.
    pub(in crate::ui) fn for_window(window: &Window) -> Self {
        if cfg!(target_os = "macos") {
            return Self::NONE;
        }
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
///
/// macOS needs the same manual wiring: the frame asks AppKit to leave the
/// drag to the app (`app_owns_titlebar_drag` in `main.rs`), and double click
/// follows the system preference (zoom or minimize).
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn drag_row(row: Stateful<Div>, cx: &mut Context<ProxyFilterApp>) -> Stateful<Div> {
    use gpui_kit::component::InteractiveElementExt as _;
    let row = row
        .on_mouse_down(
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
        }));
    #[cfg(target_os = "linux")]
    let row = row
        .on_double_click(|_, window, _| window.zoom_window())
        .on_mouse_down(MouseButton::Right, |event, window, _| {
            if matches!(window.window_decorations(), Decorations::Client { .. }) {
                window.show_window_menu(event.position);
            }
        });
    #[cfg(target_os = "macos")]
    let row = row.on_double_click(|_, window, _| window.titlebar_double_click());
    row
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) fn drag_row(row: Stateful<Div>, _: &mut Context<ProxyFilterApp>) -> Stateful<Div> {
    row
}

/// Give a caption button its action. Windows keeps the native hit test
/// (Snap Layouts on maximize); Linux runs the action on click.
pub(in crate::ui) fn caption_action(
    button: Stateful<Div>,
    area: WindowControlArea,
) -> Stateful<Div> {
    caption_action_impl(button, area, None)
}

/// Caption action for the primary app window, whose close button can hide to
/// the tray instead of closing.
pub(super) fn app_caption_action(
    button: Stateful<Div>,
    area: WindowControlArea,
    app: &Entity<ProxyFilterApp>,
) -> Stateful<Div> {
    caption_action_impl(button, area, Some(app.clone()))
}

fn caption_action_impl(
    button: Stateful<Div>,
    area: WindowControlArea,
    app: Option<Entity<ProxyFilterApp>>,
) -> Stateful<Div> {
    let label = match area {
        WindowControlArea::Min => crate::i18n::shell::caption_minimize(),
        WindowControlArea::Max => crate::i18n::shell::caption_maximize(),
        WindowControlArea::Close => crate::i18n::shell::caption_close(),
        WindowControlArea::Drag => return button.window_control_area(area),
    };
    button
        .window_control_area(area)
        .tab_index(0)
        .role(Role::Button)
        .aria_label(label)
        .focus_visible(|s| s.border_2())
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            if !cfg!(target_os = "linux") {
                return;
            }
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(move |event, window, cx| {
            if !cfg!(target_os = "linux") && !event.is_keyboard() {
                return;
            }
            cx.stop_propagation();
            match area {
                WindowControlArea::Min => window.minimize_window(),
                WindowControlArea::Max => window.zoom_window(),
                WindowControlArea::Close => {
                    let remove = match &app {
                        Some(app) => app.update(cx, |app, cx| app.close_window_or_tray(window, cx)),
                        None => true,
                    };
                    if remove {
                        window.remove_window();
                    }
                }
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
