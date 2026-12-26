//! The window's view of the core, mirrored from the server.
//!
//! The desktop code reads the core directly and often. Here a snapshot is kept
//! up to date by polling, and anything that changes something is a call.

#[path = "../../../proxyfilter/src/core/shared.rs"]
mod shared;

pub use shared::{AppCommand, CommandState};
pub(crate) use shared::ExitCheck;

pub(crate) mod ports {
    pub(crate) use super::shared::PortStats;
}
pub(crate) mod net_check {
    pub(crate) use super::shared::{parse_host_port, Reached, Resolved, DEFAULT_CHECK_TARGET};
}
pub(crate) mod ip_info {
    pub(crate) use super::shared::{
        Attribution, CountryCode, Lookup, LookupState, NodeIps, OwnIps,
    };
}
