//! Opt-in automatic reconnect to *already saved* Wi-Fi networks.
//!
//! Scope and safety boundaries (see [docs/WIFI.md]):
//! - Disabled by default. No query or connection happens until explicitly enabled.
//! - Only networks that already have a saved profile on this device are used;
//!   this module never handles passwords, never joins an unknown network, and
//!   never writes OS settings, routing, DNS, system proxy or network policy.
//! - Queries and connections run on background threads with a hard deadline,
//!   bounded output and de-duplicated in-flight requests.
//! - Raw OS errors are reduced to [`UnavailableReason`]; no command output,
//!   profile XML, SSID, password or path is returned in an error.
//!
//! This module is pure observation plus a single reconnect action per adapter.
//! The application layer owns persistence, scheduling and the view state.

mod backend;
#[cfg(target_os = "linux")]
mod cmd;
#[cfg(target_os = "linux")]
mod linux_nmcli;
#[cfg(any(target_os = "macos", test))]
mod macos_networksetup;
mod model;
mod visible;
#[cfg(windows)]
mod windows_wlan;

#[allow(unused_imports)]
pub use backend::{BackendCapabilities, WifiBackend};
#[allow(unused_imports)]
pub use model::{
    ActionOutcome, AdapterSnapshot, AdapterState, SavedNetwork, SignalQuality, UnavailableReason,
    VisibleNetwork, WifiSnapshot, DEFAULT_POLL_SECS, MAX_ADAPTERS, MAX_NETWORKS_PER_ADAPTER,
    MAX_OUTPUT_BYTES, MAX_POLL_SECS, MAX_TEXT_CHARS, MIN_POLL_SECS, QUERY_TIMEOUT,
};

#[allow(unused_imports)]
use backend::UnsupportedBackend;
use std::sync::Arc;

/// Outcome of requesting OS location authorization for Wi-Fi scanning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocationRequestOutcome {
    Granted,
    Prompted,
    DeniedOpenSettings,
    Unsupported,
}

/// Request Core Location authorization on macOS. Other platforms return
/// [`LocationRequestOutcome::Unsupported`].
pub fn request_location_authorization() -> LocationRequestOutcome {
    #[cfg(target_os = "macos")]
    {
        macos_networksetup::request_location_authorization()
    }
    #[cfg(not(target_os = "macos"))]
    {
        LocationRequestOutcome::Unsupported
    }
}

/// Construct the real backend for this platform. The returned object is safe to
/// share and call from background threads only. On unsupported targets a no-op
/// backend reports [`UnavailableReason::UnsupportedPlatform`].
pub fn backend() -> Arc<dyn WifiBackend> {
    #[cfg(windows)]
    {
        Arc::new(windows_wlan::WindowsBackend)
    }
    #[cfg(target_os = "linux")]
    {
        Arc::new(linux_nmcli::LinuxNmcliBackend)
    }
    #[cfg(target_os = "macos")]
    {
        Arc::new(macos_networksetup::MacosBackend)
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        Arc::new(UnsupportedBackend)
    }
}

/// Query the current state synchronously. Call only on a background thread.
pub fn snapshot(backend: &dyn WifiBackend) -> Result<WifiSnapshot, UnavailableReason> {
    backend.snapshot().map(|mut s| {
        if s.adapters.len() > MAX_ADAPTERS {
            s.adapters.truncate(MAX_ADAPTERS);
        }
        if s.reason.is_none() && s.adapters.is_empty() {
            s.reason = Some(UnavailableReason::NoAdapter);
        }
        s
    })
}

/// Reconnect one adapter to a network id obtained from a prior [`snapshot`].
/// Call only on a background thread.
pub fn reconnect(backend: &dyn WifiBackend, adapter_id: &str, network_id: &str) -> ActionOutcome {
    backend.connect_saved(adapter_id, network_id)
}

/// Disconnect one adapter. Call only on a background thread.
pub fn disconnect(backend: &dyn WifiBackend, adapter_id: &str) -> ActionOutcome {
    backend.disconnect(adapter_id)
}

/// One saved network candidate with its configured priority (higher first).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub network_id: String,
    pub priority: i32,
}

/// Decide which saved network an adapter should reconnect to, if any.
///
/// Rules, in order:
/// 1. Do nothing while already connected to a preferred network; do not churn.
/// 2. Only consider networks that are currently visible and connectable and
///    appear in the configured priority list. Unknown networks are excluded.
/// 3. Pick the highest-priority visible candidate; ties break on signal.
/// 4. `excluded` holds networks that disappeared or failed on a recent attempt;
///    they are skipped this round so we degrade to the next candidate instead
///    of retrying a missing/failing one in a tight loop.
pub fn choose_candidate(
    connected_id: Option<&str>,
    networks: &[SavedNetwork],
    priorities: &[Candidate],
    excluded: &[String],
) -> Option<String> {
    choose_candidate_with_options(connected_id, networks, priorities, excluded, false)
}

/// Like [`choose_candidate`], optionally allowing saved networks whose
/// in-range visibility could not be verified because OS Wi-Fi scanning is
/// blocked by privacy permissions (`scan_restricted.is_some()`).
pub fn choose_candidate_with_options(
    connected_id: Option<&str>,
    networks: &[SavedNetwork],
    priorities: &[Candidate],
    excluded: &[String],
    allow_unscanned: bool,
) -> Option<String> {
    if connected_id.is_some() {
        return None;
    }
    let rank = |id: &str| {
        priorities
            .iter()
            .find(|c| c.network_id == id)
            .map(|c| c.priority)
    };
    networks
        .iter()
        .filter(|n| allow_unscanned || n.visible)
        .filter(|n| !excluded.iter().any(|x| x == &n.id))
        .filter_map(|n| rank(&n.id).map(|p| (p, n)))
        .max_by(|(pa, a), (pb, b)| pa.cmp(pb).then_with(|| a.signal.0.cmp(&b.signal.0)))
        .map(|(_, n)| n.id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(id: &str, signal: u8, visible: bool) -> SavedNetwork {
        SavedNetwork {
            id: id.into(),
            ssid: id.into(),
            signal: SignalQuality::new(signal as u32),
            visible,
        }
    }
    fn cand(id: &str, priority: i32) -> Candidate {
        Candidate {
            network_id: id.into(),
            priority,
        }
    }

    #[test]
    fn connected_adapter_is_left_alone() {
        let nets = [net("A", 90, true), net("B", 50, true)];
        assert!(choose_candidate(Some("A"), &nets, &[cand("A", 2), cand("B", 1)], &[]).is_none());
    }

    #[test]
    fn chooses_highest_priority_visible_saved_network() {
        let nets = [net("A", 90, true), net("B", 50, true), net("C", 99, false)];
        let priorities = [cand("C", 10), cand("B", 2), cand("A", 1)];
        assert_eq!(
            choose_candidate(None, &nets, &priorities, &[]).as_deref(),
            Some("B")
        );
    }

    #[test]
    fn ties_break_on_signal() {
        let nets = [net("A", 40, true), net("B", 80, true)];
        let priorities = [cand("A", 5), cand("B", 5)];
        assert_eq!(
            choose_candidate(None, &nets, &priorities, &[]).as_deref(),
            Some("B")
        );
    }

    #[test]
    fn disappeared_or_failed_candidate_degrades_to_next() {
        let nets = [net("A", 90, true), net("B", 50, true)];
        let priorities = [cand("A", 2), cand("B", 1)];
        assert_eq!(
            choose_candidate(None, &nets, &priorities, &["A".into()]).as_deref(),
            Some("B")
        );
        // If both are excluded there is no safe fallback (never join unknown).
        assert!(choose_candidate(None, &nets, &priorities, &["A".into(), "B".into()]).is_none());
    }

    #[test]
    fn unknown_network_is_never_selected() {
        let nets = [net("Stranger", 100, true)];
        assert!(choose_candidate(None, &nets, &[cand("Home", 1)], &[]).is_none());
    }

    #[test]
    fn reconnect_requires_visible_saved_and_configured() {
        let nets = [
            net("SavedVisible", 70, true),
            net("SavedHidden", 90, false),
            net("Stranger", 100, true),
        ];
        // Only explicit priorities are considered. "Stranger" is deliberately
        // absent even though it is visible and strong.
        let priorities = [cand("SavedHidden", 4), cand("SavedVisible", 3)];
        assert_eq!(
            choose_candidate(None, &nets, &priorities, &[]).as_deref(),
            Some("SavedVisible")
        );
        // Duplicate priority entries cannot raise a single network twice.
        let duplicates = [cand("SavedVisible", 1), cand("SavedVisible", 2)];
        assert_eq!(
            choose_candidate(None, &nets, &duplicates, &[]).as_deref(),
            Some("SavedVisible")
        );
        // Connected state always suppresses automatic churn.
        assert!(choose_candidate(Some("SavedVisible"), &nets, &priorities, &[]).is_none());
        // With scan_restricted fallback, unscanned saved profiles stay eligible.
        assert_eq!(
            choose_candidate_with_options(None, &nets, &priorities, &[], true).as_deref(),
            Some("SavedHidden")
        );
    }

    #[test]
    fn snapshot_reports_no_adapter_when_backend_returns_empty() {
        struct Empty;
        impl WifiBackend for Empty {
            fn capabilities(&self) -> BackendCapabilities {
                BackendCapabilities {
                    list: true,
                    connect_saved: true,
                    disconnect: true,
                    backend: "test-empty",
                }
            }
            fn snapshot(&self) -> Result<WifiSnapshot, UnavailableReason> {
                Ok(WifiSnapshot {
                    adapters: Vec::new(),
                    reason: None,
                })
            }
            fn connect_saved(&self, _: &str, _: &str) -> ActionOutcome {
                ActionOutcome::NoOp
            }
            fn disconnect(&self, _: &str) -> ActionOutcome {
                ActionOutcome::NoOp
            }
        }
        let snapped = snapshot(&Empty).unwrap();
        assert_eq!(snapped.reason, Some(UnavailableReason::NoAdapter));
    }
}
