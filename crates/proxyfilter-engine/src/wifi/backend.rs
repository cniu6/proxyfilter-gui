//! Platform backend contract. Every method is synchronous and safe to call on
//! a *background* thread; callers must never invoke these on a UI/rendering
//! thread. Implementations return stable reason codes rather than OS strings,
//! so nothing sensitive or platform-specific escapes to the view layer.

use super::model::{ActionOutcome, AdapterSnapshot, UnavailableReason, WifiSnapshot};
use serde::Serialize;

/// Capabilities declared by the compiled backend, for honest UI labelling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(serde::Deserialize))]
pub struct BackendCapabilities {
    pub list: bool,
    pub connect_saved: bool,
    pub disconnect: bool,
    /// A fixed name; the web console's page keeps what the server sends.
    #[cfg_attr(target_arch = "wasm32", serde(deserialize_with = "leaked"))]
    pub backend: &'static str,
}

#[cfg(target_arch = "wasm32")]
fn leaked<'de, D: serde::Deserializer<'de>>(source: D) -> Result<&'static str, D::Error> {
    use serde::Deserialize as _;
    String::deserialize(source).map(|text| &*text.leak())
}

/// A real platform WLAN implementation. No method takes a password or creates
/// a new profile: `connect_saved` only reconnects an existing saved network.
pub trait WifiBackend: Send + Sync {
    fn capabilities(&self) -> BackendCapabilities;
    /// Enumerate adapters, their state and saved networks. Read-only.
    fn snapshot(&self) -> Result<WifiSnapshot, UnavailableReason>;
    /// Reconnect an adapter to a network already saved on this device.
    /// `network_id` is the opaque id from a prior [`AdapterSnapshot`].
    fn connect_saved(&self, adapter_id: &str, network_id: &str) -> ActionOutcome;
    /// Disconnect an adapter from its current network. Does not forget a profile.
    fn disconnect(&self, adapter_id: &str) -> ActionOutcome;
}

/// Backend used when no real WLAN implementation is compiled in (or on an
/// unsupported target). It reports a stable reason and performs no action.
#[allow(dead_code)]
pub(crate) struct UnsupportedBackend;

impl WifiBackend for UnsupportedBackend {
    fn capabilities(&self) -> BackendCapabilities {
        BackendCapabilities {
            list: false,
            connect_saved: false,
            disconnect: false,
            backend: "unsupported",
        }
    }

    fn snapshot(&self) -> Result<WifiSnapshot, UnavailableReason> {
        Err(UnavailableReason::UnsupportedPlatform)
    }

    fn connect_saved(&self, _adapter_id: &str, _network_id: &str) -> ActionOutcome {
        ActionOutcome::Failed(UnavailableReason::UnsupportedPlatform)
    }

    fn disconnect(&self, _adapter_id: &str) -> ActionOutcome {
        ActionOutcome::Failed(UnavailableReason::UnsupportedPlatform)
    }
}

/// Helper used by platform backends to keep one adapter's snapshot bounded.
pub(crate) fn bounded_adapter(mut adapter: AdapterSnapshot) -> AdapterSnapshot {
    use super::model::MAX_NETWORKS_PER_ADAPTER;
    if adapter.networks.len() > MAX_NETWORKS_PER_ADAPTER {
        adapter.networks.truncate(MAX_NETWORKS_PER_ADAPTER);
    }
    if adapter.visible_networks.len() > MAX_NETWORKS_PER_ADAPTER {
        adapter.visible_networks.truncate(MAX_NETWORKS_PER_ADAPTER);
    }
    adapter
}
