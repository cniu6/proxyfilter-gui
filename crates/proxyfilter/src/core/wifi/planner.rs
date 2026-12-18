//! Pure reconnect planning over a cached snapshot. No OS call and no state
//! mutation, so the failover behaviour is fully unit-testable.

use super::store::WifiConfig;
use proxyfilter_engine::wifi::{choose_candidate, AdapterState, Candidate, WifiSnapshot};
use std::collections::HashSet;

/// Only explicitly ranked profiles are eligible. A connected, unmanaged SSID
/// is left alone. Return to a preferred in-range profile from a ranked fallback.
pub(super) fn plan_reconnects(
    snap: &WifiSnapshot,
    cfg: &WifiConfig,
    excluded: &HashSet<(String, String)>,
) -> Vec<(String, String)> {
    if !cfg.enabled {
        return Vec::new();
    }
    let mut plan = Vec::new();
    for adapter in &snap.adapters {
        let mut priorities: Vec<Candidate> = cfg.candidates(&adapter.id);
        match adapter.state {
            AdapterState::Disconnected => {}
            AdapterState::Connected => {
                let Some(ssid) = adapter.connected_ssid.as_deref() else {
                    continue;
                };
                let Some(rank) = priorities.iter().position(|c| {
                    adapter
                        .networks
                        .iter()
                        .any(|n| n.ssid == ssid && n.id == c.network_id)
                }) else {
                    continue;
                };
                priorities.truncate(rank);
            }
            _ => continue,
        }
        let exclusions: Vec<_> = excluded
            .iter()
            .filter(|(id, _)| id == &adapter.id)
            .map(|(_, net)| net.clone())
            .collect();
        if let Some(id) = choose_candidate(None, &adapter.networks, &priorities, &exclusions) {
            plan.push((adapter.id.clone(), id));
        }
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::wifi::store::AdapterPreference;
    use proxyfilter_engine::wifi::{AdapterSnapshot, AdapterState, SavedNetwork, SignalQuality};

    fn adapter(id: &str, connected: Option<&str>, nets: &[&str]) -> AdapterSnapshot {
        AdapterSnapshot {
            id: id.into(),
            label: id.into(),
            state: if connected.is_some() {
                AdapterState::Connected
            } else {
                AdapterState::Disconnected
            },
            connected_ssid: connected.map(|s| s.into()),
            networks: nets
                .iter()
                .map(|n| SavedNetwork {
                    id: (*n).into(),
                    ssid: (*n).into(),
                    signal: SignalQuality::new(50),
                    visible: true,
                })
                .collect(),
            visible_networks: Vec::new(),
        }
    }

    #[test]
    fn plan_skips_connected_and_excluded() {
        let snap = WifiSnapshot {
            adapters: vec![
                adapter("wlan0", Some("Home"), &["Home", "Work"]),
                adapter("wlan1", None, &["A", "B"]),
            ],
            reason: None,
        };
        let cfg = WifiConfig {
            enabled: true,
            adapters: vec![AdapterPreference {
                id: "wlan1".into(),
                networks: vec!["A".into(), "B".into()],
            }],
            ..Default::default()
        };
        let excluded = HashSet::from([("wlan1".to_owned(), "A".to_owned())]);
        assert_eq!(
            plan_reconnects(&snap, &cfg, &excluded),
            vec![("wlan1".into(), "B".into())]
        );
    }

    #[test]
    fn prefers_a_returning_profile_without_interrupting_unmanaged_or_connecting_adapters() {
        let mut cfg = WifiConfig {
            enabled: true,
            ..Default::default()
        };
        for id in ["a", "b", "c", "d"] {
            cfg.set_networks(id, vec!["Home".into(), "Backup".into()]);
        }
        let mut connecting = adapter("c", None, &["Home"]);
        connecting.state = AdapterState::Connecting;
        let snap = WifiSnapshot {
            adapters: vec![
                adapter("a", Some("Backup"), &["Backup", "Home"]),
                adapter("b", Some("Other"), &["Other", "Home"]),
                connecting,
                adapter("d", None, &["Home"]),
            ],
            reason: None,
        };
        assert_eq!(
            plan_reconnects(&snap, &cfg, &HashSet::new()),
            [("a".into(), "Home".into()), ("d".into(), "Home".into())]
        );
    }
}
