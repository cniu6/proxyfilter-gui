//! System tray integration. Windows hosts a lightweight Win32 worker thread so
//! Explorer shell pauses never block the GPU render loop; macOS owns a menu-bar
//! status item on the AppKit main thread; Linux uses StatusNotifier over D-Bus.
//! Other desktops fall back to a stub and the interface says honestly that no
//! tray exists there.
mod glyph;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod stub;
#[cfg(windows)]
mod win;

#[cfg(target_os = "linux")]
use linux as imp;
#[cfg(target_os = "macos")]
use mac as imp;
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
use stub as imp;
#[cfg(windows)]
use win as imp;

use std::path::Path;

pub(crate) fn instance_tag(data_dir: &Path) -> String {
    let canonical = std::fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    let text = canonical.to_string_lossy();
    // FNV-1a 64-bit hash over normalized path bytes keeps Win32 titles free of raw paths.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        let folded = if cfg!(windows) {
            byte.to_ascii_lowercase()
        } else {
            byte
        };
        hash ^= u64::from(folded);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("ProxyFilterTray-{hash:016x}")
}

/// Whether this desktop offers a real tray the window can retreat into.
pub(crate) fn tray_supported() -> bool {
    cfg!(any(windows, target_os = "linux", target_os = "macos"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TrayEvent {
    Show(Option<String>),
    Hide,
    RestartGui,
    Exit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum TrayStatus {
    Running,
    #[default]
    Idle,
    Degraded,
}

#[derive(Clone)]
pub(crate) struct TrayLabels {
    pub(crate) tip: &'static str,
    pub(crate) open: &'static str,
    pub(crate) hide: &'static str,
    pub(crate) restart_gui: &'static str,
    pub(crate) exit: &'static str,
}

// The browser-window version finds a running copy through its saved settings.
#[cfg_attr(not(feature = "desktop"), allow(unused_imports))]
pub(crate) use imp::{wake_existing, TrayHandle};

/// Process-global wake channel registered when the tray spawns, so a Dock-icon
/// or relaunch reopen can surface the window through the same drain loop as
/// tray clicks without touching window handles.
static SHOW_SIGNAL: std::sync::OnceLock<std::sync::mpsc::Sender<TrayEvent>> =
    std::sync::OnceLock::new();

pub(crate) fn register_show_signal(sender: std::sync::mpsc::Sender<TrayEvent>) {
    let _ = SHOW_SIGNAL.set(sender);
}

/// Ask the running instance to surface its window; a no-op before the tray
/// exists or on desktops without one.
pub(crate) fn request_show() {
    if let Some(sender) = SHOW_SIGNAL.get() {
        let _ = sender.send(TrayEvent::Show(None));
    }
}

/// Ask the live instance to exit through the tray drain loop so preferences
/// save first. Returns false when no tray drain is registered.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn request_exit() -> bool {
    if let Some(sender) = SHOW_SIGNAL.get() {
        sender.send(TrayEvent::Exit).is_ok()
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::instance_tag;

    #[test]
    fn instance_tag_is_deterministic_and_free_of_raw_paths() {
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        let tag_a1 = instance_tag(dir_a.path());
        let tag_a2 = instance_tag(
            &dir_a
                .path()
                .join("..")
                .join(dir_a.path().file_name().unwrap()),
        );
        let tag_b = instance_tag(dir_b.path());
        assert_eq!(tag_a1, tag_a2);
        assert_ne!(tag_a1, tag_b);
        assert!(tag_a1.starts_with("ProxyFilterTray-"));
        assert!(!tag_a1.contains(dir_a.path().to_str().unwrap()));
    }
}
