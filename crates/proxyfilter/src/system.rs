//! Small Windows integrations the desktop shell needs: starting at sign-in,
//! checking privilege, showing/hiding the window and giving idle memory back.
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
    let default = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .map(|base| base.join("ProxyFilterGUI"));
    (default.as_deref() != Some(data_dir)).then_some(data_dir)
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
    use std::path::Path;

    pub(crate) fn autostart_enabled() -> bool {
        false
    }

    pub(crate) fn set_autostart(_: bool, _: &Path) -> io::Result<()> {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }

    pub(crate) fn is_elevated() -> bool {
        false
    }

    pub(crate) fn trim_working_set() {}

    #[cfg(feature = "desktop")]
    pub(crate) fn hwnd_of(_: &gpui_kit::Window) -> Option<isize> {
        None
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn hide_hwnd(_: isize) {}

    #[cfg(feature = "desktop")]
    pub(crate) fn show_hwnd(_: isize) {}

    #[cfg(feature = "desktop")]
    pub(crate) fn is_window_hidden_or_minimized(_: &gpui_kit::Window) -> bool {
        false
    }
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

#[cfg(feature = "desktop")]
pub(crate) fn hide_hwnd(hwnd: isize) {
    imp::hide_hwnd(hwnd)
}

#[cfg(feature = "desktop")]
pub(crate) fn show_hwnd(hwnd: isize) {
    imp::show_hwnd(hwnd)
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
    fn only_a_non_default_folder_is_written_to_the_command() {
        let other = PathBuf::from(r"D:\elsewhere");
        assert_eq!(custom_data_dir(&other), Some(other.as_path()));
        if let Some(base) = std::env::var_os("LOCALAPPDATA") {
            let default = PathBuf::from(base).join("ProxyFilterGUI");
            assert_eq!(custom_data_dir(&default), None);
        }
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
