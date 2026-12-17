//! macOS Wi-Fi backend using public CoreWLAN APIs.
//!
//! `CWWiFiClient` enumerates interfaces; `CWInterface.configuration.networkProfiles`
//! supplies saved SSIDs, `scanForNetworksWithSSID:includeHidden:error:` supplies
//! in-range networks, RSSI and current SSID. Association uses
//! `associateToNetwork:password:error:` with a `nil` password (never reads or
//! stores credentials); `disassociate` leaves saved profiles untouched.
//!
//! Core Location authorization is checked but never requested: without user
//! permission the backend fails with `AccessDenied` instead of fabricating an
//! empty network list. The framework is linked directly (no `networksetup`
//! subprocess and no shell); only the Objective-C runtime is called, on a
//! background thread. All raw errors are reduced to stable reason codes.
//!
//! Exact mappings and error handling are tested by pure helper functions.

#[cfg(target_os = "macos")]
use super::backend::bounded_adapter;
use super::backend::{BackendCapabilities, WifiBackend};
use super::model::{
    ActionOutcome, SavedNetwork, SignalQuality, UnavailableReason, WifiSnapshot, MAX_TEXT_CHARS,
};
#[cfg(target_os = "macos")]
use super::model::{AdapterSnapshot, AdapterState};
use std::collections::HashSet;

#[cfg(target_os = "macos")]
mod ffi;

/// CoreWLAN NSError codes are negative; no error text is ever read.
const CW_NOT_PERMITTED: isize = -9;
const CW_NOT_AVAILABLE: isize = -10;
const CW_NO_POWER: isize = -13;
const CW_TIMEOUT: isize = -5;
const CW_NOT_FOUND: isize = -16;
const CW_NO_NETWORK: isize = -33;
const CW_NO_ASSOCIATION: isize = -25;

/// Map a CoreWLAN error to a stable reason without reading its description.
fn map_corewlan_error(code: isize, domain_is_corewlan: bool) -> UnavailableReason {
    if !domain_is_corewlan {
        return UnavailableReason::InvalidOutput;
    }
    match code {
        CW_NOT_PERMITTED => UnavailableReason::AccessDenied,
        CW_NOT_AVAILABLE | CW_NO_POWER => UnavailableReason::AdapterDisabled,
        CW_TIMEOUT => UnavailableReason::Timeout,
        CW_NOT_FOUND | CW_NO_NETWORK | CW_NO_ASSOCIATION => UnavailableReason::ProfileMissing,
        _ => UnavailableReason::ConnectFailed,
    }
}

/// Convert macOS RSSI dBm to our bounded quality value.
fn rssi_quality(rssi: isize) -> SignalQuality {
    SignalQuality::from_rssi(rssi)
}

/// Decode one SSID as UTF-8 lossy, bounded and without control characters.
/// ssidData is authoritative; a missing value falls back to the textual ssid.
fn ssid_from_bytes(bytes: Option<&[u8]>, fallback: Option<&str>) -> Option<String> {
    let raw: &[u8] = match bytes {
        Some(b) if !b.is_empty() => b,
        _ => fallback?.as_bytes(),
    };
    let text: String = String::from_utf8_lossy(raw)
        .chars()
        .take(MAX_TEXT_CHARS)
        .filter(|c| !c.is_control())
        .collect();
    (!text.is_empty()).then_some(text)
}

/// Exact saved/in-range intersection. Profiles are opaque ids; scan matches by
/// raw SSID bytes so case, punctuation and hidden-network names are preserved.
fn intersect_saved_with_visible(
    saved: &[(String, Vec<u8>)],
    visible: &[(Vec<u8>, isize)],
) -> Vec<SavedNetwork> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (id, ssid_bytes) in saved {
        if !seen.insert(id.clone()) {
            continue;
        }
        if let Some((_, rssi)) = visible.iter().find(|(bytes, _)| bytes == ssid_bytes) {
            out.push(SavedNetwork {
                id: id.clone(),
                ssid: ssid_from_bytes(Some(ssid_bytes), None).unwrap_or_default(),
                signal: rssi_quality(*rssi),
                visible: true,
            });
        }
    }
    out
}

/// True only when Core Location grants Wi-Fi detail access. Status 3/4 are
/// authorizedAlways/authorizedWhenInUse; unknown future values are denied.
fn location_authorized(status: isize) -> bool {
    matches!(status, 3 | 4)
}

#[cfg(target_os = "macos")]
fn snapshot_platform() -> Result<WifiSnapshot, UnavailableReason> {
    if !location_authorized(ffi::location_authorization_status()) {
        return Err(UnavailableReason::AccessDenied);
    }
    ffi::snapshot()
}

#[cfg(not(target_os = "macos"))]
fn snapshot_platform() -> Result<WifiSnapshot, UnavailableReason> {
    Err(UnavailableReason::UnsupportedPlatform)
}

#[cfg(target_os = "macos")]
fn connect_platform(adapter_id: &str, network_id: &str) -> ActionOutcome {
    ffi::connect_saved(adapter_id, network_id)
}

#[cfg(not(target_os = "macos"))]
fn connect_platform(_adapter_id: &str, _network_id: &str) -> ActionOutcome {
    ActionOutcome::Failed(UnavailableReason::UnsupportedPlatform)
}

#[cfg(target_os = "macos")]
fn disconnect_platform(adapter_id: &str) -> ActionOutcome {
    ffi::disconnect(adapter_id)
}

#[cfg(not(target_os = "macos"))]
fn disconnect_platform(_adapter_id: &str) -> ActionOutcome {
    ActionOutcome::Failed(UnavailableReason::UnsupportedPlatform)
}

pub(crate) struct MacosBackend;

impl WifiBackend for MacosBackend {
    fn capabilities(&self) -> BackendCapabilities {
        BackendCapabilities {
            list: true,
            connect_saved: true,
            disconnect: true,
            backend: "macos-corewlan",
        }
    }

    fn snapshot(&self) -> Result<WifiSnapshot, UnavailableReason> {
        snapshot_platform()
    }

    fn connect_saved(&self, adapter_id: &str, network_id: &str) -> ActionOutcome {
        connect_platform(adapter_id, network_id)
    }

    fn disconnect(&self, adapter_id: &str) -> ActionOutcome {
        disconnect_platform(adapter_id)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        intersect_saved_with_visible, location_authorized, map_corewlan_error, rssi_quality,
        ssid_from_bytes, SignalQuality, UnavailableReason, CW_NOT_PERMITTED,
    };

    #[test]
    fn saved_profiles_are_intersected_with_visible_ssids() {
        let saved = vec![
            ("Home-uuid".into(), b"Home".to_vec()),
            ("Cafe:24".into(), b"Cafe:24".to_vec()),
            ("Work".into(), b"Work".to_vec()),
        ];
        let visible = vec![(b"Home".to_vec(), -50), (b"Cafe:24".to_vec(), -80)];
        let nets = intersect_saved_with_visible(&saved, &visible);
        assert_eq!(nets.len(), 2);
        assert_eq!(nets[0].id, "Home-uuid");
        assert_eq!(nets[0].signal, SignalQuality::new(83));
        assert_eq!(nets[1].id, "Cafe:24");
        assert!(nets.iter().all(|n| n.visible));
    }

    #[test]
    fn missing_ssid_data_falls_back_to_text() {
        assert_eq!(
            ssid_from_bytes(None, Some("Home-5G")).as_deref(),
            Some("Home-5G")
        );
        assert_eq!(
            ssid_from_bytes(Some(b""), Some("Home")).as_deref(),
            Some("Home")
        );
        assert!(ssid_from_bytes(None, None).is_none());
        assert_eq!(
            ssid_from_bytes(Some("a\nb".as_bytes()), None).as_deref(),
            Some("ab")
        );
    }

    #[test]
    fn rssi_and_permission_mapping_are_conservative() {
        assert_eq!(rssi_quality(-50), SignalQuality::new(83));
        assert_eq!(rssi_quality(0), SignalQuality::new(0));
        assert!(location_authorized(3));
        assert!(location_authorized(4));
        assert!(!location_authorized(0));
        assert!(!location_authorized(99));
    }

    #[test]
    fn errors_are_stable_and_never_carry_text() {
        assert_eq!(
            map_corewlan_error(CW_NOT_PERMITTED, true),
            UnavailableReason::AccessDenied
        );
        assert_eq!(
            map_corewlan_error(-9, false),
            UnavailableReason::InvalidOutput
        );
        assert_eq!(
            map_corewlan_error(-999, true),
            UnavailableReason::ConnectFailed
        );
    }
}
