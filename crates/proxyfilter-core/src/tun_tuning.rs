//! TUN protocol stack and adaptive TCP buffer settings.
//!
//! `smoltcp` keeps fixed per-socket ring buffers for its kernel-facing side,
//! while the bridge staging buffer between `smoltcp` and Tokio grows on demand
//! and shrinks back to zero bytes when idle.
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Minimum allowed Tier-1 `smoltcp` ring buffer per direction (KiB).
pub const TUN_RING_MIN_KB: u16 = 4;
/// Maximum allowed Tier-1 `smoltcp` ring buffer per direction (KiB).
pub const TUN_RING_MAX_KB: u16 = 256;
/// Minimum allowed Tier-2 adaptive staging floor (KiB).
pub const TUN_ADAPTIVE_MIN_FLOOR_KB: u16 = 4;
/// Maximum allowed Tier-2 adaptive staging floor (KiB).
pub const TUN_ADAPTIVE_MIN_CEIL_KB: u16 = 64;
/// Minimum allowed Tier-2 adaptive staging ceiling (KiB).
pub const TUN_ADAPTIVE_MAX_FLOOR_KB: u16 = 16;
/// Maximum allowed Tier-2 adaptive staging ceiling (KiB).
pub const TUN_ADAPTIVE_MAX_CEIL_KB: u16 = 4096;
/// Minimum idle delay before shrinking staging buffers (ms).
pub const TUN_IDLE_SHRINK_MIN_MS: u32 = 500;
/// Maximum idle delay before shrinking staging buffers (ms).
pub const TUN_IDLE_SHRINK_MAX_MS: u32 = 30_000;
/// Minimum allowed TUN MTU (IPv4).
pub const TUN_MTU_MIN: u16 = 576;
/// Minimum allowed TUN MTU when IPv6 is enabled.
pub const TUN_MTU_IPV6_MIN: u16 = 1280;
/// Maximum allowed TUN MTU (matches Clash / mihomo jumbo frame preset).
pub const TUN_MTU_MAX: u16 = 9000;
/// MTU of a new TUN adapter. Windows and Linux move far more per packet with
/// the jumbo size Clash / mihomo use; macOS utun has not been measured.
pub const DEFAULT_TUN_MTU: u16 = if cfg!(target_os = "macos") {
    1500
} else {
    TUN_MTU_MAX
};
/// From this MTU the balanced profile uses larger rings: 16 KiB holds less
/// than two jumbo segments, while at 1500 bytes larger rings slow uploads.
pub const TUN_JUMBO_MTU: u16 = 4000;
const JUMBO_ADAPTIVE_RING_BYTES: usize = 64 * 1024;
/// Legacy fixed per-direction TCP buffer used before adaptive tuning (64 KiB).
pub const LEGACY_TCP_RING_BYTES: usize = 65_536;

/// Preset profiles for the userspace `smoltcp` TUN TCP buffer hierarchy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum TunStackProfile {
    /// Balanced default: 16 KiB `smoltcp` rings (64 KiB at [`TUN_JUMBO_MTU`] and
    /// up) + 0–256 KiB elastic staging + TCP_NODELAY.
    #[default]
    Adaptive,
    /// Tight memory: 8 KiB `smoltcp` rings + 0–64 KiB elastic staging + 1 s idle shrink.
    LowMemory,
    /// Bulk downloads: 64 KiB `smoltcp` rings + 0–1 MiB elastic staging + 5 s idle shrink.
    HighThroughput,
    /// User-specified ring, adaptive staging bounds, and idle shrink delay.
    Custom,
}

impl TunStackProfile {
    pub const ALL: [Self; 4] = [
        Self::Adaptive,
        Self::LowMemory,
        Self::HighThroughput,
        Self::Custom,
    ];

    /// `(ring_kb, adaptive_min_kb, adaptive_max_kb, idle_shrink_ms)` for built-in presets.
    pub fn preset_values(self) -> Option<(u16, u16, u16, u32)> {
        match self {
            Self::Adaptive => Some((16, 4, 256, 3_000)),
            Self::LowMemory => Some((8, 4, 64, 1_000)),
            Self::HighThroughput => Some((64, 8, 1_024, 5_000)),
            Self::Custom => None,
        }
    }
}

/// Configuration for the TUN userspace TCP stack buffer hierarchy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TunBufferConfig {
    pub profile: TunStackProfile,
    /// Tier-1 `smoltcp` RX/TX ring size per direction (KiB), used in `Custom` mode.
    pub ring_buffer_kb: u16,
    /// Tier-2 staging floor (KiB) when a burst allocates, used in `Custom` mode.
    pub adaptive_min_kb: u16,
    /// Tier-2 staging ceiling (KiB) before TCP backpressure engages, used in `Custom` mode.
    pub adaptive_max_kb: u16,
    /// Idle quiet time (ms) before staging buffers halve or release to 0 bytes.
    pub idle_shrink_ms: u32,
    /// Disable `smoltcp` Nagle algorithm for lower interactive latency.
    pub tcp_nodelay: bool,
}

impl Default for TunBufferConfig {
    fn default() -> Self {
        let (ring_buffer_kb, adaptive_min_kb, adaptive_max_kb, idle_shrink_ms) =
            TunStackProfile::Adaptive.preset_values().unwrap();
        Self {
            profile: TunStackProfile::Adaptive,
            ring_buffer_kb,
            adaptive_min_kb,
            adaptive_max_kb,
            idle_shrink_ms,
            tcp_nodelay: true,
        }
    }
}

impl TunBufferConfig {
    /// Used by serde `skip_serializing_if` so old configs stay compact.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Apply a built-in preset while preserving `tcp_nodelay`.
    pub fn with_profile(mut self, profile: TunStackProfile) -> Self {
        self.profile = profile;
        if let Some((ring, min_kb, max_kb, idle_ms)) = profile.preset_values() {
            self.ring_buffer_kb = ring;
            self.adaptive_min_kb = min_kb;
            self.adaptive_max_kb = max_kb;
            self.idle_shrink_ms = idle_ms;
        }
        self
    }

    /// [`Self::effective_params`] on an adapter with this MTU.
    pub fn effective_params_at(&self, mtu: u16) -> (usize, usize, usize, Duration) {
        let (mut ring, min, max, idle) = self.effective_params();
        if self.profile == TunStackProfile::Adaptive && mtu >= TUN_JUMBO_MTU {
            ring = JUMBO_ADAPTIVE_RING_BYTES;
        }
        (ring, min, max, idle)
    }

    /// Return the effective `(ring_bytes, min_bytes, max_bytes, idle_shrink)` clamped safely.
    pub fn effective_params(&self) -> (usize, usize, usize, Duration) {
        let (ring_kb, min_kb, max_kb, idle_ms) = self.profile.preset_values().unwrap_or((
            self.ring_buffer_kb,
            self.adaptive_min_kb,
            self.adaptive_max_kb,
            self.idle_shrink_ms,
        ));
        let ring = usize::from(ring_kb.clamp(TUN_RING_MIN_KB, TUN_RING_MAX_KB)) * 1024;
        let min =
            usize::from(min_kb.clamp(TUN_ADAPTIVE_MIN_FLOOR_KB, TUN_ADAPTIVE_MIN_CEIL_KB)) * 1024;
        let max =
            usize::from(max_kb.clamp(TUN_ADAPTIVE_MAX_FLOOR_KB, TUN_ADAPTIVE_MAX_CEIL_KB)) * 1024;
        let max = max.max(min);
        let idle = Duration::from_millis(u64::from(
            idle_ms.clamp(TUN_IDLE_SHRINK_MIN_MS, TUN_IDLE_SHRINK_MAX_MS),
        ));
        (ring, min, max, idle)
    }

    /// Effective per-direction Tier-1 `smoltcp` ring buffer size in bytes.
    pub fn effective_ring_bytes(&self) -> usize {
        self.effective_params().0
    }

    /// Worst-case Tier-1 ring memory (RX + TX) across `max_flows` concurrent TCP flows.
    pub fn estimate_peak_ring_bytes(&self, max_flows: u32, mtu: u16) -> u64 {
        let flows = u64::from(max_flows.min(crate::protection::TUN_FLOW_CAP));
        let per_flow = (self.effective_params_at(mtu).0 as u64) * 2;
        flows.saturating_mul(per_flow)
    }

    /// Legacy baseline worst-case ring memory (2 × 64 KiB/flow).
    pub fn legacy_peak_ring_bytes(max_flows: u32) -> u64 {
        let flows = u64::from(max_flows.min(crate::protection::TUN_FLOW_CAP));
        flows.saturating_mul((LEGACY_TCP_RING_BYTES as u64) * 2)
    }

    /// Check custom numeric bounds before saving. Presets are always valid.
    pub fn is_valid(&self) -> bool {
        if self.profile != TunStackProfile::Custom {
            return true;
        }
        (TUN_RING_MIN_KB..=TUN_RING_MAX_KB).contains(&self.ring_buffer_kb)
            && (TUN_ADAPTIVE_MIN_FLOOR_KB..=TUN_ADAPTIVE_MIN_CEIL_KB)
                .contains(&self.adaptive_min_kb)
            && (TUN_ADAPTIVE_MAX_FLOOR_KB..=TUN_ADAPTIVE_MAX_CEIL_KB)
                .contains(&self.adaptive_max_kb)
            && self.adaptive_min_kb <= self.adaptive_max_kb
            && (TUN_IDLE_SHRINK_MIN_MS..=TUN_IDLE_SHRINK_MAX_MS).contains(&self.idle_shrink_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_presets_cut_idle_ring_memory() {
        let default_cfg = TunBufferConfig::default();
        assert!(default_cfg.is_default());
        assert!(default_cfg.is_valid());
        assert!(default_cfg.tcp_nodelay);
        assert_eq!(default_cfg.effective_ring_bytes(), 16 * 1024);
        assert_eq!(
            default_cfg.estimate_peak_ring_bytes(4096, 1500),
            128 * 1024 * 1024
        );
        assert_eq!(
            TunBufferConfig::legacy_peak_ring_bytes(4096),
            512 * 1024 * 1024
        );

        // Jumbo frames get rings that hold several segments; other profiles keep theirs.
        assert_eq!(default_cfg.effective_params_at(9000).0, 64 * 1024);
        assert_eq!(default_cfg.effective_params_at(1500).0, 16 * 1024);
        assert_eq!(
            default_cfg.estimate_peak_ring_bytes(4096, 9000),
            512 * 1024 * 1024
        );

        let low = default_cfg.clone().with_profile(TunStackProfile::LowMemory);
        assert_eq!(low.effective_ring_bytes(), 8 * 1024);
        assert_eq!(low.effective_params_at(9000).0, 8 * 1024);
        assert_eq!(low.estimate_peak_ring_bytes(4096, 1500), 64 * 1024 * 1024);

        let high = default_cfg
            .clone()
            .with_profile(TunStackProfile::HighThroughput);
        assert_eq!(high.effective_ring_bytes(), 64 * 1024);
        assert_eq!(high.estimate_peak_ring_bytes(4096, 1500), 512 * 1024 * 1024);
    }

    #[test]
    fn custom_bounds_are_validated_and_clamped_safely() {
        let mut cfg = TunBufferConfig {
            profile: TunStackProfile::Custom,
            ring_buffer_kb: 32,
            adaptive_min_kb: 8,
            adaptive_max_kb: 512,
            idle_shrink_ms: 2_000,
            tcp_nodelay: false,
        };
        assert!(cfg.is_valid());
        assert_eq!(
            cfg.effective_params(),
            (32 * 1024, 8 * 1024, 512 * 1024, Duration::from_secs(2))
        );

        cfg.ring_buffer_kb = 2;
        assert!(!cfg.is_valid());
        assert_eq!(cfg.effective_ring_bytes(), 4 * 1024);

        cfg.ring_buffer_kb = 32;
        cfg.adaptive_min_kb = 64;
        cfg.adaptive_max_kb = 32;
        assert!(!cfg.is_valid());
        let (_, min_b, max_b, _) = cfg.effective_params();
        assert!(max_b >= min_b);
    }
}
