//! Platform-neutral model for opt-in reconnect of *already saved* Wi-Fi
//! networks. It holds no credentials, never joins an unknown network and never
//! changes persistent OS policy: a network id is an opaque key from a prior
//! read-only snapshot and the backend only reuses an existing OS profile.
//!
//! Every public operation is bounded and returns stable [`UnavailableReason`]
//! codes; neither the view nor diagnostics receives raw OS text.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::time::Duration;

/// Default polling period: the view offers 15/30/60/120 s, persistence accepts
/// 5--900 s. No query happens while the feature is disabled.
pub const DEFAULT_POLL_SECS: u16 = 30;
pub const MIN_POLL_SECS: u16 = 5;
pub const MAX_POLL_SECS: u16 = 900;
/// Hard deadline for any single query or connect operation.
pub const QUERY_TIMEOUT: Duration = Duration::from_secs(20);
/// Byte cap for subprocess output and individual text fields.
pub const MAX_OUTPUT_BYTES: usize = 16 * 1024;
pub const MAX_TEXT_CHARS: usize = 128;
pub const MAX_ADAPTERS: usize = 16;
pub const MAX_NETWORKS_PER_ADAPTER: usize = 64;

/// Stable, closed set of failure categories shown by the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnavailableReason {
    /// No real WLAN backend on this target.
    UnsupportedPlatform,
    /// No wireless adapter, or the WLAN service is not running.
    NoAdapter,
    /// The adapter is disabled in the OS or by a hardware switch.
    AdapterDisabled,
    /// The adapter has no concrete state yet.
    AdapterNotReady,
    /// A required system tool or framework is missing.
    ToolMissing,
    /// The operation exceeded its deadline, or a background worker could not
    /// be started (reported instead of silently dropping the request).
    Timeout,
    /// The OS denied access (for example macOS location permission).
    AccessDenied,
    /// Explicit Windows access denial (check Windows location privacy settings).
    PermissionDenied,
    /// The required WLAN service (Windows `WLANSvc`) is not running.
    ServiceNotActive,
    /// The requested profile no longer exists.
    ProfileMissing,
    /// The association attempt failed or roamed away.
    ConnectFailed,
    /// The result could not be trusted (malformed or truncated output).
    InvalidOutput,
}

impl fmt::Display for UnavailableReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Identifiers only; the i18n layer renders localized explanations.
        write!(f, "{self:?}")
    }
}

/// Signal strength as an OS-reported 0--100 quality percentage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SignalQuality(pub u8);

impl SignalQuality {
    pub fn new(raw: u32) -> Self {
        Self(raw.min(100) as u8)
    }

    /// RSSI dBm (typically -100..-40, with stronger signals -39..-1 clamped to 100%)
    /// mapped to a coarse percentage. Unknown/non-negative or out-of-range (< -100)
    /// values remain 0, which the view renders as "unknown".
    pub fn from_rssi(rssi: isize) -> Self {
        if !(-100..=-1).contains(&rssi) {
            return Self(0);
        }
        if rssi >= -40 {
            return Self(100);
        }
        Self((((rssi + 100) * 100) / 60) as u8)
    }
}

/// One network currently reported in range by the OS, whether or not it has a
/// saved profile. Unsaved entries are informational: they carry no usable id for
/// reconnect and the view must never offer a connect/priority action for them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisibleNetwork {
    pub ssid: String,
    pub signal: SignalQuality,
    pub saved: bool,
    pub connected: bool,
}

/// One network that is both saved on the device and currently in range.
/// `id` is an opaque key used only to address the saved OS profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedNetwork {
    pub id: String,
    pub ssid: String,
    pub signal: SignalQuality,
    /// False only for entries whose in-range status could not be confirmed.
    pub visible: bool,
}

/// Connection state of one wireless adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AdapterState {
    Connected,
    Disconnected,
    Connecting,
    Unavailable(UnavailableReason),
}

impl AdapterState {
    /// True only for a fresh, concrete state.
    pub fn is_available(self) -> bool {
        !matches!(self, AdapterState::Unavailable(_))
    }
}

/// One adapter's point-in-time state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterSnapshot {
    pub id: String,
    pub label: String,
    pub state: AdapterState,
    pub connected_ssid: Option<String>,
    /// At most [`MAX_NETWORKS_PER_ADAPTER`] in-range saved networks.
    pub networks: Vec<SavedNetwork>,
    /// Read-only list of in-range networks, including unsaved ones. Never used
    /// for reconnect; saved/connected flags link back to [`Self::networks`].
    #[serde(default)]
    pub visible_networks: Vec<VisibleNetwork>,
    /// Set when the adapter state and saved profiles were read successfully,
    /// but scanning nearby networks was blocked (for example Windows location
    /// permission is disabled). Saved networks remain connectable.
    #[serde(default)]
    pub scan_restricted: Option<UnavailableReason>,
}

/// Result of one full poll across all adapters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WifiSnapshot {
    pub adapters: Vec<AdapterSnapshot>,
    /// Set when the whole backend query failed; advisory per-adapter failures
    /// are carried in each adapter's state instead.
    pub reason: Option<UnavailableReason>,
}

impl Default for WifiSnapshot {
    fn default() -> Self {
        Self {
            adapters: Vec::new(),
            reason: Some(UnavailableReason::NoAdapter),
        }
    }
}

impl WifiSnapshot {
    pub fn failed(reason: UnavailableReason) -> Self {
        Self {
            adapters: Vec::new(),
            reason: Some(reason),
        }
    }
}

/// Outcome of one connect/disconnect request. `Accepted` means the request was
/// accepted by the OS, not that the adapter is already connected; the view must
/// wait for a later snapshot to confirm association.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActionOutcome {
    Accepted,
    NoOp,
    Failed(UnavailableReason),
}
