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

impl UdpPolicy {
    pub fn label(&self) -> &'static str {
        match self {
            Self::FollowRules => "跟随分流规则处理 UDP（直连与 SOCKS5 UDP）",
            Self::BypassUdp => "仅允许规则选中的直连 UDP",
            Self::BlockQuic443OnRuleMatch => "规则匹配时阻止 UDP:443",
            Self::BlockAllUdpOnRuleMatch => "规则匹配时阻止所有 UDP 端口流量",
            Self::ProxyUdpViaSocks5 => "仅允许规则选中的 SOCKS5 UDP 代理",
        }
    }

    pub fn all() -> &'static [Self] {
        &[
            Self::FollowRules,
            Self::BypassUdp,
            Self::ProxyUdpViaSocks5,
            Self::BlockQuic443OnRuleMatch,
            Self::BlockAllUdpOnRuleMatch,
        ]
    }
}

/// Pre-reserved profile encryption metadata (`密码加密(P)...`).
/// Allows future encryption updates without changing the top-level config schema.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileEncryptionConfig {
    pub enabled: bool,
    pub kdf_algorithm: String,
    pub salt_hex: Option<String>,
    pub verifier_hash: Option<String>,
}

impl Default for ProfileEncryptionConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            kdf_algorithm: "argon2id-v1".to_string(),
            salt_hex: None,
            verifier_hash: None,
        }
    }
}

/// Pre-reserved Windows Services & multi-user session scope (`服务及其他用户(S)...`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ServiceScopeConfig {
    pub handle_system_services: bool,
    pub handle_other_users: bool,
    pub service_name: String,
}

impl Default for ServiceScopeConfig {
    fn default() -> Self {
        Self {
            handle_system_services: false,
            handle_other_users: false,
            service_name: "ProxyFilterService".to_string(),
        }
    }
}

/// Reserved HTTP proxy compatibility preferences (`HTTP 代理服务器(H)...`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HttpProxyCompatConfig {
    pub enable_connect_keep_alive: bool,
    pub normalize_host_header: bool,
    pub custom_proxy_agent: String,
}

impl Default for HttpProxyCompatConfig {
    fn default() -> Self {
        Self {
            enable_connect_keep_alive: true,
            normalize_host_header: true,
            custom_proxy_agent: "ProxyFilterGUI/0.1".to_string(),
        }
    }
}

/// Infinite connection loop & infinite DNS resolution loop detectors (`无限连接循环检测(C)` & `无限名称解析循环检测(N)`).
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
    /// Compatibility setting for future trusted attribution. Mixed rejects a
    /// suspected loop instead of exempting a basename or disabling DNS.
    pub auto_exempt_core_instead_of_disable: bool,
}

impl Default for LoopDetectionConfig {
    fn default() -> Self {
        Self {
            infinite_connection_loop_detection: true,
            infinite_dns_loop_detection: true,
            burst_window_secs: 5,
            burst_max_conns_per_target: 40,
            auto_exempt_core_instead_of_disable: true,
        }
    }
}

/// Advanced preferences. Service, profile encryption and HTTP compatibility
/// options are retained for configuration compatibility, not system operations.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AdvancedProtectionConfig {
    /// Apply the selected IPv6 guard to proxy targets. No OS-wide DNS filter.
    pub dns_ip_leak_protection: bool,
    /// Enable per-flow details for direct routes. Disabled does not skip routing.
    pub handle_direct_connections: bool,
    /// UDP / QUIC policy (Bypass / Block QUIC 443 / Block All UDP / Proxy via SOCKS5 UDP)
    pub udp_policy: UdpPolicy,
    /// Allow only A/AAAA for proxied DNS on TCP or UDP port 53. This cannot
    /// inspect encrypted DNS (DoH, DoT, DoQ) or arbitrary application traffic.
    pub block_non_a_aaaa_dns_over_proxy: bool,
    pub loop_detection: LoopDetectionConfig,
    pub profile_encryption: ProfileEncryptionConfig,
    pub service_scope: ServiceScopeConfig,
    pub http_proxy_compat: HttpProxyCompatConfig,
}

impl Default for AdvancedProtectionConfig {
    fn default() -> Self {
        Self {
            dns_ip_leak_protection: true,
            handle_direct_connections: true,
            udp_policy: UdpPolicy::FollowRules,
            block_non_a_aaaa_dns_over_proxy: true,
            loop_detection: LoopDetectionConfig::default(),
            profile_encryption: ProfileEncryptionConfig::default(),
            service_scope: ServiceScopeConfig::default(),
            http_proxy_compat: HttpProxyCompatConfig::default(),
        }
    }
}

/// Pre-reserved cross-platform autostart & tray lifecycle preferences.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AutostartConfig {
    pub launch_on_login: bool,
    pub start_minimized_to_tray: bool,
    pub auto_enable_routing_on_boot: bool,
    pub run_as_system_service: bool,
}

impl Default for AutostartConfig {
    fn default() -> Self {
        Self {
            launch_on_login: false,
            start_minimized_to_tray: true,
            auto_enable_routing_on_boot: true,
            run_as_system_service: false,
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
