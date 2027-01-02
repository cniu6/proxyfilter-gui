//! What the desktop window asks of the operating system, answered for a page.
//! Window handling belongs to the browser, so those calls do nothing; facts
//! about the computer come from the server.

use crate::remote;
use parking_lot::Mutex;
use serde_json::json;
use std::io;
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;
use web_time::Instant;

static INITIAL_AUTOSTART: Mutex<Option<bool>> = Mutex::new(None);
static LOCATION_BLOCKER: LazyLock<Mutex<LocationCache>> = LazyLock::new(Default::default);
const LOCATION_CACHE_TTL: Duration = Duration::from_secs(5);

#[derive(Default)]
struct LocationCache {
    value: Option<LocationAccessOutcome>,
    fetched_at: Option<Instant>,
    in_flight: bool,
}

/// Seed the initial sign-in autostart flag from `StartupMirror`.
pub(crate) fn seed_autostart(enabled: bool) {
    *INITIAL_AUTOSTART.lock() = Some(enabled);
}

/// Clear the cached location blocker after requesting access so the next check refreshes.
pub(crate) fn invalidate_location_blocker() {
    LOCATION_BLOCKER.lock().fetched_at = None;
}

#[path = "../../../proxyfilter/src/system/diagnostics.rs"]
mod diagnostics;
pub(crate) use diagnostics::{format_diagnostics, DiagnosticReport};
pub(crate) mod icons;
pub(crate) mod portal;
pub(crate) mod programs;
pub(crate) mod reveal;
pub(crate) mod window_pick;

fn failed(error: anyhow::Error) -> io::Error {
    io::Error::other(error.to_string())
}

fn on_server(method: &str, params: serde_json::Value) -> io::Result<()> {
    remote::call(method, params).map_err(failed)
}

pub(crate) fn activate_window(_: &gpui_kit::Window, _: Option<&str>) {}
pub(crate) fn activate_app() {}

pub(crate) fn autostart_enabled() -> bool {
    if let Some(seeded) = INITIAL_AUTOSTART.lock().take() {
        return seeded;
    }
    remote::get("autostart_enabled", json!(null))
}

pub(crate) async fn autostart_enabled_async() -> bool {
    remote::later("autostart_enabled", json!(null))
        .await
        .unwrap_or_default()
}

pub(crate) fn is_elevated() -> bool {
    crate::core::host().elevated
}

pub(crate) fn supports_memory_trim() -> bool {
    crate::core::host().memory_trim
}

pub(crate) fn trim_working_set() {}

pub(crate) fn hwnd_of(_: &gpui_kit::Window) -> Option<isize> {
    None
}
pub(crate) fn hide_hwnd(_: isize) {}
pub(crate) fn show_hwnd(_: isize) {}
pub(crate) fn set_window_above(_: isize, _: bool) {}
pub(crate) fn is_wayland_window(_: &gpui_kit::Window) -> bool {
    false
}
pub(crate) fn drop_x11_wm_frame(_: &gpui_kit::Window) -> bool {
    true
}
pub(crate) fn restore_placement(_: &gpui_kit::Window, _: gpui_kit::WindowBounds) {}
pub(crate) fn set_window_skip_taskbar(_: isize, _: bool) {}
pub(crate) fn is_window_hidden_or_minimized(_: &gpui_kit::Window) -> bool {
    web_sys::window()
        .and_then(|window| window.document())
        .is_some_and(|document| document.hidden())
}

/// Folders open on the computer that runs the program.
pub(crate) fn open_folder(path: &Path) -> io::Result<()> {
    on_server("open_folder", json!(path))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, Default)]
pub(crate) enum LocationAccessOutcome {
    Granted,
    Prompted,
    SystemLocationOff,
    AppLocationOff,
    DesktopAppLocationOff,
    DeniedOpenSettings,
    #[default]
    Unsupported,
}

pub(crate) fn location_blocker() -> Option<LocationAccessOutcome> {
    let mut cache = LOCATION_BLOCKER.lock();
    let stale = cache
        .fetched_at
        .is_none_or(|at| at.elapsed() >= LOCATION_CACHE_TTL);
    if stale && !cache.in_flight {
        cache.in_flight = true;
        cache.fetched_at = Some(Instant::now());
        drop(cache);
        remote::then::<Option<LocationAccessOutcome>>("location_blocker", json!(null), |answer| {
            let mut cache = LOCATION_BLOCKER.lock();
            cache.in_flight = false;
            if let Ok(next) = answer {
                if cache.value != next {
                    cache.value = next;
                    crate::core::wake_ui();
                }
            }
        });
        return LOCATION_BLOCKER.lock().value;
    }
    cache.value
}

pub(crate) fn request_location_access() -> LocationAccessOutcome {
    invalidate_location_blocker();
    remote::get("request_location_access", json!(null))
}

pub(crate) async fn request_location_access_async() -> LocationAccessOutcome {
    let outcome = remote::later("request_location_access", json!(null))
        .await
        .unwrap_or_default();
    invalidate_location_blocker();
    outcome
}

pub(crate) fn open_location_privacy() -> io::Result<()> {
    on_server("open_location_privacy", json!(null))
}

/// Open an `https://` page in a new tab.
pub(crate) fn open_url(url: &str) -> io::Result<()> {
    if !url.starts_with("https://") {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    new_tab(url)
}

fn valid_entry(entry: &str) -> bool {
    !entry.is_empty()
        && entry
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Load the console's page under its new entry path.
pub(crate) fn go_to_entry(entry: &str) {
    if !valid_entry(entry) {
        return;
    }
    if let Some(window) = web_sys::window() {
        let _ = window.location().replace(&format!("/{entry}/"));
    }
}

pub(crate) fn open_local_url(url: &str) -> io::Result<()> {
    let rest = url
        .strip_prefix("http://127.0.0.1:")
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let port_ends = rest.find('/').unwrap_or(rest.len());
    let port = &rest[..port_ends];
    if port.is_empty()
        || !port.bytes().all(|b| b.is_ascii_digit())
        || !port.parse::<u16>().is_ok_and(|p| p != 0)
        || !url
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/:.#=-_".contains(&b))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    new_tab(url)
}

fn new_tab(url: &str) -> io::Result<()> {
    web_sys::window()
        .and_then(|window| {
            window
                .open_with_url_and_target_and_features(url, "_blank", "noopener,noreferrer")
                .ok()
        })
        .map(|_| ())
        .ok_or_else(|| io::ErrorKind::Other.into())
}
