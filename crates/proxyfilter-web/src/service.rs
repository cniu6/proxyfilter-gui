//! The boot service of the computer that runs the program.

use crate::remote;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub(crate) enum ServiceState {
    NotInstalled,
    Stopped,
    Running,
    Pending,
    #[default]
    Unknown,
}

static INITIAL_STATE: Mutex<Option<ServiceState>> = Mutex::new(None);

/// Seed the initial service state parsed from `StartupMirror`.
pub(crate) fn seed_status(raw: &str) {
    let state = match raw {
        "NotInstalled" => ServiceState::NotInstalled,
        "Stopped" => ServiceState::Stopped,
        "Running" => ServiceState::Running,
        "Pending" => ServiceState::Pending,
        _ => ServiceState::Unknown,
    };
    *INITIAL_STATE.lock() = Some(state);
}

/// The server's refusal, with its code and words.
pub(crate) struct ServiceError(anyhow::Error);

impl ServiceError {
    pub(crate) fn report(self) -> anyhow::Error {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub(crate) enum BootStart {
    Done,
    NeedsAdmin,
    SignInOnly,
}

pub(crate) fn set_boot_start(on: bool, _: &Path) -> Result<BootStart, ServiceError> {
    remote::call("set_boot_start", json!(on)).map_err(ServiceError)
}

pub(crate) async fn set_boot_start_async(on: bool) -> Result<BootStart, ServiceError> {
    remote::later("set_boot_start", json!(on))
        .await
        .map_err(ServiceError)
}

pub(crate) fn query_status() -> ServiceState {
    if let Some(seeded) = INITIAL_STATE.lock().take() {
        return seeded;
    }
    remote::get("service_status", json!(null))
}

pub(crate) async fn query_status_async() -> ServiceState {
    remote::later("service_status", json!(null))
        .await
        .unwrap_or_default()
}

pub(crate) fn is_boot_service_enabled() -> bool {
    remote::get("service_enabled", json!(null))
}

pub(crate) async fn is_boot_service_enabled_async() -> bool {
    remote::later("service_enabled", json!(null))
        .await
        .unwrap_or_default()
}

pub(crate) fn pending_changes(_: &Path) -> bool {
    remote::get("service_pending_changes", json!(null))
}

pub(crate) async fn pending_changes_async() -> bool {
    remote::later("service_pending_changes", json!(null))
        .await
        .unwrap_or_default()
}

pub(crate) fn manual_install_command(_: &Path) -> Option<String> {
    crate::core::host().manual_install_command
}

pub(crate) fn manual_uninstall_command(_: &Path) -> Option<String> {
    crate::core::host().manual_uninstall_command
}
