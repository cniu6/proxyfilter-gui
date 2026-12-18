//! Who draws the window frame, and the little the app still does for it.
//!
//! The app never paints its own frame when the system offers one:
//!
//! - Windows keeps the native Win32 caption (title, minimize, maximize with
//!   Snap Layouts, close); see `main_window_options`.
//! - Linux asks for server-side decorations. Window managers on X11 and most
//!   Wayland compositors (KDE, Sway, Hyprland, …) then draw the title bar.
//!   Compositors without the xdg-decoration protocol (GNOME's Mutter) refuse,
//!   and only then the app draws a minimal client frame: drag row, caption
//!   buttons, and Root's `window_border` shadow plus resize edges.
//! - macOS keeps its native traffic lights over a transparent title strip.
use super::ProxyFilterApp;
use gpui_kit::*;

/// How the current window is framed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum Chrome {
    /// The system draws the title bar and its buttons (Windows, Linux SSD).
    System,
    /// macOS: native traffic lights float over our transparent title strip.
    Overlay,
    /// Linux fallback when the compositor refuses server-side decorations.
    Client,
}

impl Chrome {
    pub(in crate::ui) fn for_window(window: &Window) -> Self {
        Self::pick(
            cfg!(target_os = "macos"),
            matches!(window.window_decorations(), Decorations::Client { .. }),
        )
    }

    fn pick(macos: bool, client_decorated: bool) -> Self {
        if macos {
            Self::Overlay
        } else if cfg!(target_os = "linux") && client_decorated {
            Self::Client
        } else {
            Self::System
        }
    }

    /// The app's own top row moves the window (the system title bar is
    /// missing or transparent).
    pub(in crate::ui) fn owns_title_row(self) -> bool {
        self != Self::System
    }

    /// The brand sits in the top row only where nothing else names the
    /// window; otherwise it moves to the sidebar header.
    pub(in crate::ui) fn brand_in_title_row(self) -> bool {
        self == Self::Client
    }
}

/// Which of our own caption buttons to draw. Only the Linux client frame
/// fallback draws any: everywhere else the system's own buttons exist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) struct Captions {
    pub min: bool,
    pub max: bool,
    pub close: bool,
}

impl Captions {
    #[cfg(test)]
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

    pub(in crate::ui) fn for_window(window: &Window) -> Self {
        let controls = window.window_controls();
        Self::pick(
            Chrome::for_window(window),
            controls.minimize,
            controls.maximize,
        )
    }

    fn pick(chrome: Chrome, can_min: bool, can_max: bool) -> Self {
        if chrome != Chrome::Client {
            return Self::NONE;
        }
        Self {
            min: can_min,
            max: can_max,
            close: true,
        }
    }
}

/// A view whose top row can move the window keeps one flag between the press
/// and the first motion.
pub(in crate::ui) trait TitleDrag: 'static {
    fn title_drag(&mut self) -> &mut bool;
}

impl TitleDrag for ProxyFilterApp {
    fn title_drag(&mut self) -> &mut bool {
        &mut self.title_drag
    }
}

/// Make the top row move the window where the system title bar is missing or
/// transparent: arm on press, start the system move on the first motion so a
/// double click can still zoom, and offer the window menu on right click.
/// Interactive children stop propagation on mouse down, so presses on them
/// never reach this row. Under a system title bar the row is left alone.
pub(in crate::ui) fn drag_row<V: TitleDrag>(
    row: Stateful<Div>,
    chrome: Chrome,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    use gpui_kit::component::InteractiveElementExt as _;
    if !chrome.owns_title_row() {
        return row;
    }
    let row = row
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, _| *this.title_drag() = true),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _, _, _| *this.title_drag() = false),
        )
        .on_mouse_down_out(cx.listener(|this, _, _, _| *this.title_drag() = false))
        .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, window, _| {
            if std::mem::take(this.title_drag()) {
                window.start_window_move();
            }
        }));
    #[cfg(target_os = "macos")]
    let row = row.on_double_click(|_, window, _| window.titlebar_double_click());
    #[cfg(not(target_os = "macos"))]
    let row = row
        .on_double_click(|_, window, _| window.zoom_window())
        .on_mouse_down(MouseButton::Right, |event, window, _| {
            window.show_window_menu(event.position);
        });
    row
}

/// Give one of the client-frame caption buttons its action.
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
        WindowControlArea::Drag => return button,
    };
    button
        .tab_index(0)
        .role(Role::Button)
        .aria_label(label)
        .focus_visible(|s| s.border_2())
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(move |_, window, cx| {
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
    use super::{Captions, Chrome};

    #[test]
    fn our_buttons_only_fill_in_for_a_missing_system_frame() {
        assert_eq!(Captions::pick(Chrome::System, true, true), Captions::NONE);
        assert_eq!(Captions::pick(Chrome::Overlay, true, true), Captions::NONE);
        assert_eq!(Captions::pick(Chrome::Client, true, true), Captions::ALL);
        let tiling = Captions::pick(Chrome::Client, false, false);
        assert!(!tiling.min && !tiling.max && tiling.close);
    }

    #[test]
    fn chrome_follows_platform_and_granted_decorations() {
        assert_eq!(Chrome::pick(true, false), Chrome::Overlay);
        assert_eq!(Chrome::pick(false, false), Chrome::System);
        let fallback = Chrome::pick(false, true);
        if cfg!(target_os = "linux") {
            assert_eq!(fallback, Chrome::Client);
            assert!(fallback.owns_title_row() && fallback.brand_in_title_row());
        } else {
            assert_eq!(fallback, Chrome::System);
        }
        assert!(!Chrome::System.owns_title_row() && !Chrome::System.brand_in_title_row());
        assert!(Chrome::Overlay.owns_title_row() && !Chrome::Overlay.brand_in_title_row());
    }
}
