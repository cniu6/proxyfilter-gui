//! One shared rule for the read-only "in range" list on every platform.
//!
//! A scan reports one row per access point, so a dual-band router or a mesh
//! shows the same SSID several times with different signal and state. Keeping
//! only the first row (scan order) could hide the stronger band or drop the
//! saved/connected marks. Every backend therefore hands its raw rows here.

use super::model::{VisibleNetwork, MAX_NETWORKS_PER_ADAPTER};

/// Fold rows that share an SSID into one: the strongest signal wins and the
/// saved/connected marks are combined. The result lists the connected network
/// first, then by signal (strongest first), then by SSID, and is bounded by
/// [`MAX_NETWORKS_PER_ADAPTER`]. Empty SSIDs (hidden networks) are dropped.
#[cfg_attr(
    not(any(windows, target_os = "linux", target_os = "macos", test)),
    allow(dead_code)
)]
pub(crate) fn merge_visible_networks(
    rows: impl IntoIterator<Item = VisibleNetwork>,
) -> Vec<VisibleNetwork> {
    let mut merged: Vec<VisibleNetwork> = Vec::new();
    for row in rows {
        if row.ssid.is_empty() {
            continue;
        }
        match merged.iter_mut().find(|known| known.ssid == row.ssid) {
            Some(known) => {
                known.signal = known.signal.max(row.signal);
                known.saved |= row.saved;
                known.connected |= row.connected;
            }
            None => merged.push(row),
        }
    }
    merged.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then(b.signal.cmp(&a.signal))
            .then_with(|| a.ssid.cmp(&b.ssid))
    });
    merged.truncate(MAX_NETWORKS_PER_ADAPTER);
    merged
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wifi::model::SignalQuality;

    fn row(ssid: &str, signal: u32, saved: bool, connected: bool) -> VisibleNetwork {
        VisibleNetwork {
            ssid: ssid.to_owned(),
            signal: SignalQuality::new(signal),
            saved,
            connected,
        }
    }

    #[test]
    fn duplicate_ssids_keep_the_strongest_signal_and_both_marks() {
        let out = merge_visible_networks([
            row("Home", 30, false, false),
            row("Cafe", 80, false, false),
            row("Home", 90, true, false),
            row("Home", 10, false, true),
            row("", 99, false, false),
        ]);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0], row("Home", 90, true, true));
        assert_eq!(out[1], row("Cafe", 80, false, false));
    }

    #[test]
    fn order_is_connected_then_signal_then_name_and_bounded() {
        let mut rows: Vec<_> = (0..MAX_NETWORKS_PER_ADAPTER + 5)
            .map(|i| row(&format!("n{i:03}"), 50, false, false))
            .collect();
        rows.push(row("weak-but-connected", 5, true, true));
        rows.push(row("strong", 99, false, false));
        let out = merge_visible_networks(rows);
        assert_eq!(out.len(), MAX_NETWORKS_PER_ADAPTER);
        assert_eq!(out[0].ssid, "weak-but-connected");
        assert_eq!(out[1].ssid, "strong");
        assert_eq!(out[2].ssid, "n000");
        assert_eq!(out[3].ssid, "n001");
    }
}
