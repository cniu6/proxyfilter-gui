//! The boot service of the computer that runs the program.

use crate::remote;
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

pub(crate) fn query_status() -> ServiceState {
    remote::get("service_status", json!(null))
}

pub(crate) fn is_boot_service_enabled() -> bool {
    remote::get("service_enabled", json!(null))
}

pub(crate) fn pending_changes(_: &Path) -> bool {
    remote::get("service_pending_changes", json!(null))
}

pub(crate) fn manual_install_command(_: &Path) -> Option<String> {
    remote::get("service_manual_command", json!(null))
}

pub(crate) fn manual_uninstall_command(_: &Path) -> Option<String> {
    remote::get("service_uninstall_command", json!(null))
}
