//! Small OS integrations the desktop shell needs: starting at sign-in
//! (Windows `Run` key, Linux XDG autostart, macOS LaunchAgent), checking
//! privilege, showing/hiding the window and giving idle memory back.
// The browser-window build keeps only starting at sign-in from here.
#![cfg_attr(not(feature = "desktop"), allow(dead_code, unused_imports))]
use std::io;
use std::path::Path;

mod diagnostics;
pub(crate) use diagnostics::{format_diagnostics, DiagnosticReport};
pub(crate) mod entries;
pub(crate) mod icons;
#[cfg(all(feature = "desktop", target_os = "linux"))]
pub(crate) mod portal;
pub(crate) mod programs;
pub(crate) mod reveal;
#[cfg(not(windows))]
mod unix;
#[cfg(windows)]
mod win32;
#[cfg(feature = "desktop")]
pub(crate) mod window_pick;

#[cfg(not(windows))]
use unix as imp;
#[cfg(windows)]
use win32 as imp;

#[cfg(all(feature = "desktop", target_os = "macos"))]
pub(crate) fn ns_window_of(
    window: &gpui_kit::Window,
) -> Option<objc2::rc::Retained<objc2_app_kit::NSWindow>> {
    imp::ns_window_of(window)
}

/// Bring the window to the front. A Wayland compositor only grants focus to a
/// request that carries the launcher's or tray's activation token; X11,
/// Windows and macOS ignore the token and use the plain request.
#[cfg(feature = "desktop")]
#[cfg_attr(not(target_os = "linux"), allow(unused_variables))]
pub(crate) fn activate_window(window: &gpui_kit::Window, activation_token: Option<&str>) {
    #[cfg(target_os = "linux")]
    if activation_token.is_some_and(|token| imp::activate_wayland_window_with_token(window, token))
    {
        return;
    }
    window.activate_window();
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

/// The window lives on a native Wayland surface (not XWayland). Checked on
/// the window itself: `WAYLAND_DISPLAY` is also set when GPUI runs on X11.
#[cfg(all(feature = "desktop", target_os = "linux"))]
pub(crate) fn is_wayland_window(window: &gpui_kit::Window) -> bool {
    imp::is_wayland_window(window)
}

/// Ask the X11 window manager to drop its frame; see `linux_window`.
#[cfg(all(feature = "desktop", target_os = "linux"))]
pub(crate) fn drop_x11_wm_frame(window: &gpui_kit::Window) -> bool {
    imp::drop_x11_wm_frame(window)
}

/// Move a rebuilt X11 window back to where the old one was.
#[cfg(all(feature = "desktop", target_os = "linux"))]
pub(crate) fn restore_placement(window: &gpui_kit::Window, placement: gpui_kit::WindowBounds) {
    imp::restore_placement(window, placement)
}

#[cfg(all(feature = "desktop", target_os = "linux"))]
pub(crate) fn set_window_skip_taskbar(hwnd: isize, skip: bool) {
    imp::set_window_skip_taskbar(hwnd, skip)
}

#[cfg(feature = "desktop")]
pub(crate) fn is_window_hidden_or_minimized(window: &gpui_kit::Window) -> bool {
    imp::is_window_hidden_or_minimized(window)
}

#[cfg(windows)]
pub(crate) fn windows_explorer_path() -> std::path::PathBuf {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;

    let mut buf = vec![0u16; 260];
    loop {
        // SAFETY: `buf` is writable for `buf.len()` UTF-16 code units.
        let len = unsafe { GetSystemWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) };
        if len == 0 {
            break;
        }
        if (len as usize) < buf.len() {
            let root = std::ffi::OsString::from_wide(&buf[..len as usize]);
            return std::path::PathBuf::from(root).join("explorer.exe");
        }
        buf.resize(len as usize + 1, 0);
    }
    if let Some(root) = std::env::var_os("SystemRoot") {
        return std::path::PathBuf::from(root).join("explorer.exe");
    }
    std::path::PathBuf::from(r"C:\Windows\explorer.exe")
}

#[cfg(not(windows))]
pub(super) fn reap_child(mut child: std::process::Child) {
    let _ = std::thread::Builder::new()
        .name("pf-reap-child".into())
        .spawn(move || {
            let _ = child.wait();
        });
}

/// Open a folder in the file manager. Failure is reported, never panics.
pub(crate) fn open_folder(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Explorer splits an unquoted argument at ',' and '=', and then opens
        // another folder. A Windows path cannot contain a quote.
        if path.as_os_str().as_encoded_bytes().contains(&b'"') {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        std::process::Command::new(windows_explorer_path())
            .raw_arg(format!("\"{}\"", path.display()))
            .spawn()
            .map(|_| ())
    }
    #[cfg(not(windows))]
    {
        let opener = if cfg!(target_os = "macos") {
            "/usr/bin/open"
        } else {
            "xdg-open"
        };
        std::process::Command::new(opener)
            .arg(path)
            .spawn()
            .map(reap_child)
    }
}

/// Outcome of attempting to request OS location access for Wi-Fi scanning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub(crate) enum LocationAccessOutcome {
    Granted,
    #[cfg_attr(windows, allow(dead_code))]
    Prompted,
    /// Global Windows location services toggle is off (`HKLM\...\location`).
    #[cfg_attr(not(windows), allow(dead_code))]
    SystemLocationOff,
    /// Per-user "Let apps access your location" toggle is off (`HKCU\...\location`).
    #[cfg_attr(not(windows), allow(dead_code))]
    AppLocationOff,
    /// Per-user "Let desktop apps access your location" toggle is off (`HKCU\...\NonPackaged`).
    #[cfg_attr(not(windows), allow(dead_code))]
    DesktopAppLocationOff,
    DeniedOpenSettings,
    #[cfg_attr(windows, allow(dead_code))]
    Unsupported,
}

/// Read-only diagnostic telling which OS location switch is currently blocking
/// Wi-Fi scanning (never modifies OS settings or triggers prompts).
pub(crate) fn location_blocker() -> Option<LocationAccessOutcome> {
    imp::location_blocker()
}

/// Request OS location access on the current platform without blocking the UI
/// thread's COM apartment. Call from a background executor.
pub(crate) fn request_location_access() -> LocationAccessOutcome {
    imp::request_location_access()
}

/// Open the OS page that grants location access, which Wi-Fi scans need on
/// Windows and macOS. Other systems have no such page.
pub(crate) fn open_location_privacy() -> io::Result<()> {
    #[cfg(windows)]
    {
        std::process::Command::new(windows_explorer_path())
            .arg("ms-settings:privacy-location")
            .spawn()
            .map(|_| ())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/bin/open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_LocationServices")
            .spawn()
            .map(reap_child)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }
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
    open_in_browser(safe)
}

/// Hand a checked address to the default browser.
fn open_in_browser(url: &str) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Explorer splits an unquoted argument at '=' and ',', and then opens
        // a folder instead. Neither caller lets a quote through.
        std::process::Command::new(windows_explorer_path())
            .raw_arg(format!("\"{url}\""))
            .spawn()
            .map(|_| ())
    }
    #[cfg(not(windows))]
    {
        let opener = if cfg!(target_os = "macos") {
            "/usr/bin/open"
        } else {
            "xdg-open"
        };
        std::process::Command::new(opener)
            .arg(url)
            .spawn()
            .map(reap_child)
    }
}

/// Open this program's own web console. Nothing but the local machine is
/// accepted, so a link from elsewhere can never be opened this way.
pub(crate) fn open_local_url(url: &str) -> io::Result<()> {
    let rest = url
        .strip_prefix("http://127.0.0.1:")
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let port_ends = rest.find('/').unwrap_or(rest.len());
    if rest[..port_ends].parse::<u16>().is_err()
        || url
            .chars()
            .any(|c| !(c.is_ascii_alphanumeric() || "/:.#=".contains(c)))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    open_in_browser(url)
}

#[cfg(test)]
mod tests {
    use super::entries::*;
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
        let entry = desktop_entry(&autostart_args(&exe, Some(&dir))).unwrap();
        assert!(entry.starts_with("[Desktop Entry]\nType=Application\n"));
        assert!(entry.contains(
            "Exec=\"/opt/Proxy Filter/proxyfilter\" --minimized --data-dir \"/home/me/50%% \\\\\"data\\\\\"\"\n"
        ));
        assert_eq!(
            desktop_exec_arg("/usr/bin/proxyfilter").unwrap(),
            "/usr/bin/proxyfilter"
        );
        assert_eq!(desktop_exec_arg("$HOME").unwrap(), r#""\\$HOME""#);
        assert_eq!(
            desktop_exec_arg(r"/home/u/a\b").unwrap(),
            r#""/home/u/a\\\\b""#
        );
        assert_eq!(desktop_exec_arg("a`id`b").unwrap(), r#""a\\`id\\`b""#);
        assert_eq!(desktop_exec_arg(r#"a"b"#).unwrap(), r#""a\\"b""#);

        for bad in ["line1\nExec=evil", "a\rb", "a\0b"] {
            assert!(desktop_exec_arg(bad).is_err());
            assert!(desktop_entry(&[bad.to_owned()]).is_err());
        }
    }

    #[test]
    fn launch_agent_label_matches_the_shared_bundle_identifier() {
        let shared = include_str!("../../../../installer/unix/identifiers.sh");
        let value = |name: &str| {
            shared
                .lines()
                .find_map(|line| line.strip_prefix(&format!("{name}=")))
                .map(str::trim)
                .unwrap_or_else(|| panic!("{name} missing from identifiers.sh"))
        };
        assert_eq!(value("PF_LAUNCH_AGENT_LABEL"), LAUNCH_AGENT_LABEL);
        assert_eq!(value("PF_BUNDLE_ID"), LAUNCH_AGENT_LABEL);
        assert_eq!(
            value("PF_EXTENSION_ID"),
            format!("{LAUNCH_AGENT_LABEL}.proxy")
        );
    }

    #[test]
    fn macos_launch_agent_lists_each_argument() {
        let args = autostart_args(&PathBuf::from("/Applications/A&B.app/x"), None);
        let plist = launch_agent_plist(LAUNCH_AGENT_LABEL, &args);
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
