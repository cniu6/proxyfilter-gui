//! The window's view of the core, mirrored from the server.
//!
//! The desktop code reads the core directly and often, so the page keeps the
//! server's last answer and refreshes it on a timer. Anything that changes
//! something is a call, followed by another look.

#[path = "../../../proxyfilter/src/core/shared.rs"]
mod shared;

mod facade;
mod rules;

pub(crate) use facade::UnifiedCore;
pub(crate) use shared::HostFacts;
pub use shared::{AppCommand, CommandState};
pub(crate) use shared::{ExitCheck, ExitRoute, Layer};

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

/// The window's own small files, which stay on the server.
pub(crate) fn read_ui_file(path: &std::path::Path) -> std::io::Result<String> {
    crate::remote::call::<Option<String>>("read_ui_file", serde_json::json!([name_of(path)?]))
        .map_err(std::io::Error::other)?
        .ok_or_else(|| std::io::ErrorKind::NotFound.into())
}

pub(crate) fn write_ui_file(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    crate::remote::call("write_ui_file", serde_json::json!([name_of(path)?, text]))
        .map_err(std::io::Error::other)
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
