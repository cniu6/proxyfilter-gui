//! Small OS integrations the desktop shell needs: starting at sign-in
//! (Windows `Run` key, Linux XDG autostart, macOS LaunchAgent), checking
//! privilege, showing/hiding the window and giving idle memory back.
use std::io;
use std::path::Path;

/// Name of the per-user `Run` value. The installer writes the same name, so
/// the installer and the Settings switch always describe one entry.
pub(crate) const AUTOSTART_VALUE: &str = "ProxyFilterGUI";

/// The command Windows runs at sign-in. `--minimized` keeps the window out of
/// the way; `--data-dir` is repeated only when this run uses a custom folder.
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

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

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
        false
    }

    pub(crate) fn trim_working_set() {}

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
    pub(crate) fn hwnd_of(window: &gpui_kit::Window) -> Option<isize> {
        x11_window_id(window).map(|id| id as isize)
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
        use objc2_app_kit::NSView;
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

pub(crate) fn autostart_enabled() -> bool {
    imp::autostart_enabled()
}

pub(crate) fn set_autostart(enabled: bool, data_dir: &Path) -> io::Result<()> {
    imp::set_autostart(enabled, data_dir)
}

pub(crate) fn is_elevated() -> bool {
    imp::is_elevated()
}

pub(crate) fn trim_working_set() {
    imp::trim_working_set()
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
    #[cfg(not(windows))]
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
    #[cfg(not(windows))]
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
    pub rss_mib: Option<f64>,
    pub crash_log_count: usize,
}

pub(crate) fn format_diagnostics(r: &DiagnosticReport<'_>) -> String {
    let privilege = if r.elevated {
        "Administrator"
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

    #[test]
    fn diagnostics_report_includes_runtime_metadata_without_paths() {
        let report = format_diagnostics(&DiagnosticReport {
            version: "0.1.0",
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
            rss_mib: Some(42.5),
            crash_log_count: 0,
        });
        assert!(report.contains("ProxyFilterGUI v0.1.0"));
        assert!(report.contains("Privilege: Standard user"));
        assert!(report.contains("Profile: 3 rules, 2 nodes, 1 groups"));
        assert!(report.contains("Memory RSS: 42.5 MiB"));
        assert!(!report.contains("C:\\"));
        assert!(!report.contains("Users"));
    }
}
