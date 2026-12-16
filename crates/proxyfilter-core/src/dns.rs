use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DnsResolutionMode {
    /// Classify existing 198.18.0.0/15 addresses as upstream FakeIP. Mixed
    /// inspects explicit DNS traffic independently of the selected mode.
    CoexistWithUpstreamCore,
    /// Reserved DNS responder using the in-memory mapping pool.
    BuiltInFakeIp,
    /// Reserved remote resolver and bootstrap preferences.
    SmartRemoteWithBootstrap,
    /// System resolver preference. Does not alter OS settings.
    SystemDirect,
}

impl DnsResolutionMode {
    pub fn label(&self) -> &'static str {
        match self {
            Self::CoexistWithUpstreamCore => "与 Xray / Mihomo 共存（不接管系统 DNS）",
            Self::BuiltInFakeIp => "内置 FakeIP 应答（预留）",
            Self::SmartRemoteWithBootstrap => "远程 DNS 与引导解析（预留）",
            Self::SystemDirect => "系统解析偏好（不修改系统设置）",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ipv6LeakPolicy {
    DualStack,
    BlockIpv6WhenProxyIsV4,
    DirectIpv6,
}

impl Ipv6LeakPolicy {
    pub fn label(&self) -> &'static str {
        match self {
            Self::DualStack => "IPv4 / IPv6 按规则处理",
            Self::BlockIpv6WhenProxyIsV4 => "IPv4 代理的 IPv6 阻断策略",
            Self::DirectIpv6 => "IPv6 直连偏好（仍受规则约束）",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum QuicFallbackPolicy {
    #[default]
    FollowRules,
    ProxyOverSocks5Udp,
    DropUdp443ToForceTcp,
    DirectUdp,
}

impl QuicFallbackPolicy {
    pub fn label(&self) -> &'static str {
        match self {
            Self::FollowRules => "跟随规则处理 UDP:443（推荐）",
            Self::ProxyOverSocks5Udp => "UDP:443 仅允许 SOCKS5 UDP 代理",
            Self::DropUdp443ToForceTcp => "阻止 UDP:443（由应用决定是否回退 TCP）",
            Self::DirectUdp => "UDP:443 仅允许规则选中的直连",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DnsAndLeakConfig {
    pub dns_mode: DnsResolutionMode,
    /// Reserved bootstrap endpoint. Mixed never opens it as a DNS fallback.
    pub bootstrap_dns: String,
    /// Reserved resolver endpoint. Mixed forwards client-supplied questions.
    pub remote_dns: String,
    /// Legacy preferences retained for compatibility. A basename is not
    /// sufficient evidence to grant a routing exception.
    pub auto_exempt_proxy_cores: bool,
    pub exempt_process_names: Vec<String>,
    /// Reserved for verified service attribution. No svchost.exe exemption.
    pub prevent_dnscache_loop: bool,
    /// Classification hint for capture backends.
    pub bypass_lan_multicast: bool,
    /// Reserved TUN preference. Mixed does not modify system DNS or routes.
    pub strict_route_anti_dns_leak: bool,
    /// Idle timeout for a SOCKS5 UDP association, in seconds.
    pub udp_session_timeout_secs: u64,
    /// Reserved compatibility preference. No browser injection or automatic rerouting.
    pub cig_sandbox_auto_fallback: bool,
    pub ipv6_policy: Ipv6LeakPolicy,
    pub quic_policy: QuicFallbackPolicy,
}

impl Default for DnsAndLeakConfig {
    fn default() -> Self {
        Self {
            dns_mode: DnsResolutionMode::CoexistWithUpstreamCore,
            bootstrap_dns: "223.5.5.5:53".to_string(),
            remote_dns: "https://1.1.1.1/dns-query".to_string(),
            auto_exempt_proxy_cores: true,
            exempt_process_names: vec![
                "xray.exe".to_string(),
                "v2ray.exe".to_string(),
                "sing-box.exe".to_string(),
                "mihomo.exe".to_string(),
                "flclash.exe".to_string(),
                "v2rayn.exe".to_string(),
                "clash-verge.exe".to_string(),
                "clash-verge-service.exe".to_string(),
                "clash-nyanpasu.exe".to_string(),
                "clash-meta.exe".to_string(),
                "clash.exe".to_string(),
                "ss-local.exe".to_string(),
                "naive.exe".to_string(),
                "dnscrypt-proxy.exe".to_string(),
            ],
            prevent_dnscache_loop: true,
            bypass_lan_multicast: true,
            strict_route_anti_dns_leak: true,
            udp_session_timeout_secs: 180,
            cig_sandbox_auto_fallback: true,
            ipv6_policy: Ipv6LeakPolicy::BlockIpv6WhenProxyIsV4,
            quic_policy: QuicFallbackPolicy::FollowRules,
        }
    }
}

/// Reason why a local flow was automatically bypassed to Direct without recursing into upstream proxies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoBypassReason {
    ProxyCore,
    DnsCacheLoop,
}

impl DnsAndLeakConfig {
    /// Checks verified local peer identity for proxy-core recursion or Windows Dnscache port-53 loops.
    pub fn check_auto_bypass(
        &self,
        process_name: &str,
        process_path: &str,
        dst_port: u16,
    ) -> Option<AutoBypassReason> {
        let base = if !process_name.is_empty() {
            process_name
        } else {
            process_path.rsplit(['\\', '/']).next().unwrap_or("")
        };
        if base.is_empty() {
            return None;
        }
        if self.prevent_dnscache_loop && dst_port == 53 && base.eq_ignore_ascii_case("svchost.exe")
        {
            return Some(AutoBypassReason::DnsCacheLoop);
        }
        if self.auto_exempt_proxy_cores
            && self
                .exempt_process_names
                .iter()
                .any(|item| same_program(base, item))
        {
            return Some(AutoBypassReason::ProxyCore);
        }
        None
    }
}

/// Whether two executable names refer to the same program. Windows names carry
/// `.exe` while Linux and macOS names do not, so `xray` matches `xray.exe`.
pub fn same_program(name: &str, known: &str) -> bool {
    fn strip(s: &str) -> &str {
        let s = s.trim();
        match s.len().checked_sub(4) {
            Some(cut) if s.is_char_boundary(cut) && s[cut..].eq_ignore_ascii_case(".exe") => {
                &s[..cut]
            }
            _ => s,
        }
    }
    let (a, b) = (strip(name), strip(known));
    !a.is_empty() && a.eq_ignore_ascii_case(b)
}

/// In-memory, bidirectional FakeIP mapping in `198.18.0.0/15`. The pool does
/// not run a DNS server or intercept connections.
pub struct FakeIpPool {
    next_offset: AtomicU64,
    domain_to_ip: RwLock<HashMap<String, Ipv4Addr>>,
    ip_to_domain: RwLock<HashMap<Ipv4Addr, String>>,
    loops_prevented: AtomicU64,
}

impl Default for FakeIpPool {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeIpPool {
    pub fn new() -> Self {
        Self {
            next_offset: AtomicU64::new(0),
            domain_to_ip: RwLock::new(HashMap::with_capacity(1024)),
            ip_to_domain: RwLock::new(HashMap::with_capacity(1024)),
            loops_prevented: AtomicU64::new(0),
        }
    }

    pub fn allocate(&self, domain: &str) -> Ipv4Addr {
        let key = domain.trim().trim_end_matches('.').to_ascii_lowercase();
        if let Some(&ip) = self.domain_to_ip.read().get(&key) {
            return ip;
        }
        // Pool range: 198.18.0.1 .. 198.19.255.254 (131,070 addresses)
        let raw = self.next_offset.fetch_add(1, Ordering::Relaxed) % 131_070 + 1;
        let b1 = 18 + ((raw >> 16) as u8 & 1);
        let b2 = ((raw >> 8) & 0xff) as u8;
        let b3 = (raw & 0xff) as u8;
        let ip = Ipv4Addr::new(198, b1, b2, b3);

        let mut d2i = self.domain_to_ip.write();
        if let Some(&existing) = d2i.get(&key) {
            return existing;
        }
        let mut i2d = self.ip_to_domain.write();
        if let Some(old_dom) = i2d.insert(ip, key.clone()) {
            d2i.remove(&old_dom);
        }
        d2i.insert(key, ip);
        ip
    }

    pub fn lookup_domain(&self, ip: IpAddr) -> Option<String> {
        match ip.to_canonical() {
            IpAddr::V4(v4) => self.ip_to_domain.read().get(&v4).cloned(),
            IpAddr::V6(_) => None,
        }
    }

    pub fn is_fake_ip(ip: IpAddr) -> bool {
        match ip.to_canonical() {
            IpAddr::V4(v4) => {
                let [a, b, ..] = v4.octets();
                a == 198 && (b == 18 || b == 19)
            }
            IpAddr::V6(_) => false,
        }
    }

    pub fn is_multicast_or_link_local(ip: IpAddr) -> bool {
        match ip.to_canonical() {
            IpAddr::V4(v4) => {
                v4.is_multicast() || v4.is_broadcast() || v4.is_link_local() || v4.is_unspecified()
            }
            IpAddr::V6(v6) => {
                v6.is_multicast() || v6.is_unspecified() || (v6.segments()[0] & 0xffc0) == 0xfe80
            }
        }
    }

    pub fn record_loop_prevented(&self) {
        self.loops_prevented.fetch_add(1, Ordering::Relaxed);
    }

    pub fn loops_prevented_count(&self) -> u64 {
        self.loops_prevented.load(Ordering::Relaxed)
    }

    pub fn entry_count(&self) -> usize {
        self.ip_to_domain.read().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapped_addresses_follow_ipv4_classification() {
        let pool = FakeIpPool::new();
        let addr = pool.allocate("proxy.test");
        assert_eq!(addr, Ipv4Addr::new(198, 18, 0, 1));
        let mapped = IpAddr::V6(addr.to_ipv6_mapped());
        assert!(FakeIpPool::is_fake_ip(mapped));
        assert_eq!(pool.lookup_domain(mapped).as_deref(), Some("proxy.test"));
        assert!(FakeIpPool::is_multicast_or_link_local(
            "::ffff:224.0.0.1".parse().unwrap()
        ));
        assert!(!FakeIpPool::is_fake_ip(
            "::ffff:198.20.0.1".parse().unwrap()
        ));
    }

    #[test]
    fn test_fake_ip_roundtrip() {
        let pool = FakeIpPool::new();
        let ip1 = pool.allocate("API.GitHub.com.");
        let ip2 = pool.allocate("api.github.com");
        assert_eq!(ip1, ip2);
        assert!(FakeIpPool::is_fake_ip(IpAddr::V4(ip1)));
        assert_eq!(
            pool.lookup_domain(IpAddr::V4(ip1)).as_deref(),
            Some("api.github.com")
        );
    }

    #[test]
    fn program_names_match_with_or_without_exe_suffix() {
        assert!(same_program("xray", "xray.exe"));
        assert!(same_program("Sing-Box.EXE", "sing-box"));
        assert!(same_program(" clash ", "clash"));
        assert!(!same_program("clash-verge", "clash.exe"));
        assert!(!same_program("", ".exe"));
        assert!(!same_program("中文", "中.exe"));
    }

    #[test]
    fn check_auto_bypass_handles_proxy_cores_and_dnscache_loop() {
        let cfg = DnsAndLeakConfig::default();
        assert_eq!(
            cfg.check_auto_bypass("FlClash.exe", "", 443),
            Some(AutoBypassReason::ProxyCore)
        );
        assert_eq!(
            cfg.check_auto_bypass("", r"D:\Apps\v2rayN\v2rayN.exe", 10808),
            Some(AutoBypassReason::ProxyCore)
        );
        assert_eq!(
            cfg.check_auto_bypass("SVCHOST.EXE", "", 53),
            Some(AutoBypassReason::DnsCacheLoop)
        );
        assert_eq!(
            cfg.check_auto_bypass("xray", "/usr/local/bin/xray", 443),
            Some(AutoBypassReason::ProxyCore)
        );
        assert_eq!(
            cfg.check_auto_bypass("", "/opt/clash/mihomo", 7890),
            Some(AutoBypassReason::ProxyCore)
        );
        assert_eq!(cfg.check_auto_bypass("clash-verge-rev", "", 443), None);
        assert_eq!(cfg.check_auto_bypass("svchost.exe", "", 443), None);
        assert_eq!(cfg.check_auto_bypass("chrome.exe", "", 443), None);
        assert_eq!(cfg.check_auto_bypass("", "", 53), None);

        let disabled = DnsAndLeakConfig {
            auto_exempt_proxy_cores: false,
            prevent_dnscache_loop: false,
            ..cfg
        };
        assert_eq!(disabled.check_auto_bypass("FlClash.exe", "", 443), None);
        assert_eq!(disabled.check_auto_bypass("svchost.exe", "", 53), None);
    }
}
