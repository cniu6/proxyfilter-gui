//! The server checks for releases. Downloading and installing replace the
//! program that serves this page, so they stay with the desktop window.

pub(crate) use super::shared::{Asset, Check, Fault, Kind, Release, UpdateRoute};
pub(crate) use super::task::Cancel;

/// Nothing is ever downloaded here.
pub(crate) enum Download {}

/// The server's check, with a failure named by its code.
pub(crate) type Checked = Result<(Check, UpdateRoute), Fault>;

pub(crate) fn fault(code: &str) -> Fault {
    [
        Fault::Proxy,
        Fault::Network,
        Fault::RateLimit,
        Fault::Metadata,
        Fault::InvalidAsset,
        Fault::Storage,
        Fault::Elevated,
        Fault::Install,
    ]
    .into_iter()
    .find(|fault| fault.code() == code)
    .unwrap_or(Fault::Network)
}
