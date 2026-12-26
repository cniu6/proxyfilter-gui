//! Who draws the window frame.
//!
//! The app draws its own title bar on every system, the way Zed and other
//! GPUI apps do:
//!
//! - Windows: our title row and caption buttons. Each button carries a
//!   `WindowControlArea`, so Win32 hit testing still gives the system
//!   behaviour (Snap Layouts on hover over maximize, drag, double click to
//!   maximize, edge resizing by DWM).
//! - Linux: client-side decorations by default. Root's `window_border` adds
//!   the shadow and the resize edges, and our buttons move, zoom, minimize
//!   and close the window. Settings can hand the frame back to the window
//!   manager (`UiPrefs::system_frame`); the app then draws no buttons.
//!   X11 without a compositor (or with a window manager that lacks
//!   `_GTK_FRAME_EXTENTS`) gets no client-side decorations from GPUI, so we
//!   ask the window manager to drop its frame and draw a square one with our
//!   own resize edges ([`claim_x11_frame`], [`square_frame`]). A Wayland
//!   compositor that insists on server-side decorations is followed.
//! - macOS: our title row with the system traffic lights inside it. AppKit
//!   gives no hit-test hook for custom buttons, and the traffic lights carry
//!   full screen, tiling and the window menu, so they stay.
use super::ProxyFilterApp;
use gpui_kit::component::theme::ActiveTheme;
use gpui_kit::*;

/// How the current window is framed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum Chrome {
    /// Linux with the window manager's frame (user setting or forced).
    System,
    /// macOS: our title row, the system traffic lights inside it.
    Overlay,
    /// Windows, and Linux client-side decorations: we draw everything.
    Client,
}

/// Set once the X11 window manager agreed to drop its frame; every window
/// on the same display behaves the same way.
static SQUARE_FRAME: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn square_frame_active() -> bool {
    SQUARE_FRAME.load(std::sync::atomic::Ordering::Relaxed)
}

/// Called right after a window opens. Where GPUI kept the X11 window
/// manager's frame although the user wants ours, remove that frame.
#[cfg(target_os = "linux")]
pub(crate) fn claim_x11_frame(window: &Window, system_frame: bool) {
    if system_frame || !matches!(window.window_decorations(), Decorations::Server) {
        return;
    }
    if crate::system::drop_x11_wm_frame(window) {
        SQUARE_FRAME.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The square frame drawn where the X11 window manager dropped its own: a
/// hairline border and resize edges, as `window_border` does for client-side
/// decorations. Nothing while maximized or full screen.
pub(in crate::ui) fn square_frame(window: &Window, cx: &App) -> Option<AnyElement> {
    if !square_frame_active()
        || !matches!(window.window_decorations(), Decorations::Server)
        || window.is_maximized()
        || window.is_fullscreen()
    {
        return None;
    }
    const BAND: Pixels = px(5.0);
    const CORNER: Pixels = px(12.0);
    let edge = |id: &'static str, edge: ResizeEdge, cursor: CursorStyle| {
        div().id(id).absolute().cursor(cursor).on_mouse_down(
            MouseButton::Left,
            move |_, window, cx| {
                cx.stop_propagation();
                window.start_window_resize(edge);
            },
        )
    };
    Some(
        div()
            .absolute()
            .inset_0()
            .border_1()
            .border_color(cx.theme().window_border)
            .child(
                edge("resize-top", ResizeEdge::Top, CursorStyle::ResizeUpDown)
                    .top_0()
                    .left(CORNER)
                    .right(CORNER)
                    .h(BAND),
            )
            .child(
                edge(
                    "resize-bottom",
                    ResizeEdge::Bottom,
                    CursorStyle::ResizeUpDown,
                )
                .bottom_0()
                .left(CORNER)
                .right(CORNER)
                .h(BAND),
            )
            .child(
                edge(
                    "resize-left",
                    ResizeEdge::Left,
                    CursorStyle::ResizeLeftRight,
                )
                .left_0()
                .top(CORNER)
                .bottom(CORNER)
                .w(BAND),
            )
            .child(
                edge(
                    "resize-right",
                    ResizeEdge::Right,
                    CursorStyle::ResizeLeftRight,
                )
                .right_0()
                .top(CORNER)
                .bottom(CORNER)
                .w(BAND),
            )
            .child(
                edge(
                    "resize-top-left",
                    ResizeEdge::TopLeft,
                    CursorStyle::ResizeUpLeftDownRight,
                )
                .top_0()
                .left_0()
                .size(CORNER),
            )
            .child(
                edge(
                    "resize-top-right",
                    ResizeEdge::TopRight,
                    CursorStyle::ResizeUpRightDownLeft,
                )
                .top_0()
                .right_0()
                .size(CORNER),
            )
            .child(
                edge(
                    "resize-bottom-left",
                    ResizeEdge::BottomLeft,
                    CursorStyle::ResizeUpRightDownLeft,
                )
                .bottom_0()
                .left_0()
                .size(CORNER),
            )
            .child(
                edge(
                    "resize-bottom-right",
                    ResizeEdge::BottomRight,
                    CursorStyle::ResizeUpLeftDownRight,
                )
                .bottom_0()
                .right_0()
                .size(CORNER),
            )
            .into_any_element(),
    )
}

impl Chrome {
    pub(in crate::ui) fn for_window(window: &Window) -> Self {
        // A browser has no frame of ours to report; the page draws the top
        // row the way the window usually does.
        if cfg!(target_arch = "wasm32") {
            return Self::Client;
        }
        let decorations = window.window_decorations();
        Self::pick(
            Platform::current(),
            matches!(decorations, Decorations::Client { .. })
                || (matches!(decorations, Decorations::Server) && square_frame_active()),
        )
    }

    fn pick(platform: Platform, client_decorated: bool) -> Self {
        match platform {
            Platform::MacOs => Self::Overlay,
            Platform::Windows => Self::Client,
            Platform::Linux if client_decorated => Self::Client,
            Platform::Linux => Self::System,
        }
    }

    /// Our top row moves the window (no system title bar above it).
    pub(in crate::ui) fn owns_title_row(self) -> bool {
        self != Self::System
    }

    /// The brand sits in the top row only where nothing else names the
    /// window; otherwise it moves to the sidebar header.
    pub(in crate::ui) fn brand_in_title_row(self) -> bool {
        self == Self::Client
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Platform {
    Windows,
    MacOs,
    Linux,
}

impl Platform {
    fn current() -> Self {
        if crate::core::os_is("windows") {
            Self::Windows
        } else if crate::core::os_is("macos") {
            Self::MacOs
        } else {
            Self::Linux
        }
    }
}

/// The decorations a new Linux window asks for: ours unless the user
/// handed the frame to the window manager.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn requested_decorations(system_frame: bool) -> WindowDecorations {
    if system_frame {
        WindowDecorations::Server
    } else {
        WindowDecorations::Client
    }
}

/// Which of our own caption buttons to draw: all of them wherever we draw
/// the frame, none under the macOS traffic lights or a window manager frame.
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
        // The browser has its own close and size buttons.
        if cfg!(target_arch = "wasm32") {
            return Self::NONE;
        }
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

/// Make our top row move the window. Windows marks it as a caption area for
/// Win32 hit testing (children with their own hitboxes stay clickable).
/// Elsewhere: arm on press, start the system move on the first motion so a
/// double click can still zoom, and offer the window menu on right click.
/// Interactive children stop propagation on mouse down, so presses on them
/// never reach this row. Under a window manager frame the row is left alone.
pub(in crate::ui) fn drag_row<V: TitleDrag>(
    row: Stateful<Div>,
    chrome: Chrome,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    use gpui_kit::component::InteractiveElementExt as _;
    if !chrome.owns_title_row() {
        return row;
    }
    if crate::core::os_is("windows") {
        return row.window_control_area(WindowControlArea::Drag);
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

/// Give one of our caption buttons its action. Windows leaves pointer clicks
/// to the native hit test (Snap Layouts, system close path) and only handles
/// the keyboard; Linux runs the action itself. `maximized` picks the screen
/// reader label of the maximize button ("Maximize" or "Restore").
pub(in crate::ui) fn caption_action(
    button: Stateful<Div>,
    area: WindowControlArea,
    maximized: bool,
) -> Stateful<Div> {
    caption_action_impl(button, area, None, maximized)
}

/// Caption action for the primary app window, whose close button can hide to
/// the tray instead of closing.
pub(super) fn app_caption_action(
    button: Stateful<Div>,
    area: WindowControlArea,
    app: &Entity<ProxyFilterApp>,
    maximized: bool,
) -> Stateful<Div> {
    caption_action_impl(button, area, Some(app.clone()), maximized)
}

fn caption_action_impl(
    button: Stateful<Div>,
    area: WindowControlArea,
    app: Option<Entity<ProxyFilterApp>>,
    maximized: bool,
) -> Stateful<Div> {
    let label = match area {
        WindowControlArea::Min => crate::i18n::shell::caption_minimize(),
        WindowControlArea::Max if maximized => crate::i18n::shell::caption_restore(),
        WindowControlArea::Max => crate::i18n::shell::caption_maximize(),
        WindowControlArea::Close => crate::i18n::shell::caption_close(),
        WindowControlArea::Drag => return button.window_control_area(area),
    };
    let native = crate::core::os_is("windows");
    button
        .window_control_area(area)
        .tab_index(0)
        .role(Role::Button)
        .aria_label(label)
        .focus_visible(|s| s.border_2())
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            if native {
                return;
            }
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(move |event, window, cx| {
            if native && !event.is_keyboard() {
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
    use super::{Captions, Chrome, Platform};

    #[test]
    fn we_draw_the_buttons_wherever_we_draw_the_frame() {
        assert_eq!(Captions::pick(Chrome::Client, true, true), Captions::ALL);
        assert_eq!(Captions::pick(Chrome::System, true, true), Captions::NONE);
        assert_eq!(Captions::pick(Chrome::Overlay, true, true), Captions::NONE);
        let tiling = Captions::pick(Chrome::Client, false, false);
        assert!(!tiling.min && !tiling.max && tiling.close);
    }

    #[test]
    fn chrome_defaults_to_our_own_frame() {
        assert_eq!(Chrome::pick(Platform::Windows, false), Chrome::Client);
        assert_eq!(Chrome::pick(Platform::Linux, true), Chrome::Client);
        assert_eq!(Chrome::pick(Platform::Linux, false), Chrome::System);
        assert_eq!(Chrome::pick(Platform::MacOs, false), Chrome::Overlay);
        assert!(Chrome::Client.owns_title_row() && Chrome::Client.brand_in_title_row());
        assert!(Chrome::Overlay.owns_title_row() && !Chrome::Overlay.brand_in_title_row());
        assert!(!Chrome::System.owns_title_row());
    }

    #[test]
    fn the_setting_picks_who_draws_the_linux_frame() {
        use gpui_kit::WindowDecorations;
        assert!(matches!(
            super::requested_decorations(false),
            WindowDecorations::Client
        ));
        assert!(matches!(
            super::requested_decorations(true),
            WindowDecorations::Server
        ));
    }
}
