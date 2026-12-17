//! Small OS integrations the desktop shell needs: starting at sign-in
//! (Windows `Run` key, Linux XDG autostart, macOS LaunchAgent), checking
//! privilege, showing/hiding the window and giving idle memory back.
use std::io;
use std::path::Path;

/// Name of the per-user `Run` value. The installer writes the same name, so
/// the installer and the Settings switch always describe one entry.
#[cfg(windows)]
pub(crate) const AUTOSTART_VALUE: &str = "ProxyFilterGUI";

/// The command Windows runs at sign-in. `--minimized` keeps the window out of
/// the way; `--data-dir` is repeated only when this run uses a custom folder.
#[cfg(windows)]
pub(crate) fn autostart_command(exe: &Path, data_dir: Option<&Path>) -> String {
    let mut line = format!("\"{}\" --minimized", exe.display());
    if let Some(dir) = data_dir {
        line.push_str(&format!(" --data-dir \"{}\"", dir.display()));
    }
    line
}

/// The default data folder needs no flag; any other one must be named.
pub(crate) fn custom_data_dir(data_dir: &Path) -> Option<&Path> {
    (crate::core::cli::default_data_dir() != data_dir).then_some(data_dir)
}

/// One argument of a freedesktop `Exec=` line: quoted when needed, with the
/// reserved characters escaped and `%` doubled so it is never a field code.
#[cfg_attr(not(any(test, target_os = "linux")), allow(dead_code))]
pub(crate) fn desktop_exec_arg(arg: &str) -> String {
    let plain = !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=:+,@".contains(c));
    let arg = arg.replace('%', "%%");
    if plain {
        return arg;
    }
    let mut out = String::from("\"");
    for c in arg.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// The program and arguments started at sign-in on Linux and macOS.
#[cfg_attr(not(any(test, unix)), allow(dead_code))]
pub(crate) fn autostart_args(exe: &Path, data_dir: Option<&Path>) -> Vec<String> {
    let mut args = vec![exe.display().to_string(), "--minimized".to_owned()];
    if let Some(dir) = data_dir {
        args.push("--data-dir".to_owned());
        args.push(dir.display().to_string());
    }
    args
}

/// `~/.config/autostart/proxyfilter-gui.desktop` contents.
#[cfg_attr(not(any(test, target_os = "linux")), allow(dead_code))]
pub(crate) fn desktop_entry(args: &[String]) -> String {
    let exec: Vec<String> = args.iter().map(|a| desktop_exec_arg(a)).collect();
    format!(
        "[Desktop Entry]\nType=Application\nName=ProxyFilterGUI\nExec={}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
        exec.join(" ")
    )
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// `~/Library/LaunchAgents/<label>.plist` contents.
#[cfg_attr(not(any(test, target_os = "macos")), allow(dead_code))]
pub(crate) fn launch_agent_plist(label: &str, args: &[String]) -> String {
    let items: String = args
        .iter()
        .map(|a| format!("        <string>{}</string>\n", xml_escape(a)))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n<dict>\n    <key>Label</key>\n    <string>{}</string>\n\
    <key>ProgramArguments</key>\n    <array>\n{items}    </array>\n\
    <key>RunAtLoad</key>\n    <true/>\n</dict>\n</plist>\n",
        xml_escape(label)
    )
}

#[cfg(windows)]
mod imp {
    use super::{autostart_command, custom_data_dir, AUTOSTART_VALUE};
    use crate::wide;
    use std::io;
    use std::path::Path;
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HANDLE,
    };
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Memory::{GetProcessHeap, HeapCompact};
    use windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
        HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    #[cfg(feature = "desktop")]
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow, SW_HIDE, SW_RESTORE, SW_SHOW,
    };

    const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

    struct Key(HKEY);

    impl Key {
        fn open(access: u32) -> io::Result<Self> {
            let mut key: HKEY = std::ptr::null_mut();
            let path = wide(RUN_KEY);
            // SAFETY: `path` is NUL-terminated and `key` is a valid out pointer.
            let status =
                unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, access, &mut key) };
            if status == ERROR_SUCCESS {
                Ok(Self(key))
            } else {
                Err(io::Error::from_raw_os_error(status as i32))
            }
        }
    }

    impl Drop for Key {
        fn drop(&mut self) {
            // SAFETY: the handle came from a successful `RegOpenKeyExW`.
            unsafe { RegCloseKey(self.0) };
        }
    }

    pub(crate) fn autostart_enabled() -> bool {
        let Ok(key) = Key::open(KEY_QUERY_VALUE) else {
            return false;
        };
        let name = wide(AUTOSTART_VALUE);
        let mut size = 0u32;
        // SAFETY: a null data pointer queries existence and size only.
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                name.as_ptr(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut size,
            )
        };
        status == ERROR_SUCCESS
    }

    pub(crate) fn set_autostart(enabled: bool, data_dir: &Path) -> io::Result<()> {
        let key = Key::open(KEY_SET_VALUE)?;
        let name = wide(AUTOSTART_VALUE);
        if enabled {
            let exe = std::env::current_exe()?;
            let command = wide(&autostart_command(&exe, custom_data_dir(data_dir)));
            // SAFETY: `command` ends with NUL and counts UTF-16 code units.
            let status = unsafe {
                RegSetValueExW(
                    key.0,
                    name.as_ptr(),
                    0,
                    REG_SZ,
                    command.as_ptr().cast(),
                    (command.len() * 2) as u32,
                )
            };
            if status != ERROR_SUCCESS {
                return Err(io::Error::from_raw_os_error(status as i32));
            }
            return Ok(());
        }
        // SAFETY: deleting an absent value keeps the desired off state.
        let status = unsafe { RegDeleteValueW(key.0, name.as_ptr()) };
        match status {
            ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
            other => Err(io::Error::from_raw_os_error(other as i32)),
        }
    }

    pub(crate) fn is_elevated() -> bool {
        let mut token: HANDLE = std::ptr::null_mut();
        // SAFETY: current process handle is valid and `token` receives an owned token handle.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut len = 0u32;
        // SAFETY: buffer matches `TOKEN_ELEVATION` size and token handle is closed right after.
        let ok = unsafe {
            GetTokenInformation(
                token,
                TokenElevation,
                (&mut elevation as *mut TOKEN_ELEVATION).cast(),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut len,
            )
        };
        unsafe { CloseHandle(token) };
        ok != 0 && elevation.TokenIsElevated != 0
    }

    pub(crate) fn supports_memory_trim() -> bool {
        true
    }

    /// Ask Windows to coalesce free heap blocks and page out unused pages.
    pub(crate) fn trim_working_set() {
        // SAFETY: process pseudo handle and default heap handle are valid for the caller.
        unsafe {
            let heap = GetProcessHeap();
            if !heap.is_null() {
                HeapCompact(heap, 0);
            }
            K32EmptyWorkingSet(GetCurrentProcess());
        }
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn hwnd_of(window: &gpui_kit::Window) -> Option<isize> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
            _ => None,
        }
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn hide_hwnd(hwnd: isize) {
        if hwnd == 0 {
            return;
        }
        // SAFETY: `hwnd` was read from `raw_window_handle`.
        unsafe { ShowWindow(hwnd as _, SW_HIDE) };
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn show_hwnd(hwnd: isize) {
        if hwnd == 0 {
            return;
        }
        // SAFETY: restore if minimized, then unhide and bring to the front.
        unsafe {
            if IsIconic(hwnd as _) != 0 {
                ShowWindow(hwnd as _, SW_RESTORE);
            } else {
                ShowWindow(hwnd as _, SW_SHOW);
            }
            SetForegroundWindow(hwnd as _);
        }
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn is_window_hidden_or_minimized(window: &gpui_kit::Window) -> bool {
        let Some(hwnd) = hwnd_of(window) else {
            return false;
        };
        // SAFETY: `IsWindowVisible` / `IsIconic` accept any valid or stale HWND safely.
        unsafe { IsWindowVisible(hwnd as _) == 0 || IsIconic(hwnd as _) != 0 }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::io;
    use std::path::{Path, PathBuf};
    #[cfg(all(feature = "desktop", target_os = "linux"))]
    use x11rb::connection::Connection;

    /// Per-user sign-in entry: an XDG autostart file on Linux, a LaunchAgent
    /// on macOS. Nothing system-wide is touched.
    fn autostart_file() -> Option<PathBuf> {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        if cfg!(target_os = "macos") {
            return home.map(|h| {
                h.join("Library/LaunchAgents")
                    .join("com.proxyfiltergui.app.plist")
            });
        }
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| home.map(|h| h.join(".config")))?;
        Some(config.join("autostart").join("proxyfilter-gui.desktop"))
    }

    pub(crate) fn autostart_enabled() -> bool {
        let Some(text) = autostart_file().and_then(|p| std::fs::read_to_string(p).ok()) else {
            return false;
        };
        !text.lines().any(|line| {
            let line = line.trim();
            line.eq_ignore_ascii_case("Hidden=true")
                || line.eq_ignore_ascii_case("X-GNOME-Autostart-enabled=false")
        })
    }

    pub(crate) fn set_autostart(enabled: bool, data_dir: &Path) -> io::Result<()> {
        if !cfg!(any(target_os = "linux", target_os = "macos")) {
            return Err(io::Error::from(io::ErrorKind::Unsupported));
        }
        let path = autostart_file().ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        if !enabled {
            return match std::fs::remove_file(&path) {
                Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
                _ => Ok(()),
            };
        }
        let exe = std::env::current_exe()?;
        let args = super::autostart_args(&exe, super::custom_data_dir(data_dir));
        let text = if cfg!(target_os = "macos") {
            super::launch_agent_plist("com.proxyfiltergui.app", &args)
        } else {
            super::desktop_entry(&args)
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&path, text)
    }

    pub(crate) fn is_elevated() -> bool {
        proxyfilter_engine::platform::is_process_elevated()
    }

    pub(crate) fn supports_memory_trim() -> bool {
        cfg!(any(
            all(target_os = "linux", target_env = "gnu"),
            target_os = "macos"
        ))
    }

    pub(crate) fn trim_working_set() {
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        {
            unsafe extern "C" {
                fn malloc_trim(pad: usize) -> core::ffi::c_int;
            }
            // SAFETY: `malloc_trim(0)` asks glibc to return free heap pages to the OS.
            unsafe {
                let _ = malloc_trim(0);
            }
        }
        #[cfg(target_os = "macos")]
        {
            unsafe extern "C" {
                fn malloc_zone_pressure_relief(zone: *mut core::ffi::c_void, goal: usize) -> usize;
            }
            // SAFETY: a NULL zone asks libmalloc to purge unused pages across all zones.
            unsafe {
                let _ = malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
            }
        }
    }

    #[cfg(all(feature = "desktop", target_os = "linux"))]
    fn x11_window_id(window: &gpui_kit::Window) -> Option<u32> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::Xcb(handle) => Some(handle.window.get()),
            _ => None,
        }
    }

    #[cfg(all(feature = "desktop", target_os = "linux"))]
    fn x11_connection() -> Option<(x11rb::rust_connection::RustConnection, usize)> {
        x11rb::connect(None).ok()
    }

    #[cfg(all(feature = "desktop", target_os = "linux"))]
    thread_local! {
        static CLIP_X11_CONNECTION: std::cell::RefCell<
            Option<(x11rb::rust_connection::RustConnection, usize)>,
        > = const { std::cell::RefCell::new(None) };
        static CLIP_X11_COMPOSITED: std::cell::Cell<Option<bool>> =
            const { std::cell::Cell::new(None) };
    }

    #[cfg(all(feature = "desktop", target_os = "linux"))]
    fn with_clip_x11_connection<R>(
        f: impl FnOnce(&x11rb::rust_connection::RustConnection, usize) -> R,
    ) -> Option<R> {
        CLIP_X11_CONNECTION.with(|slot| {
            if slot.borrow().is_none() {
                *slot.borrow_mut() = x11_connection();
            }
            slot.borrow()
                .as_ref()
                .map(|(conn, screen)| f(conn, *screen))
        })
    }

    #[cfg(all(feature = "desktop", target_os = "linux"))]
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

    #[cfg(all(feature = "desktop", target_os = "linux"))]
    fn root_window(conn: &x11rb::rust_connection::RustConnection, screen: usize) -> Option<u32> {
        conn.setup().roots.get(screen).map(|root| root.root)
    }

    #[cfg(all(feature = "desktop", target_os = "linux"))]
    pub(super) fn x11_scale_from_screen_dimensions(
        width_px: u32,
        height_px: u32,
        width_mm: u32,
        height_mm: u32,
    ) -> Option<f32> {
        if width_px == 0 || height_px == 0 || width_mm == 0 || height_mm == 0 {
            return None;
        }
        let ppmm =
            ((width_px as f64 * height_px as f64) / (width_mm as f64 * height_mm as f64)).sqrt();
        const MM_PER_INCH: f64 = 25.4;
        const BASE_DPI: f64 = 96.0;
        const QUANTIZE_STEP: f64 = 12.0;
        let scale =
            ((ppmm * (QUANTIZE_STEP * MM_PER_INCH / BASE_DPI)).round() / QUANTIZE_STEP).max(1.0);
        (scale <= 20.0).then_some(scale as f32)
    }

    #[cfg(all(feature = "desktop", target_os = "linux"))]
    pub(super) fn explicit_gdk_scale(value: &str) -> bool {
        matches!(value.trim().parse::<u32>(), Ok(scale) if scale > 0)
    }

    #[cfg(all(feature = "desktop", target_os = "linux"))]
    pub(super) fn xft_dpi_configured(db: &x11rb::resource_manager::Database) -> bool {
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
    #[cfg(all(feature = "desktop", target_os = "linux"))]
    pub(crate) fn prepare_x11_scale_factor() {
        if std::env::var_os("GPUI_X11_SCALE_FACTOR").is_some()
            || std::env::var_os("WAYLAND_DISPLAY").is_some()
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

    #[cfg(all(feature = "desktop", target_os = "linux"))]
    fn detect_linux_compositor() -> bool {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            return true;
        }
        if std::env::var_os("DISPLAY").is_none() {
            return false;
        }
        use x11rb::protocol::xproto::ConnectionExt;
        with_clip_x11_connection(|conn, screen| {
            let atom_name = format!("_NET_WM_CM_S{screen}");
            let Some(atom) = intern_atom(conn, atom_name.as_bytes()) else {
                return false;
            };
            conn.get_selection_owner(atom)
                .ok()
                .and_then(|cookie| cookie.reply().ok())
                .is_some_and(|reply| reply.owner != x11rb::NONE)
        })
        .unwrap_or(false)
    }

    /// Whether client-side decorations can be composited correctly on Linux.
    /// X11 transparent shadow padding turns opaque/black without a compositor;
    /// Wayland always has one. `_NET_SUPPORTING_WM_CHECK` only proves a window
    /// manager exists, so the compositor selection owner is checked instead.
    /// The result is cached for the window lifetime: checking ownership on
    /// every resize event would block remote X11 input and drawing.
    #[cfg(all(feature = "desktop", target_os = "linux"))]
    pub(crate) fn linux_compositor_available() -> bool {
        CLIP_X11_COMPOSITED.with(|cached| {
            if let Some(value) = cached.get() {
                return value;
            }
            let value = detect_linux_compositor();
            cached.set(Some(value));
            value
        })
    }

    #[cfg(all(feature = "desktop", target_os = "linux"))]
    pub(crate) fn hwnd_of(window: &gpui_kit::Window) -> Option<isize> {
        x11_window_id(window).map(|id| id as isize)
    }

    #[cfg(all(feature = "desktop", target_os = "linux"))]
    pub(super) fn client_shadow_clip_rect(
        width: i32,
        height: i32,
        margin: i32,
        tiling: &gpui_kit::Tiling,
    ) -> (i32, i32, i32, i32) {
        let left = if tiling.left { 0 } else { margin };
        let top = if tiling.top { 0 } else { margin };
        let right = if tiling.right { 0 } else { margin };
        let bottom = if tiling.bottom { 0 } else { margin };
        (
            left,
            top,
            (width - left - right).max(1),
            (height - top - bottom).max(1),
        )
    }

    /// Clip the transparent shadow reserve of a client-decorated X11 window
    /// when no compositor can blend it. The X shape extension is independent
    /// of compositing, so the desktop shows through instead of the alpha-zero
    /// pixels becoming a thick black frame. Input is clipped too: invisible
    /// pixels must not capture clicks.
    #[cfg(all(feature = "desktop", target_os = "linux"))]
    pub(crate) fn clip_uncomposited_client_shadow(window: &gpui_kit::Window) {
        use gpui_kit::Decorations;
        use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
        use x11rb::protocol::xproto::{ClipOrdering, Rectangle};

        let composited = linux_compositor_available();
        let Decorations::Client { tiling } = window.window_decorations() else {
            return;
        };
        let Some(xid) = x11_window_id(window) else {
            return;
        };
        let inset = f32::from(window.client_inset().unwrap_or(gpui_kit::px(20.)));
        let scale = window.scale_factor();
        let logical_bounds = window.window_bounds().get_bounds();
        let width = (f32::from(logical_bounds.size.width) * scale)
            .round()
            .max(1.0) as i32;
        let height = (f32::from(logical_bounds.size.height) * scale)
            .round()
            .max(1.0) as i32;
        let margin = if composited {
            0
        } else {
            (inset * scale).round().max(0.0) as i32
        };
        let (x, y, rect_width, rect_height) =
            client_shadow_clip_rect(width, height, margin, &tiling);
        let rect = Rectangle {
            x: x.clamp(0, i16::MAX as i32) as i16,
            y: y.clamp(0, i16::MAX as i32) as i16,
            width: rect_width.min(u16::MAX as i32) as u16,
            height: rect_height.min(u16::MAX as i32) as u16,
        };
        let _ = with_clip_x11_connection(|conn, _screen| {
            for kind in [SK::BOUNDING, SK::INPUT] {
                let _ = conn.shape_rectangles(
                    SO::SET,
                    kind,
                    ClipOrdering::UNSORTED,
                    xid,
                    0,
                    0,
                    &[rect],
                );
            }
            // These are void requests: flushing puts them on the X connection
            // without waiting for a server round-trip on the UI thread.
            let _ = conn.flush();
        });
    }

    /// Activate a Wayland surface with the token supplied by the tray host.
    /// xdg-shell offers no unminimize request, while xdg-activation is the
    /// compositor-approved path for a user-directed tray activation. GPUI owns
    /// the display and surface; this borrows both handles synchronously and
    /// creates no rendering objects.
    #[cfg(all(feature = "desktop", target_os = "linux"))]
    pub(crate) fn activate_wayland_window_with_token(
        window: &gpui_kit::Window,
        token: &str,
    ) -> bool {
        use raw_window_handle::{
            HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle,
        };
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
        let Ok(activation) = globals.bind::<XdgActivationV1, _, _>(&queue.handle(), 1..=1, ())
        else {
            return false;
        };
        activation.activate(token.to_owned(), &surface);
        connection.flush().is_ok()
    }

    /// Map and activate an X11 window. Source indication 2 is the user-directed
    /// activation form used by panels and tray menus; KWin often ignores
    /// source 1 when the target is minimized in the background.
    #[cfg(all(feature = "desktop", target_os = "linux"))]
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

    #[cfg(all(feature = "desktop", target_os = "linux"))]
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

    #[cfg(all(feature = "desktop", target_os = "linux"))]
    pub(crate) fn set_window_above(hwnd: isize, above: bool) {
        set_wm_state_atom(hwnd, b"_NET_WM_STATE_ABOVE", above);
    }

    #[cfg(all(feature = "desktop", target_os = "linux"))]
    pub(crate) fn set_window_skip_taskbar(hwnd: isize, skip: bool) {
        set_wm_state_atom(hwnd, b"_NET_WM_STATE_SKIP_TASKBAR", skip);
    }

    /// X11 has no safe cross-toolkit hide for a reparented client window.
    /// Tray residence therefore uses minimization plus `SKIP_TASKBAR`; restore
    /// maps and activates the same window instead of recreating it.
    #[cfg(all(feature = "desktop", target_os = "linux"))]
    pub(crate) fn is_window_hidden_or_minimized(window: &gpui_kit::Window) -> bool {
        !window.is_visible()
    }

    /// Live `NSWindow` behind a GPUI window, resolved through its content view.
    #[cfg(all(feature = "desktop", target_os = "macos"))]
    pub(crate) fn ns_window_of(
        window: &gpui_kit::Window,
    ) -> Option<objc2::rc::Retained<objc2_app_kit::NSWindow>> {
        use objc2_app_kit::NSView;
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(kit) = handle.as_raw() else {
            return None;
        };
        // SAFETY: GPUI keeps the NSView alive for the window's lifetime and all
        // callers run on the AppKit main thread; the borrow is synchronous only.
        let view: &NSView = unsafe { &*(kit.ns_view.as_ptr().cast::<NSView>()) };
        view.window()
    }

    /// Bring the application to the foreground once at launch: a CLI-spawned
    /// process opens its window unfocused (grey traffic lights, buried under
    /// the active app) unless the application itself is activated.
    #[cfg(all(feature = "desktop", target_os = "macos"))]
    pub(crate) fn activate_app() {
        use objc2::MainThreadMarker;
        use objc2_app_kit::NSApplication;
        if let Some(mtm) = MainThreadMarker::new() {
            #[allow(deprecated)]
            NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
        }
    }

    #[cfg(all(feature = "desktop", target_os = "macos"))]
    pub(crate) fn hwnd_of(window: &gpui_kit::Window) -> Option<isize> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(kit) = handle.as_raw() else {
            return None;
        };
        Some(kit.ns_view.as_ptr() as isize)
    }

    /// Hide without minimizing: the window leaves the screen and the Dock keeps
    /// no tile for it, matching Windows "retreat to tray".
    #[cfg(all(feature = "desktop", target_os = "macos"))]
    pub(crate) fn hide_hwnd(hwnd: isize) {
        use objc2_app_kit::NSView;
        // SAFETY: `hwnd` carries the live NSView obtained synchronously above.
        let view: &NSView = unsafe { &*(hwnd as *const NSView) };
        if let Some(window) = view.window() {
            window.orderOut(None);
        }
    }

    #[cfg(all(feature = "desktop", target_os = "macos"))]
    pub(crate) fn show_hwnd(hwnd: isize) {
        use objc2::MainThreadMarker;
        use objc2_app_kit::{NSApplication, NSView};
        // makeKeyAndOrderFront cannot raise us above another active app; the
        // application itself must be activated first.
        if let Some(mtm) = MainThreadMarker::new() {
            // activate() leaves the window behind other active apps; the
            // deprecated forceful variant is the only one that lands in front.
            #[allow(deprecated)]
            NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
        }
        // SAFETY: `hwnd` carries the live NSView obtained synchronously above.
        let view: &NSView = unsafe { &*(hwnd as *const NSView) };
        if let Some(window) = view.window() {
            // orderFront alone cannot bring back a Dock-minimized window.
            if window.isMiniaturized() {
                window.deminiaturize(None);
            }
            // macOS "click wallpaper to reveal desktop" shoves the frame off
            // the screen; without a Dock tile there is no user path back, so
            // clamp the frame back into the visible area before showing.
            if let Some(screen) = window.screen() {
                let frame = window.frame();
                let visible = screen.visibleFrame();
                let ix = (frame.origin.x + frame.size.width)
                    .min(visible.origin.x + visible.size.width)
                    - frame.origin.x.max(visible.origin.x);
                let iy = (frame.origin.y + frame.size.height)
                    .min(visible.origin.y + visible.size.height)
                    - frame.origin.y.max(visible.origin.y);
                if ix < 160.0 || iy < 120.0 {
                    let mut fixed = frame;
                    fixed.size.width = fixed.size.width.min(visible.size.width);
                    fixed.size.height = fixed.size.height.min(visible.size.height);
                    fixed.origin.x = frame.origin.x.clamp(
                        visible.origin.x,
                        visible.origin.x + visible.size.width - fixed.size.width,
                    );
                    fixed.origin.y = frame.origin.y.clamp(
                        visible.origin.y,
                        visible.origin.y + visible.size.height - fixed.size.height,
                    );
                    window.setFrame_display(fixed, true);
                }
            }
            window.orderFront(None);
        }
    }

    #[cfg(all(feature = "desktop", target_os = "macos"))]
    pub(crate) fn is_window_hidden_or_minimized(window: &gpui_kit::Window) -> bool {
        ns_window_of(window)
            .map(|ns| !ns.isVisible() || ns.isMiniaturized())
            .unwrap_or(false)
    }

    #[cfg(all(
        feature = "desktop",
        not(any(target_os = "macos", target_os = "linux"))
    ))]
    pub(crate) fn hwnd_of(_: &gpui_kit::Window) -> Option<isize> {
        None
    }

    #[cfg(all(
        feature = "desktop",
        not(any(target_os = "macos", target_os = "linux"))
    ))]
    pub(crate) fn hide_hwnd(_: isize) {}

    #[cfg(all(
        feature = "desktop",
        not(any(target_os = "macos", target_os = "linux"))
    ))]
    pub(crate) fn show_hwnd(_: isize) {}

    #[cfg(all(
        feature = "desktop",
        not(any(target_os = "macos", target_os = "linux"))
    ))]
    pub(crate) fn is_window_hidden_or_minimized(_: &gpui_kit::Window) -> bool {
        false
    }
}

#[cfg(all(feature = "desktop", target_os = "macos"))]
pub(crate) fn ns_window_of(
    window: &gpui_kit::Window,
) -> Option<objc2::rc::Retained<objc2_app_kit::NSWindow>> {
    imp::ns_window_of(window)
}

#[cfg(all(feature = "desktop", target_os = "linux"))]
pub(crate) fn activate_wayland_window_with_token(window: &gpui_kit::Window, token: &str) -> bool {
    imp::activate_wayland_window_with_token(window, token)
}

pub(crate) fn autostart_enabled() -> bool {
    imp::autostart_enabled()
}

pub(crate) fn set_autostart(enabled: bool, data_dir: &Path) -> io::Result<()> {
    imp::set_autostart(enabled, data_dir)
}

pub(crate) fn is_elevated() -> bool {
    imp::is_elevated()
}

pub(crate) fn supports_memory_trim() -> bool {
    imp::supports_memory_trim()
}

pub(crate) fn trim_working_set() {
    imp::trim_working_set()
}

#[cfg(all(feature = "desktop", target_os = "macos"))]
pub(crate) fn activate_app() {
    imp::activate_app()
}

#[cfg(all(feature = "desktop", target_os = "linux"))]
pub(crate) fn prepare_x11_scale_factor() {
    imp::prepare_x11_scale_factor()
}

#[cfg(all(feature = "desktop", target_os = "linux"))]
pub(crate) fn clip_uncomposited_client_shadow(window: &gpui_kit::Window) {
    imp::clip_uncomposited_client_shadow(window)
}

#[cfg(feature = "desktop")]
pub(crate) fn hwnd_of(window: &gpui_kit::Window) -> Option<isize> {
    imp::hwnd_of(window)
}

#[cfg(all(feature = "desktop", not(target_os = "linux")))]
pub(crate) fn hide_hwnd(hwnd: isize) {
    imp::hide_hwnd(hwnd)
}

#[cfg(feature = "desktop")]
pub(crate) fn show_hwnd(hwnd: isize) {
    imp::show_hwnd(hwnd)
}

#[cfg(all(feature = "desktop", target_os = "linux"))]
pub(crate) fn set_window_above(hwnd: isize, above: bool) {
    imp::set_window_above(hwnd, above)
}

#[cfg(all(feature = "desktop", target_os = "linux"))]
pub(crate) fn set_window_skip_taskbar(hwnd: isize, skip: bool) {
    imp::set_window_skip_taskbar(hwnd, skip)
}

#[cfg(feature = "desktop")]
pub(crate) fn is_window_hidden_or_minimized(window: &gpui_kit::Window) -> bool {
    imp::is_window_hidden_or_minimized(window)
}

/// Open a folder in the file manager. Failure is reported, never panics.
pub(crate) fn open_folder(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    let opener = "explorer";
    #[cfg(target_os = "macos")]
    let opener = "/usr/bin/open";
    #[cfg(not(any(windows, target_os = "macos")))]
    let opener = "xdg-open";
    std::process::Command::new(opener)
        .arg(path)
        .spawn()
        .map(|_| ())
}

/// Strictly allow `https://` URLs without whitespace, control characters or shell metacharacters.
pub(crate) fn validate_https_url(url: &str) -> Result<&str, &'static str> {
    let rest = url
        .strip_prefix("https://")
        .ok_or("only https:// URLs are permitted")?;
    if rest.is_empty() || rest.starts_with('/') {
        return Err("URL host must not be empty");
    }
    if url.chars().any(|c| {
        c.is_control()
            || c.is_whitespace()
            || matches!(
                c,
                '"' | '\'' | '`' | '$' | ';' | '|' | '&' | '<' | '>' | '\\'
            )
    }) {
        return Err("URL contains disallowed characters");
    }
    Ok(url)
}

/// Open an external `https://` URL in the user's default browser without invoking a shell.
pub(crate) fn open_url(url: &str) -> io::Result<()> {
    let safe =
        validate_https_url(url).map_err(|msg| io::Error::new(io::ErrorKind::InvalidInput, msg))?;
    #[cfg(windows)]
    let opener = "explorer";
    #[cfg(target_os = "macos")]
    let opener = "/usr/bin/open";
    #[cfg(not(any(windows, target_os = "macos")))]
    let opener = "xdg-open";
    std::process::Command::new(opener)
        .arg(safe)
        .spawn()
        .map(|_| ())
}

/// Privacy-safe runtime diagnostics snapshot for pasting into bug reports.
/// Contains zero usernames, file paths, credentials, proxy hosts, or rule targets.
pub(crate) struct DiagnosticReport<'a> {
    pub version: &'a str,
    pub elevated: bool,
    pub locale: &'a str,
    pub theme: &'a str,
    pub backdrop: &'a str,
    pub ui_scale: u16,
    pub engine_mode: &'a str,
    pub engine_status: &'a str,
    pub rules_count: usize,
    pub nodes_count: usize,
    pub groups_count: usize,
    pub ports_count: usize,
    pub active_ports: usize,
    pub rss_mib: Option<f64>,
    pub crash_log_count: usize,
}

pub(crate) fn format_diagnostics(r: &DiagnosticReport<'_>) -> String {
    let privilege = if r.elevated {
        if cfg!(windows) {
            "Administrator"
        } else {
            "Root"
        }
    } else {
        "Standard user"
    };
    let rss = match r.rss_mib {
        Some(mib) => format!("{mib:.1} MiB"),
        None => "N/A".to_owned(),
    };
    format!(
        "ProxyFilterGUI v{ver}\n\
         OS: {os} ({arch})\n\
         Privilege: {privilege}\n\
         Locale: {locale}\n\
         Appearance: {theme} / {backdrop} / {scale}%\n\
         Engine: {mode} ({status})\n\
         Proxy ports: {active_ports}/{ports} active\n\
         Profile: {rules} rules, {nodes} nodes, {groups} groups\n\
         Memory RSS: {rss}\n\
         Crash logs: {crashes}",
        ver = r.version,
        os = std::env::consts::OS,
        arch = std::env::consts::ARCH,
        locale = r.locale,
        theme = r.theme,
        backdrop = r.backdrop,
        scale = r.ui_scale,
        mode = r.engine_mode,
        status = r.engine_status,
        active_ports = r.active_ports,
        ports = r.ports_count,
        rules = r.rules_count,
        nodes = r.nodes_count,
        groups = r.groups_count,
        crashes = r.crash_log_count,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[cfg(windows)]
    #[test]
    fn autostart_command_quotes_paths_and_starts_minimized() {
        let exe = PathBuf::from(r"C:\Program Files\ProxyFilterGUI\proxyfilter.exe");
        assert_eq!(
            autostart_command(&exe, None),
            r#""C:\Program Files\ProxyFilterGUI\proxyfilter.exe" --minimized"#
        );
        let dir = PathBuf::from(r"D:\my data");
        assert_eq!(
            autostart_command(&exe, Some(&dir)),
            r#""C:\Program Files\ProxyFilterGUI\proxyfilter.exe" --minimized --data-dir "D:\my data""#
        );
    }

    #[test]
    fn linux_autostart_entry_quotes_paths_safely() {
        let exe = PathBuf::from("/opt/Proxy Filter/proxyfilter");
        let dir = PathBuf::from("/home/me/50% \"data\"");
        let entry = desktop_entry(&autostart_args(&exe, Some(&dir)));
        assert!(entry.starts_with("[Desktop Entry]\nType=Application\n"));
        assert!(entry.contains(
            "Exec=\"/opt/Proxy Filter/proxyfilter\" --minimized --data-dir \"/home/me/50%% \\\"data\\\"\"\n"
        ));
        assert_eq!(
            desktop_exec_arg("/usr/bin/proxyfilter"),
            "/usr/bin/proxyfilter"
        );
        assert_eq!(desktop_exec_arg("$HOME"), "\"\\$HOME\"");
    }

    #[test]
    fn macos_launch_agent_lists_each_argument() {
        let args = autostart_args(&PathBuf::from("/Applications/A&B.app/x"), None);
        let plist = launch_agent_plist("com.proxyfiltergui.app", &args);
        assert!(plist.contains("<string>/Applications/A&amp;B.app/x</string>"));
        assert!(plist.contains("<string>--minimized</string>"));
        assert!(plist.contains("<key>RunAtLoad</key>"));
    }

    #[test]
    fn only_a_non_default_folder_is_written_to_the_command() {
        let other = PathBuf::from(r"D:\elsewhere");
        assert_eq!(custom_data_dir(&other), Some(other.as_path()));
        let default = crate::core::cli::default_data_dir();
        assert_eq!(custom_data_dir(&default), None);
    }

    #[test]
    fn https_url_validator_allows_repo_links_and_blocks_unsafe_schemes() {
        assert!(validate_https_url("https://github.com/cniu6/proxyfilter-gui").is_ok());
        assert!(validate_https_url("https://github.com/cniu6/proxyfilter-gui#readme").is_ok());
        assert!(validate_https_url("https://github.com/cniu6/proxyfilter-gui/releases").is_ok());
        assert!(validate_https_url("http://github.com/cniu6/proxyfilter-gui").is_err());
        assert!(validate_https_url("file:///C:/Windows/win.ini").is_err());
        assert!(validate_https_url("https://").is_err());
        assert!(validate_https_url("https://example.com & calc.exe").is_err());
        assert!(validate_https_url("https://example.com/a\"b").is_err());
    }

    #[cfg(all(feature = "desktop", target_os = "linux"))]
    #[test]
    fn uncomposited_shadow_clip_removes_only_untiled_margins() {
        let tiling = gpui_kit::Tiling {
            top: false,
            bottom: false,
            left: false,
            right: false,
        };
        assert_eq!(
            imp::client_shadow_clip_rect(2400, 1600, 40, &tiling),
            (40, 40, 2320, 1520)
        );
        let tiled = gpui_kit::Tiling {
            top: true,
            bottom: false,
            left: true,
            right: false,
        };
        assert_eq!(
            imp::client_shadow_clip_rect(2400, 1600, 40, &tiled),
            (0, 0, 2360, 1560)
        );
    }

    #[cfg(all(feature = "desktop", target_os = "linux"))]
    #[test]
    fn explicit_x11_scale_settings_are_detected() {
        assert!(imp::explicit_gdk_scale("2"));
        assert!(imp::explicit_gdk_scale(" 1 "));
        assert!(!imp::explicit_gdk_scale("1.5"));
        assert!(!imp::explicit_gdk_scale("0"));

        let with_dpi = x11rb::resource_manager::Database::new_from_data(b"Xft.dpi: 144\n");
        assert!(imp::xft_dpi_configured(&with_dpi));
        let zero_dpi = x11rb::resource_manager::Database::new_from_data(b"Xft.dpi: 0\n");
        assert!(!imp::xft_dpi_configured(&zero_dpi));
        let negative_dpi = x11rb::resource_manager::Database::new_from_data(b"Xft.dpi: -96\n");
        assert!(!imp::xft_dpi_configured(&negative_dpi));
        let without_dpi = x11rb::resource_manager::Database::new_from_data(b"Xcursor.size: 24\n");
        assert!(!imp::xft_dpi_configured(&without_dpi));
    }

    #[cfg(all(feature = "desktop", target_os = "linux"))]
    #[test]
    fn x11_root_screen_dimensions_produce_quantized_hidpi_scale() {
        assert_eq!(
            imp::x11_scale_from_screen_dimensions(2560, 1920, 339, 254),
            Some(2.0)
        );
        assert_eq!(
            imp::x11_scale_from_screen_dimensions(1920, 1080, 508, 286),
            Some(1.0)
        );
        assert_eq!(
            imp::x11_scale_from_screen_dimensions(2560, 1920, 0, 254),
            None
        );
    }

    #[test]
    fn diagnostics_report_includes_runtime_metadata_without_paths() {
        let report = format_diagnostics(&DiagnosticReport {
            version: crate::VERSION,
            elevated: false,
            locale: "zh-CN",
            theme: "System",
            backdrop: "Auto",
            ui_scale: 100,
            engine_mode: "Mixed",
            engine_status: "Stopped",
            rules_count: 3,
            nodes_count: 2,
            groups_count: 1,
            ports_count: 2,
            active_ports: 1,
            rss_mib: Some(42.5),
            crash_log_count: 0,
        });
        assert!(report.contains(&format!("ProxyFilterGUI v{}", crate::VERSION)));
        assert!(report.contains("Privilege: Standard user"));
        assert!(report.contains("Proxy ports: 1/2 active"));
        assert!(report.contains("Profile: 3 rules, 2 nodes, 1 groups"));
        assert!(report.contains("Memory RSS: 42.5 MiB"));
        assert!(!report.contains("C:\\"));
        assert!(!report.contains("Users"));
    }
}
