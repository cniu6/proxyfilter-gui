//! The boot service of the computer that runs the program.

use crate::remote;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io;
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

#[derive(Debug)]
pub(crate) enum ServiceError {
    AccessDenied,
    EncryptedProfile,
    UnsafePath,
    Unsupported,
    Io(io::Error),
}

fn act(name: &str) -> Result<(), ServiceError> {
    match remote::call::<String>("service_action", json!(name)) {
        Ok(outcome) => match outcome.as_str() {
            "ok" => Ok(()),
            "AccessDenied" => Err(ServiceError::AccessDenied),
            "EncryptedProfile" => Err(ServiceError::EncryptedProfile),
            "UnsafePath" => Err(ServiceError::UnsafePath),
            "Unsupported" => Err(ServiceError::Unsupported),
            other => Err(ServiceError::Io(io::Error::other(other.to_owned()))),
        },
        Err(error) => Err(ServiceError::Io(io::Error::other(error.to_string()))),
    }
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

pub(crate) fn install(_: &Path) -> Result<(), ServiceError> {
    act("install")
}

pub(crate) fn install_and_start(_: &Path) -> Result<(), ServiceError> {
    act("install_and_start")
}

pub(crate) fn start() -> Result<(), ServiceError> {
    act("start")
}

pub(crate) fn stop() -> Result<(), ServiceError> {
    act("stop")
}

pub(crate) fn uninstall() -> Result<(), ServiceError> {
    act("uninstall")
}
