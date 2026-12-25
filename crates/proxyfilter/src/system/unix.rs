//! Linux and macOS: XDG autostart / LaunchAgent, euid check and allocator
//! trim. Window helpers live in the per-OS submodules.
use std::io;
use std::path::{Path, PathBuf};

use super::entries::{LAUNCH_AGENT_LABEL, LEGACY_LAUNCH_AGENT_LABEL};

#[cfg(all(feature = "desktop", target_os = "linux"))]
mod linux_window;
#[cfg(all(feature = "desktop", target_os = "linux"))]
pub(crate) use linux_window::*;
#[cfg(all(feature = "desktop", target_os = "macos"))]
mod macos_window;
#[cfg(all(feature = "desktop", target_os = "macos"))]
pub(crate) use macos_window::*;

/// Per-user sign-in entry: an XDG autostart file on Linux, a LaunchAgent
/// on macOS. Nothing system-wide is touched.
fn launch_agent_file(label: &str) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    Some(
        home.join("Library/LaunchAgents")
            .join(format!("{label}.plist")),
    )
}

/// The entry an earlier build wrote under its old label (macOS only).
fn legacy_autostart_file() -> Option<PathBuf> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    launch_agent_file(LEGACY_LAUNCH_AGENT_LABEL)
}

fn autostart_file() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if cfg!(target_os = "macos") {
        return launch_agent_file(LAUNCH_AGENT_LABEL);
    }
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| home.map(|h| h.join(".config")))?;
    Some(config.join("autostart").join("proxyfilter-gui.desktop"))
}

fn entry_enabled(path: Option<PathBuf>) -> bool {
    let Some(text) = path.and_then(|p| std::fs::read_to_string(p).ok()) else {
        return false;
    };
    !text.lines().any(|line| {
        let line = line.trim();
        line.eq_ignore_ascii_case("Hidden=true")
            || line.eq_ignore_ascii_case("X-GNOME-Autostart-enabled=false")
    })
}

pub(crate) fn autostart_enabled() -> bool {
    entry_enabled(autostart_file()) || entry_enabled(legacy_autostart_file())
}

fn remove_entry(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

pub(crate) fn set_autostart(enabled: bool, data_dir: &Path) -> io::Result<()> {
    if !cfg!(any(target_os = "linux", target_os = "macos")) {
        return Err(io::Error::from(io::ErrorKind::Unsupported));
    }
    let path = autostart_file().ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
    let legacy = legacy_autostart_file();
    if !enabled {
        let current = remove_entry(&path);
        if let Some(legacy) = &legacy {
            remove_entry(legacy)?;
        }
        return current;
    }
    let exe = std::env::current_exe()?;
    let target = if cfg!(target_os = "linux") {
        crate::core::update::install::appimage_file(
            &exe,
            std::env::var_os("APPIMAGE"),
            std::env::var_os("APPDIR"),
        )
        .unwrap_or(exe)
    } else {
        exe
    };
    let args = super::entries::autostart_args(&target, super::entries::custom_data_dir(data_dir));
    let text = if cfg!(target_os = "macos") {
        super::entries::launch_agent_plist(LAUNCH_AGENT_LABEL, &args)
    } else {
        super::entries::desktop_entry(&args)
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, text)?;
    // The new entry replaces any earlier one so sign-in never starts two copies.
    if let Some(legacy) = &legacy {
        let _ = remove_entry(legacy);
    }
    Ok(())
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

pub(crate) fn location_blocker() -> Option<super::LocationAccessOutcome> {
    None
}

pub(crate) fn request_location_access() -> super::LocationAccessOutcome {
    #[cfg(target_os = "macos")]
    {
        use proxyfilter_engine::wifi::LocationRequestOutcome;
        match proxyfilter_engine::wifi::request_location_authorization() {
            LocationRequestOutcome::Granted => super::LocationAccessOutcome::Granted,
            LocationRequestOutcome::Prompted => super::LocationAccessOutcome::Prompted,
            LocationRequestOutcome::DeniedOpenSettings => {
                let _ = super::open_location_privacy();
                super::LocationAccessOutcome::DeniedOpenSettings
            }
            LocationRequestOutcome::Unsupported => super::LocationAccessOutcome::Unsupported,
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        super::LocationAccessOutcome::Unsupported
    }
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
