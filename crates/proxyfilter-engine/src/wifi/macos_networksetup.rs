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
#[cfg(target_os = "macos")]
use super::backend::{BackendCapabilities, WifiBackend};
#[cfg(target_os = "macos")]
use super::model::{ActionOutcome, AdapterState};
use super::model::{
    AdapterSnapshot, SavedNetwork, SignalQuality, UnavailableReason, VisibleNetwork, WifiSnapshot,
};
use std::collections::HashSet;

#[cfg(target_os = "macos")]
mod ffi;

#[cfg(all(test, target_os = "macos"))]
mod ffi_tests;

/// `CWErr` raw values from the public CoreWLAN SDK header. No error text is read.
const CW_NOT_PERMITTED: isize = -3930;
const CW_NOT_AVAILABLE: isize = -3903;
const CW_NO_POWER: isize = -3931;
const CW_TIMEOUT: isize = -3905;
const CW_NOT_FOUND: isize = -3924;
const CW_NO_NETWORK: isize = -3928;
const CW_NO_ASSOCIATION: isize = -3908;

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

/// The whole IEEE 802.11 identity must fit, even for non-UTF-8 names.
const MAX_SSID_BYTES: usize = 32;

fn valid_ssid_data_len(len: usize) -> Option<usize> {
    (1..=MAX_SSID_BYTES).contains(&len).then_some(len)
}

/// Resolve a CoreWLAN profile's raw SSID identity bytes.
/// Non-empty valid `ssidData` is authoritative; null or 0-length `ssidData`
/// (`Some(vec![])`) falls back to textual `ssid`; oversized/invalid `ssidData`
/// (`None`) is rejected without falling back.
pub(super) fn resolve_profile_ssid_key(
    ssid_data: Option<Vec<u8>>,
    ssid_text: Option<&str>,
) -> Option<Vec<u8>> {
    let bytes = ssid_data?;
    if valid_ssid_data_len(bytes.len()).is_some() {
        return Some(bytes);
    }
    let fallback = ssid_text?;
    valid_ssid_data_len(fallback.len())?;
    Some(fallback.as_bytes().to_vec())
}

/// Finalize a multi-interface snapshot: preserve any adapters that succeeded,
/// surface `first_error` only when every interface failed, and report
/// `NoAdapter` when the system exposed no Wi-Fi interfaces at all.
pub(super) fn finalize_snapshot(
    adapters: Vec<AdapterSnapshot>,
    first_error: Option<UnavailableReason>,
) -> Result<WifiSnapshot, UnavailableReason> {
    if !adapters.is_empty() {
        return Ok(WifiSnapshot {
            adapters,
            reason: None,
        });
    }
    if let Some(err) = first_error {
        return Err(err);
    }
    Ok(WifiSnapshot::failed(UnavailableReason::NoAdapter))
}

/// Decode one SSID as UTF-8 lossy, bounded and without control characters.
/// ssidData is authoritative; a missing value falls back to the textual ssid.
fn ssid_from_bytes(bytes: Option<&[u8]>, fallback: Option<&str>) -> Option<String> {
    let raw: &[u8] = match bytes {
        Some(b) if !b.is_empty() => b,
        _ => fallback?.as_bytes(),
    };
    valid_ssid_data_len(raw.len())?;
    let text: String = String::from_utf8_lossy(raw)
        .chars()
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
        let Some(ssid) = ssid_from_bytes(Some(ssid_bytes), None) else {
            continue;
        };
        if !seen.insert(id.clone()) {
            continue;
        }
        if let Some((_, rssi)) = visible.iter().find(|(bytes, _)| bytes == ssid_bytes) {
            out.push(SavedNetwork {
                id: id.clone(),
                ssid,
                signal: rssi_quality(*rssi),
                visible: true,
            });
        }
    }
    out
}

/// Build the read-only in-range list (saved and unsaved) from one scan result.
/// Raw SSID bytes decide whether a row matches a saved profile; unsaved rows
/// carry no id and are never reconnect candidates.
pub(super) fn visible_network_rows(
    saved: &[(String, Vec<u8>)],
    visible: &[(Vec<u8>, isize)],
    connected: Option<&str>,
) -> Vec<VisibleNetwork> {
    super::visible::merge_visible_networks(visible.iter().filter_map(|(bytes, rssi)| {
        let ssid = ssid_from_bytes(Some(bytes), None)?;
        Some(VisibleNetwork {
            connected: connected == Some(ssid.as_str()),
            saved: saved.iter().any(|(_, saved_bytes)| saved_bytes == bytes),
            ssid,
            signal: rssi_quality(*rssi),
        })
    }))
}

/// True only when Core Location grants Wi-Fi detail access. Status 3/4 are
/// authorizedAlways/authorizedWhenInUse; unknown future values are denied.
fn location_authorized(status: isize) -> bool {
    matches!(status, 3 | 4)
}

#[cfg(target_os = "macos")]
pub(super) fn request_location_authorization() -> super::LocationRequestOutcome {
    ffi::request_location_authorization()
}

#[cfg(target_os = "macos")]
pub(crate) struct MacosBackend;

#[cfg(target_os = "macos")]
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
        ffi::snapshot()
    }

    fn connect_saved(&self, adapter_id: &str, network_id: &str) -> ActionOutcome {
        ffi::connect_saved(adapter_id, network_id)
    }

    fn disconnect(&self, adapter_id: &str) -> ActionOutcome {
        ffi::disconnect(adapter_id)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        intersect_saved_with_visible, location_authorized, map_corewlan_error, rssi_quality,
        ssid_from_bytes, visible_network_rows, SignalQuality, UnavailableReason,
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
    fn visible_rows_include_unsaved_and_mark_saved_and_connected() {
        let saved = vec![("Home-uuid".into(), b"Home".to_vec())];
        let visible = vec![(b"Home".to_vec(), -50), (b"Guest".to_vec(), -80)];
        let rows = visible_network_rows(&saved, &visible, Some("Home"));
        assert_eq!(rows.len(), 2);
        assert!(rows[0].saved && rows[0].connected);
        assert!(!rows[1].saved && !rows[1].connected);
        assert_eq!(rows[1].ssid, "Guest");
        assert_eq!(rows[1].signal, SignalQuality::from_rssi(-80));
    }

    #[test]
    fn oversized_ssid_is_never_a_saved_network_or_a_truncated_identity() {
        let bytes = vec![b'a'; 33];
        assert!(ssid_from_bytes(Some(&bytes), Some("Home")).is_none());
        assert!(
            intersect_saved_with_visible(&[("bad".into(), bytes.clone())], &[(bytes, -50)])
                .is_empty()
        );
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
        assert_eq!(rssi_quality(-30), SignalQuality::new(100));
        assert_eq!(rssi_quality(-1), SignalQuality::new(100));
        assert_eq!(rssi_quality(0), SignalQuality::new(0));
        assert_eq!(rssi_quality(-101), SignalQuality::new(0));
        assert!(location_authorized(3));
        assert!(location_authorized(4));
        assert!(!location_authorized(0));
        assert!(!location_authorized(99));
    }

    #[test]
    fn errors_are_stable_and_never_carry_text() {
        // CWErr values from the public CoreWLAN SDK header.
        assert_eq!(map_corewlan_error(-3905, true), UnavailableReason::Timeout);
        assert_eq!(
            map_corewlan_error(-3930, true),
            UnavailableReason::AccessDenied
        );
        assert_eq!(
            map_corewlan_error(-3905, false),
            UnavailableReason::InvalidOutput
        );
        assert_eq!(
            map_corewlan_error(-999, true),
            UnavailableReason::ConnectFailed
        );
    }

    #[test]
    fn empty_or_null_ssid_data_falls_back_to_ssid_while_oversized_is_rejected() {
        assert_eq!(
            super::resolve_profile_ssid_key(Some(Vec::new()), Some("Home-5G")),
            Some(b"Home-5G".to_vec())
        );
        assert_eq!(
            super::resolve_profile_ssid_key(Some(b"Raw".to_vec()), Some("Other")),
            Some(b"Raw".to_vec())
        );
        assert_eq!(super::resolve_profile_ssid_key(None, Some("Home-5G")), None);
        assert_eq!(
            super::resolve_profile_ssid_key(Some(Vec::new()), Some("")),
            None
        );
        assert_eq!(
            super::resolve_profile_ssid_key(Some(Vec::new()), None),
            None
        );
    }

    #[test]
    fn finalize_snapshot_preserves_partial_adapters_and_fails_only_if_all_fail() {
        use super::super::model::{AdapterSnapshot, AdapterState};
        let ok_adapter = AdapterSnapshot {
            id: "en0".into(),
            label: "en0".into(),
            state: AdapterState::Disconnected,
            connected_ssid: None,
            networks: Vec::new(),
            visible_networks: Vec::new(),
            scan_restricted: None,
        };
        // One adapter failed scanning, another succeeded -> partial snapshot preserved.
        let partial =
            super::finalize_snapshot(vec![ok_adapter], Some(UnavailableReason::Timeout)).unwrap();
        assert_eq!(partial.adapters.len(), 1);
        assert_eq!(partial.adapters[0].id, "en0");
        assert_eq!(partial.reason, None);

        // Every interface failed -> surface the first error.
        assert_eq!(
            super::finalize_snapshot(Vec::new(), Some(UnavailableReason::Timeout)),
            Err(UnavailableReason::Timeout)
        );

        // Zero interfaces and no errors -> NoAdapter.
        let empty = super::finalize_snapshot(Vec::new(), None).unwrap();
        assert_eq!(empty.reason, Some(UnavailableReason::NoAdapter));
    }
}
