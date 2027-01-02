//! Runtime isolation between the long-lived Core + Tray host process and the
//! native GPUI window child process on Windows, Linux, and macOS.
//!
//! Both processes run from the same `proxyfilter` executable. The host owns
//! `UnifiedCore`, `WifiController`, `TrayHandle`, and an owner-only local
//! transport endpoint (Windows Named Pipe with SDDL DACL or Unix `0600` socket
//! with peer UID check). The child receives its endpoint and a 256-bit session
//! token over `stdin` (never on argv or disk) and exits immediately on `stdin`
//! EOF, Job Object close (Windows), `PR_SET_PDEATHSIG` (Linux), or `kqueue`
//! `EVFILT_PROC`/`NOTE_EXIT` (macOS).

#[cfg(feature = "desktop")]
pub(crate) mod client;
#[cfg(feature = "desktop")]
mod client_rules;
#[cfg(feature = "desktop")]
mod client_telemetry;
#[cfg(feature = "desktop")]
pub(crate) mod client_wifi;
#[cfg(all(
    feature = "desktop",
    any(windows, target_os = "linux", target_os = "macos")
))]
mod host;
#[cfg(feature = "desktop")]
pub(crate) mod protocol;
#[cfg(feature = "desktop")]
mod supervisor;
#[cfg(feature = "desktop")]
pub(crate) mod transport;

#[cfg(feature = "desktop")]
pub(crate) use protocol::{GuiExitIntent, HostToGuiCmd};

#[cfg(all(
    feature = "desktop",
    any(windows, target_os = "linux", target_os = "macos")
))]
pub(crate) use host::{run_host, run_unlock_host};

/// Hidden subprocess flag for the isolated native GPUI window client.
pub(crate) const UI_CLIENT_FLAG: &str = "--ui-client";
/// Hidden subprocess flag for the short-lived encrypted-profile unlock window.
pub(crate) const UI_UNLOCK_FLAG: &str = "--ui-unlock";

/// Dispatch hidden GUI subprocess flags before locking any data directory.
#[cfg(feature = "desktop")]
pub(crate) fn run_hidden_command(args: &[std::ffi::OsString]) -> Option<anyhow::Result<()>> {
    let [only] = args else { return None };
    match only.to_str()? {
        UI_CLIENT_FLAG => Some(client::start_gui_client()),
        UI_UNLOCK_FLAG => Some(client::start_unlock_client()),
        _ => None,
    }
}
