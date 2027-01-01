use serde::{Deserialize, Serialize};

/// Policy for explicit SOCKS5 UDP associations. Never overrides a blocking
/// rule or downgrades a proxy route to direct.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum UdpPolicy {
    /// Route UDP per matched rule (Direct, DirectNic, or SOCKS5 UDP proxy).
    #[default]
    FollowRules,
    /// Only admit UDP when the selected route is Direct or DirectNic.
    BypassUdp,
    /// Block UDP:443 on a rule match; application fallback is not guaranteed.
    BlockQuic443OnRuleMatch,
    /// Block all UDP ports when a rule matches
    BlockAllUdpOnRuleMatch,
    /// Only admit proxy routes with a UDP-capable SOCKS5 node.
    ProxyUdpViaSocks5,
}

/// Infinite connection loop & infinite DNS resolution loop detectors.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopDetectionConfig {
    /// Detect repeated TCP destinations. Self-listener protection is independent.
    pub infinite_connection_loop_detection: bool,
    /// Count repeated client DNS questions across explicit TCP/UDP port 53
    /// requests regardless of upstream, transaction ID and name casing.
    pub infinite_dns_loop_detection: bool,
    /// Common sliding window in seconds (minimum 1).
    pub burst_window_secs: u64,
    /// Accepted requests per destination or question before rejection. The
    /// detectors use separate bounded windows with the same threshold.
    pub burst_max_conns_per_target: u32,
}

impl Default for LoopDetectionConfig {
    fn default() -> Self {
        Self {
            infinite_connection_loop_detection: true,
            infinite_dns_loop_detection: true,
            burst_window_secs: 5,
            burst_max_conns_per_target: 40,
        }
    }
}

/// Advanced routing protection preferences.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AdvancedProtectionConfig {
    /// Apply the selected IPv6 guard to proxy targets. No OS-wide DNS filter.
    pub dns_ip_leak_protection: bool,
    /// Enable per-flow details for direct routes. Disabled does not skip routing.
    pub handle_direct_connections: bool,
    /// UDP / QUIC policy (FollowRules / Bypass / Block QUIC 443 / Block All UDP / Proxy via SOCKS5 UDP)
    pub udp_policy: UdpPolicy,
    /// Allow only A/AAAA for proxied DNS on TCP or UDP port 53. This cannot
    /// inspect encrypted DNS (DoH, DoT, DoQ) or arbitrary application traffic.
    pub block_non_a_aaaa_dns_over_proxy: bool,
    pub loop_detection: LoopDetectionConfig,
    /// Most flows one engine relays at once (TCP and UDP counted separately).
    /// Engines also stay under what the open-file limit allows, and TUN under
    /// [`TUN_FLOW_CAP`]; TUN's per-flow ring buffer sizing is configured in
    /// [`Self::tun_buffer`].
    pub max_concurrent_flows: u32,
    /// Two-tier adaptive TCP buffer settings for the `smoltcp` TUN stack.
    #[serde(
        default,
        skip_serializing_if = "crate::tun_tuning::TunBufferConfig::is_default"
    )]
    pub tun_buffer: crate::tun_tuning::TunBufferConfig,
}

/// Accepted range for [`AdvancedProtectionConfig::max_concurrent_flows`].
pub const FLOW_LIMIT_RANGE: std::ops::RangeInclusive<u32> = 256..=65_536;
/// Default concurrent flows per engine.
pub const DEFAULT_FLOW_LIMIT: u32 = 8192;
/// TUN's own ceiling: 4096 TCP flows use up to 512 MiB of stack buffers.
pub const TUN_FLOW_CAP: u32 = 4096;

impl Default for AdvancedProtectionConfig {
    fn default() -> Self {
        Self {
            dns_ip_leak_protection: true,
            handle_direct_connections: true,
            udp_policy: UdpPolicy::FollowRules,
            block_non_a_aaaa_dns_over_proxy: false,
            loop_detection: LoopDetectionConfig::default(),
            max_concurrent_flows: DEFAULT_FLOW_LIMIT,
            tun_buffer: crate::tun_tuning::TunBufferConfig::default(),
        }
    }
}

/// DNS record type classifier used by `block_non_a_aaaa_dns_over_proxy`.
#[inline]
pub fn is_allowed_dns_qtype_over_proxy(qtype: u16, block_non_a_aaaa: bool) -> bool {
    if !block_non_a_aaaa {
        return true;
    }
    // 1 = A (IPv4), 28 = AAAA (IPv6); blocks 65 (HTTPS/SVCB), 16 (TXT), 33 (SRV), etc.
    matches!(qtype, 1 | 28)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_non_a_aaaa_blocking() {
        assert!(is_allowed_dns_qtype_over_proxy(1, true));
        assert!(is_allowed_dns_qtype_over_proxy(28, true));
        assert!(!is_allowed_dns_qtype_over_proxy(65, true));
        assert!(!is_allowed_dns_qtype_over_proxy(16, true));
        assert!(is_allowed_dns_qtype_over_proxy(65, false));
    }
}
