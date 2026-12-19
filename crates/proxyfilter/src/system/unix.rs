//! Linux and macOS: XDG autostart / LaunchAgent, euid check and allocator
//! trim. Window helpers live in the per-OS submodules.
use std::io;
use std::path::{Path, PathBuf};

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
        super::entries::launch_agent_plist("com.proxyfiltergui.app", &args)
    } else {
        super::entries::desktop_entry(&args)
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
