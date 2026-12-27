//! X11 and Wayland window plumbing GPUI does not expose: window ids,
//! EWMH state atoms, X11 DPI detection and xdg-activation.
use x11rb::connection::Connection;

pub(crate) fn hwnd_of(window: &gpui_kit::Window) -> Option<isize> {
    x11_window_id(window).map(|id| id as isize)
}

fn x11_window_id(window: &gpui_kit::Window) -> Option<u32> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Xcb(handle) => Some(handle.window.get()),
        _ => None,
    }
}

fn x11_connection() -> Option<(x11rb::rust_connection::RustConnection, usize)> {
    x11rb::connect(None).ok()
}

fn intern_atom(
    conn: &x11rb::rust_connection::RustConnection,
    name: &[u8],
) -> Option<x11rb::protocol::xproto::Atom> {
    use x11rb::protocol::xproto::ConnectionExt;
    conn.intern_atom(false, name)
        .ok()?
        .reply()
        .ok()
        .map(|reply| reply.atom)
}

fn root_window(conn: &x11rb::rust_connection::RustConnection, screen: usize) -> Option<u32> {
    conn.setup().roots.get(screen).map(|root| root.root)
}

pub(in crate::system) fn x11_scale_from_screen_dimensions(
    width_px: u32,
    height_px: u32,
    width_mm: u32,
    height_mm: u32,
) -> Option<f32> {
    if width_px == 0 || height_px == 0 || width_mm == 0 || height_mm == 0 {
        return None;
    }
    let ppmm = ((width_px as f64 * height_px as f64) / (width_mm as f64 * height_mm as f64)).sqrt();
    const MM_PER_INCH: f64 = 25.4;
    const BASE_DPI: f64 = 96.0;
    const QUANTIZE_STEP: f64 = 12.0;
    let scale =
        ((ppmm * (QUANTIZE_STEP * MM_PER_INCH / BASE_DPI)).round() / QUANTIZE_STEP).max(1.0);
    (scale <= 20.0).then_some(scale as f32)
}

pub(in crate::system) fn explicit_gdk_scale(value: &str) -> bool {
    matches!(value.trim().parse::<u32>(), Ok(scale) if scale > 0)
}

pub(in crate::system) fn xft_dpi_configured(db: &x11rb::resource_manager::Database) -> bool {
    db.get_value::<f32>("Xft.dpi", "Xft.dpi")
        .ok()
        .flatten()
        .is_some_and(|dpi| {
            let scale = dpi / 96.0;
            scale.is_sign_positive() && scale.is_normal()
        })
}

/// X11 virtual displays often report useful root-screen millimetres while
/// RandR outputs report 0mm; upstream GPUI then falls back to scale 1 and
/// renders tiny on high-resolution desktops. Supply the same quantized DPI
/// scale through GPUI's documented override before the first window/thread
/// is created. An explicit user override always wins.
pub(crate) fn prepare_x11_scale_factor() {
    let forced_x11 = std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v.eq_ignore_ascii_case("x11"))
        || std::env::var("WINIT_UNIX_BACKEND").is_ok_and(|v| v.eq_ignore_ascii_case("x11"));
    if std::env::var_os("GPUI_X11_SCALE_FACTOR").is_some()
        || (!forced_x11 && std::env::var_os("WAYLAND_DISPLAY").is_some())
        || std::env::var_os("DISPLAY").is_none()
    {
        return;
    }
    let Some((conn, screen_num)) = x11_connection() else {
        return;
    };
    let Some(screen) = conn.setup().roots.get(screen_num) else {
        return;
    };
    let Some(scale) = x11_scale_from_screen_dimensions(
        screen.width_in_pixels.into(),
        screen.height_in_pixels.into(),
        screen.width_in_millimeters.into(),
        screen.height_in_millimeters.into(),
    ) else {
        return;
    };
    if scale <= 1.0 {
        return;
    }
    if std::env::var("GDK_SCALE")
        .ok()
        .is_some_and(|value| explicit_gdk_scale(&value))
    {
        return;
    }
    if let Ok(db) = x11rb::resource_manager::new_from_default(&conn) {
        if xft_dpi_configured(&db) {
            return;
        }
    }
    // SAFETY: startup calls this before the Tokio runtime or GPUI create
    // worker threads, so no other thread can concurrently read or write
    // the environment.
    unsafe {
        std::env::set_var("GPUI_X11_SCALE_FACTOR", scale.to_string());
    }
}

pub(crate) fn is_wayland_window(window: &gpui_kit::Window) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    HasWindowHandle::window_handle(window)
        .is_ok_and(|handle| matches!(handle.as_raw(), RawWindowHandle::Wayland(_)))
}

/// Activate a Wayland surface with the token supplied by the tray host.
/// xdg-shell offers no unminimize request, while xdg-activation is the
/// compositor-approved path for a user-directed tray activation. GPUI owns
/// the display and surface; this borrows both handles synchronously and
/// creates no rendering objects.
pub(crate) fn activate_wayland_window_with_token(window: &gpui_kit::Window, token: &str) -> bool {
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
    use wayland_client::backend::{Backend, ObjectId};
    use wayland_client::globals::{registry_queue_init, GlobalListContents};
    use wayland_client::protocol::{wl_registry, wl_surface};
    use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
    use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;

    if token.is_empty() || std::env::var_os("WAYLAND_DISPLAY").is_none() {
        return false;
    }
    let raw_window = HasWindowHandle::window_handle(window).ok();
    let raw_display = HasDisplayHandle::display_handle(window).ok();
    let (Some(raw_window), Some(raw_display)) = (raw_window, raw_display) else {
        return false;
    };
    let (RawWindowHandle::Wayland(surface), RawDisplayHandle::Wayland(display)) =
        (raw_window.as_raw(), raw_display.as_raw())
    else {
        return false;
    };

    struct ActivationState;
    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for ActivationState {
        fn event(
            _: &mut Self,
            _: &wl_registry::WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
    impl Dispatch<XdgActivationV1, ()> for ActivationState {
        fn event(
            _: &mut Self,
            _: &XdgActivationV1,
            _: <XdgActivationV1 as Proxy>::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    // SAFETY: both handles come from GPUI's live Wayland window on the UI
    // thread. `from_foreign_display` does not take ownership of the display;
    // the surface ObjectId is only passed as an argument and is never destroyed
    // or used for events here.
    let result = unsafe {
        let backend = Backend::from_foreign_display(display.display.as_ptr().cast());
        let connection = Connection::from_backend(backend);
        let surface_id = ObjectId::from_ptr(
            wl_surface::WlSurface::interface(),
            surface.surface.as_ptr().cast(),
        );
        surface_id.map(|surface_id| (connection, surface_id))
    };
    let Ok((connection, surface_id)) = result else {
        return false;
    };
    let Ok(surface) = wl_surface::WlSurface::from_id(&connection, surface_id) else {
        return false;
    };
    let Ok((globals, queue)) = registry_queue_init::<ActivationState>(&connection) else {
        return false;
    };
    let Ok(activation) = globals.bind::<XdgActivationV1, _, _>(&queue.handle(), 1..=1, ()) else {
        return false;
    };
    activation.activate(token.to_owned(), &surface);
    connection.flush().is_ok()
}

/// Map and activate an X11 window. Source indication 2 is the user-directed
/// activation form used by panels and tray menus; KWin often ignores
/// source 1 when the target is minimized in the background.
pub(crate) fn show_hwnd(hwnd: isize) {
    use x11rb::protocol::xproto::{ClientMessageEvent, ConnectionExt, EventMask, Time};
    let Some((conn, screen)) = x11_connection() else {
        return;
    };
    let window = hwnd as u32;
    let _ = conn.map_window(window);
    let Some(root) = root_window(&conn, screen) else {
        return;
    };
    let Some(active) = intern_atom(&conn, b"_NET_ACTIVE_WINDOW") else {
        let _ = conn.flush();
        return;
    };
    let message =
        ClientMessageEvent::new(32, window, active, [2, Time::CURRENT_TIME.into(), 0, 0, 0]);
    let _ = conn.send_event(
        false,
        root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        message,
    );
    // Round-trip so the short-lived connection cannot close before the
    // server has processed the event.
    if let Ok(cookie) = conn.get_input_focus() {
        let _ = cookie.reply();
    }
    let _ = conn.flush();
}

fn set_wm_state_atom(hwnd: isize, atom_name: &[u8], enabled: bool) {
    use x11rb::protocol::xproto::{ClientMessageEvent, ConnectionExt, EventMask};
    let Some((conn, screen)) = x11_connection() else {
        return;
    };
    let Some(root) = root_window(&conn, screen) else {
        return;
    };
    let (Some(state), Some(target)) = (
        intern_atom(&conn, b"_NET_WM_STATE"),
        intern_atom(&conn, atom_name),
    ) else {
        return;
    };
    let action = if enabled { 1 } else { 0 };
    let message = ClientMessageEvent::new(32, hwnd as u32, state, [action, target, 0, 0, 0]);
    let _ = conn.send_event(
        false,
        root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        message,
    );
    // Round-trip so the short-lived connection cannot close before the
    // server has processed the event.
    if let Ok(cookie) = conn.get_input_focus() {
        let _ = cookie.reply();
    }
    let _ = conn.flush();
}

pub(crate) fn set_window_above(hwnd: isize, above: bool) {
    set_wm_state_atom(hwnd, b"_NET_WM_STATE_ABOVE", above);
}

pub(crate) fn set_window_skip_taskbar(hwnd: isize, skip: bool) {
    set_wm_state_atom(hwnd, b"_NET_WM_STATE_SKIP_TASKBAR", skip);
}

/// Put a rebuilt X11 window back where the old one was. Window managers
/// place a new window themselves and ignore the position asked at creation,
/// so it is asked again once the window is mapped.
pub(crate) fn restore_placement(window: &gpui_kit::Window, placement: gpui_kit::WindowBounds) {
    use gpui_kit::WindowBounds;
    use x11rb::protocol::xproto::{ClientMessageEvent, ConnectionExt, EventMask};
    let Some(id) = x11_window_id(window) else {
        return;
    };
    let bounds = match placement {
        WindowBounds::Windowed(bounds) => bounds,
        WindowBounds::Maximized(_) => {
            set_wm_state_atom(id as isize, b"_NET_WM_STATE_MAXIMIZED_VERT", true);
            set_wm_state_atom(id as isize, b"_NET_WM_STATE_MAXIMIZED_HORZ", true);
            return;
        }
        WindowBounds::Fullscreen(_) => {
            set_wm_state_atom(id as isize, b"_NET_WM_STATE_FULLSCREEN", true);
            return;
        }
    };
    let Some((conn, screen)) = x11_connection() else {
        return;
    };
    let Some(root) = root_window(&conn, screen) else {
        return;
    };
    let Some(move_resize) = intern_atom(&conn, b"_NET_MOVERESIZE_WINDOW") else {
        return;
    };
    // A place on the screen, so without the zoom the window's scale includes.
    let scale = window.scale_factor() / crate::ui::zoom::factor();
    let device = |value: gpui_kit::Pixels| (f32::from(value) * scale).round() as i32;
    // Static gravity, x and y given, sent on the user's behalf.
    const FLAGS: u32 = 10 | (1 << 8) | (1 << 9) | (2 << 12);
    let message = ClientMessageEvent::new(
        32,
        id,
        move_resize,
        [
            FLAGS,
            device(bounds.origin.x) as u32,
            device(bounds.origin.y) as u32,
            0,
            0,
        ],
    );
    let _ = conn.send_event(
        false,
        root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        message,
    );
    // Round-trip so the short-lived connection cannot close before the
    // server has processed the event.
    if let Ok(cookie) = conn.get_input_focus() {
        let _ = cookie.reply();
    }
    let _ = conn.flush();
}

pub(crate) fn is_window_hidden_or_minimized(window: &gpui_kit::Window) -> bool {
    !window.is_visible()
}

/// Remove the X11 window manager's frame so the app's own title bar is the
/// only one.
///
/// GPUI asks for client-side decorations only where a compositor and
/// `_GTK_FRAME_EXTENTS` are present (GNOME, KDE, Xfce with its compositor);
/// elsewhere (Openbox, Fluxbox, i3, or any X11 session without a
/// compositor) it keeps the window manager's frame. Chromium, VS Code and
/// winit's `with_decorations(false)` handle the same case with the Motif
/// hint that asks for no decorations, then draw a square frame themselves.
/// GPUI has already mapped the window, so it is unmapped and mapped again for
/// the window manager to read the new hint.
pub(crate) fn drop_x11_wm_frame(window: &gpui_kit::Window) -> bool {
    use x11rb::protocol::xproto::{ConnectionExt, MapState, PropMode};
    use x11rb::wrapper::ConnectionExt as _;
    let Some(id) = x11_window_id(window) else {
        return false;
    };
    let Some((conn, _)) = x11_connection() else {
        return false;
    };
    let Some(motif) = intern_atom(&conn, b"_MOTIF_WM_HINTS") else {
        return false;
    };
    // flags = MWM_HINTS_DECORATIONS, decorations = none.
    const NO_DECORATIONS: [u32; 5] = [1 << 1, 0, 0, 0, 0];
    let set = conn
        .change_property32(PropMode::REPLACE, id, motif, motif, &NO_DECORATIONS)
        .ok()
        .and_then(|cookie| cookie.check().ok());
    if set.is_none() {
        return false;
    }
    let mapped = conn
        .get_window_attributes(id)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .is_some_and(|attributes| attributes.map_state != MapState::UNMAPPED);
    if mapped {
        let _ = conn.unmap_window(id);
        let _ = conn.map_window(id);
    }
    conn.sync().is_ok()
}
