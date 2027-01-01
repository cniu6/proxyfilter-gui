//! The window's view of the core, mirrored from the server.
//!
//! The desktop code reads the core directly and often, so the page keeps the
//! server's last answer and refreshes it on a timer. Anything that changes
//! something is a call, followed by another look.

#[path = "../../../proxyfilter/src/core/shared.rs"]
pub(crate) mod shared;

mod facade;
mod rules;

pub(crate) use facade::UnifiedCore;
pub(crate) use shared::HostFacts;
pub use shared::{AppCommand, CommandState};
pub(crate) use shared::{ExitCheck, ExitRoute, Layer};

use parking_lot::{Mutex, RwLock};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, OnceLock};

static UI_FILES_CACHE: LazyLock<RwLock<HashMap<String, Option<String>>>> =
    LazyLock::new(Default::default);
static UI_FILE_WRITES: LazyLock<Mutex<HashMap<String, FileWriteState>>> =
    LazyLock::new(Default::default);
static WAKE_UI: OnceLock<Arc<tokio::sync::Notify>> = OnceLock::new();

#[derive(Default)]
struct FileWriteState {
    in_flight: bool,
    pending: Option<String>,
}

/// Register the coalesced redraw notifier used by async background callbacks.
pub(crate) fn install_wake_ui(notify: Arc<tokio::sync::Notify>) {
    let _ = WAKE_UI.set(notify);
}

/// Request a coalesced UI redraw after an asynchronous reply arrives.
pub(crate) fn wake_ui() {
    if let Some(notify) = WAKE_UI.get() {
        notify.notify_one();
    }
}

/// Seed a cached UI file (`ui_prefs.toml` or `profile_order.json`) from the
/// initial startup mirror so startup reads avoid synchronous XHRs.
pub(crate) fn seed_ui_file(name: &str, content: Option<String>) {
    UI_FILES_CACHE.write().insert(name.to_owned(), content);
}

/// The computer the program runs on, as last seen.
pub(crate) fn host() -> HostFacts {
    facade::HOST.read().clone()
}

/// The server's operating system, so the page follows the window beside it.
pub(crate) fn os_is(name: &str) -> bool {
    facade::HOST.read().os == name
}

pub(crate) fn known_os() -> bool {
    ["windows", "linux", "macos"].into_iter().any(os_is)
}

pub(crate) use crate::files::save as write_private;
pub(crate) use crate::files::{open as open_file, pick as pick_file, save as save_file};

/// End the program that serves the page, then close the page.
pub(crate) fn quit_program() {
    if crate::remote::call::<()>("quit", serde_json::Value::Null).is_ok() {
        if let Some(window) = web_sys::window() {
            let _ = window.close();
        }
    }
}

fn name_of(path: &std::path::Path) -> std::io::Result<&str> {
    path.file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| std::io::ErrorKind::InvalidInput.into())
}

/// The window's own small files, served from the in-memory cache populated at startup.
pub(crate) fn read_ui_file(path: &std::path::Path) -> std::io::Result<String> {
    let name = name_of(path)?;
    if let Some(cached) = UI_FILES_CACHE.read().get(name) {
        return cached
            .clone()
            .ok_or_else(|| std::io::ErrorKind::NotFound.into());
    }
    let loaded = crate::remote::call::<Option<String>>("read_ui_file", serde_json::json!([name]))
        .map_err(std::io::Error::other)?;
    UI_FILES_CACHE
        .write()
        .insert(name.to_owned(), loaded.clone());
    loaded.ok_or_else(|| std::io::ErrorKind::NotFound.into())
}

fn start_ui_file_write(name: String, text: String) {
    let next_name = name.clone();
    crate::remote::then::<()>(
        "write_ui_file",
        serde_json::json!([name, text]),
        move |_| {
            let follow_up = {
                let mut writes = UI_FILE_WRITES.lock();
                if let Some(state) = writes.get_mut(&next_name) {
                    if let Some(pending) = state.pending.take() {
                        Some((next_name.clone(), pending))
                    } else {
                        state.in_flight = false;
                        None
                    }
                } else {
                    None
                }
            };
            if let Some((name, text)) = follow_up {
                start_ui_file_write(name, text);
            }
        },
    );
}

/// Update the local cache immediately and persist asynchronously, coalescing
/// bursts so preferences saves never stall the browser main thread.
pub(crate) fn write_ui_file(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    let name = name_of(path)?.to_owned();
    let content = text.to_owned();
    UI_FILES_CACHE
        .write()
        .insert(name.clone(), Some(content.clone()));
    let dispatch = {
        let mut writes = UI_FILE_WRITES.lock();
        let state = writes.entry(name.clone()).or_default();
        if state.in_flight {
            state.pending = Some(content);
            None
        } else {
            state.in_flight = true;
            Some((name, content))
        }
    };
    if let Some((name, content)) = dispatch {
        start_ui_file_write(name, content);
    }
    Ok(())
}

pub(crate) mod ports {
    pub(crate) use super::shared::PortStats;
}
pub(crate) mod net_check {
    pub(crate) use super::shared::{parse_host_port, Reached, Resolved, DEFAULT_CHECK_TARGET};
}
pub(crate) mod ip_info {
    pub(crate) use super::shared::{
        local_place, short_name, Attribution, Carrier, CountryCode, LookupState, NodeIps, OwnIps,
        Place,
    };
}
pub(crate) mod cli {
    pub(crate) fn default_data_dir() -> std::path::PathBuf {
        super::host().default_data_dir
    }
}
pub(crate) mod cli_cmd {
    pub(crate) use super::shared::agent_prompt_for;

    pub(crate) fn current_exe_display() -> String {
        super::host().exe
    }
}
pub(crate) mod startup_scripts;
pub(crate) mod task;
pub(crate) mod update;
pub(crate) mod wifi;
