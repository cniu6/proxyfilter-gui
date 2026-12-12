use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DnsResolutionMode {
    /// Coexist cleanly with Xray / Mihomo / sing-box: auto-exclude proxy-core PIDs and pass through 198.18.0.0/15 FakeIP
    CoexistWithUpstreamCore,
    /// Built-in 198.18.0.0/15 FakeIP pool (<0.1ms instant reply, zero DNS leak, zero DNS loop)
    BuiltInFakeIp,
    /// Resolve remotely via SOCKS5/DoH while resolving proxy node hostnames via Bootstrap DNS
    SmartRemoteWithBootstrap,
    /// Direct system DNS (no proxy DNS hijack)
    SystemDirect,
}

impl DnsResolutionMode {
    pub fn label(&self) -> &'static str {
        match self {
            Self::CoexistWithUpstreamCore => "Xray / Mihomo 共存防环模式 (推荐)",
            Self::BuiltInFakeIp => "内置 FakeIP (198.18.0.0/15 零泄漏)",
            Self::SmartRemoteWithBootstrap => "智能远程 DNS + Bootstrap 防死锁",
            Self::SystemDirect => "仅系统直连解析 (不接管 DNS)",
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
            Self::DualStack => "双栈自动匹配",
            Self::BlockIpv6WhenProxyIsV4 => "代理仅支持 IPv4 时阻断 IPv6 防泄漏",
            Self::DirectIpv6 => "IPv6 走直连",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuicFallbackPolicy {
    ProxyOverSocks5Udp,
    DropUdp443ToForceTcp,
    DirectUdp,
}

impl QuicFallbackPolicy {
    pub fn label(&self) -> &'static str {
        match self {
            Self::ProxyOverSocks5Udp => "通过 SOCKS5/SS UDP 代理 QUIC",
            Self::DropUdp443ToForceTcp => "HTTP 节点自动丢弃 UDP:443 逼回 TCP",
            Self::DirectUdp => "QUIC 直连",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DnsAndLeakConfig {
    pub dns_mode: DnsResolutionMode,
    /// Direct DNS used ONLY to resolve proxy server domain names & exempt bootstrap queries
    pub bootstrap_dns: String,
    /// Remote DNS used inside proxy tunnel
    pub remote_dns: String,
    /// Auto-exempt upstream proxy cores (xray.exe, mihomo.exe, sing-box.exe, etc.) to prevent infinite DNS/TCP loops
    pub auto_exempt_proxy_cores: bool,
    pub exempt_process_names: Vec<String>,
    /// Auto-bypass Windows Dnscache (svchost.exe:53) loop when coexisting with upstream cores
    pub prevent_dnscache_loop: bool,
    /// Auto-bypass multicast/broadcast/link-local/mDNS/SSDP noise
    pub bypass_lan_multicast: bool,
    /// TUN strict_route: prevent Windows multi-homed adapter DHCP DNS leaks
    pub strict_route_anti_dns_leak: bool,
    /// UDP NAT session idle timeout in seconds (prevents gaming/QUIC stale slots)
    pub udp_session_timeout_secs: u64,
    /// Warn or auto-fallback when DLL hook hits Chrome/Edge CIG sandbox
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
                "clash-verge-service.exe".to_string(),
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
            quic_policy: QuicFallbackPolicy::DropUdp443ToForceTcp,
        }
    }
}

/// Lock-light FakeIP bi-directional pool in `198.18.0.0/15` (198.18.0.1 .. 198.19.255.254).
/// Responds to DNS queries in nanoseconds without hitting upstream DNS, then restores the real
/// domain name when the application connects to the FakeIP.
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
            next_offset: AtomicU64::new(1),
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
        match ip {
            IpAddr::V4(v4) => self.ip_to_domain.read().get(&v4).cloned(),
            IpAddr::V6(_) => None,
        }
    }

    pub fn is_fake_ip(ip: IpAddr) -> bool {
        match ip {
            IpAddr::V4(v4) => {
                let [a, b, ..] = v4.octets();
                a == 198 && (b == 18 || b == 19)
            }
            IpAddr::V6(_) => false,
        }
    }

    pub fn is_multicast_or_link_local(ip: IpAddr) -> bool {
        match ip {
            IpAddr::V4(v4) => {
                v4.is_multicast()
                    || v4.is_broadcast()
                    || v4.is_link_local()
                    || v4.is_unspecified()
            }
            IpAddr::V6(v6) => {
                v6.is_multicast()
                    || v6.is_unspecified()
                    || (v6.segments()[0] & 0xffc0) == 0xfe80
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
}
