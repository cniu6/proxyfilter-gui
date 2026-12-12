use serde::{Deserialize, Serialize};

/// UDP traffic handling strategy covering all Proxifier Advanced menu modes plus native SOCKS5/SS UDP proxy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum UdpPolicy {
    /// Bypass UDP traffic directly (Proxifier: 绕过 UDP 流量)
    BypassUdp,
    /// Block UDP:443 (QUIC) when a rule matches so browsers fall back to TCP/HTTP2
    #[default]
    BlockQuic443OnRuleMatch,
    /// Block all UDP ports when a rule matches
    BlockAllUdpOnRuleMatch,
    /// Forward UDP via UDP-capable proxy (SOCKS5 UDP ASSOCIATE / Shadowsocks)
    ProxyUdpViaSocks5,
}

impl UdpPolicy {
    pub fn label(&self) -> &'static str {
        match self {
            Self::BypassUdp => "绕过 UDP 流量 (直接放行)",
            Self::BlockQuic443OnRuleMatch => "规则匹配时阻止 UDP:443 (QUIC 逼回 TCP)",
            Self::BlockAllUdpOnRuleMatch => "规则匹配时阻止所有 UDP 端口流量",
            Self::ProxyUdpViaSocks5 => "通过支持 UDP 的代理转发 (SOCKS5 / SS)",
        }
    }

    pub fn all() -> &'static [Self] {
        &[
            Self::BypassUdp,
            Self::BlockQuic443OnRuleMatch,
            Self::BlockAllUdpOnRuleMatch,
            Self::ProxyUdpViaSocks5,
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
            service_name: "ProxyFiterService".to_string(),
        }
    }
}

/// HTTP proxy server compatibility tweaks (`HTTP 代理服务器(H)...`).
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
            custom_proxy_agent: "ProxyFiterGUI/0.1".to_string(),
        }
    }
}

/// Infinite connection loop & infinite DNS resolution loop detectors (`无限连接循环检测(C)` & `无限名称解析循环检测(N)`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopDetectionConfig {
    /// Detect rapid repeated connections to the same endpoint or proxy self-recursion
    pub infinite_connection_loop_detection: bool,
    /// Detect DNS-over-proxy infinite recursion (e.g. Xray/Mihomo/Dnscache loop)
    pub infinite_dns_loop_detection: bool,
    /// Sliding window seconds for burst loop detection
    pub burst_window_secs: u64,
    /// Max repeated connections to the same `(host, port)` inside `burst_window_secs` before breaking loop
    pub burst_max_conns_per_target: u32,
    /// When a DNS loop is triggered by a proxy core, auto-exempt that core instead of disabling remote DNS globally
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

/// Complete Proxifier-grade Advanced Protection settings (`配置文件 -> 高级`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AdvancedProtectionConfig {
    /// `DNS 与 IP 泄防护模式`: block fallback leaks when proxy tunnel fails or IPv6 escapes
    pub dns_ip_leak_protection: bool,
    /// `处理直接连接(D)`: route direct connections through accounting & policy hooks vs pure bypass
    pub handle_direct_connections: bool,
    /// UDP / QUIC policy (Bypass / Block QUIC 443 / Block All UDP / Proxy via SOCKS5 UDP)
    pub udp_policy: UdpPolicy,
    /// `通过代理时阻止非 A/AAAA 查询`: block DNS Type 65 (HTTPS/SVCB), SRV, TXT over proxy to prevent DoH/ECH leaks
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
            udp_policy: UdpPolicy::BlockQuic443OnRuleMatch,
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
