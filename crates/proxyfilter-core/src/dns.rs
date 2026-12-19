use serde::{Deserialize, Serialize};
use std::net::IpAddr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ipv6LeakPolicy {
    DualStack,
    BlockIpv6WhenProxyIsV4,
    DirectIpv6,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum QuicFallbackPolicy {
    #[default]
    FollowRules,
    ProxyOverSocks5Udp,
    DropUdp443ToForceTcp,
    DirectUdp,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DnsAndLeakConfig {
    /// Automatically bypass recognized upstream proxy core processes to prevent loops.
    pub auto_exempt_proxy_cores: bool,
    pub exempt_process_names: Vec<String>,
    /// Prevent Windows Dnscache (`svchost.exe` -> port 53) recursion loops.
    pub prevent_dnscache_loop: bool,
    /// Classification hint for capture backends.
    pub bypass_lan_multicast: bool,
    /// Idle timeout for a SOCKS5 UDP association, in seconds.
    pub udp_session_timeout_secs: u64,
    pub ipv6_policy: Ipv6LeakPolicy,
    pub quic_policy: QuicFallbackPolicy,
}

impl Default for DnsAndLeakConfig {
    fn default() -> Self {
        Self {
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
            udp_session_timeout_secs: 180,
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
    /// ProxyFilterGUI's own connections (probes, update checks) caught by an
    /// engine that cannot skip its own process at the hook.
    OwnProcess,
}

impl AutoBypassReason {
    /// Rule name and log tag shown for an automatic direct route.
    pub fn labels(self) -> (&'static str, &'static str) {
        match self {
            Self::ProxyCore => ("ProxyCore Auto-Bypass", "proxy-core"),
            Self::DnsCacheLoop => ("Dnscache Loop Guard", "dnscache-port53"),
            Self::OwnProcess => ("Own Traffic Auto-Bypass", "own-process"),
        }
    }
}

/// Proxy cores recognised on every platform, in addition to the saved
/// `exempt_process_names`. Names compare without `.exe` and ignore case, so
/// one entry covers Windows, Linux and macOS. Cores that are not listed are
/// still found when a configured node points at their local listener.
pub const BUILTIN_PROXY_CORES: &[&str] = &[
    "xray.exe",
    "v2ray.exe",
    "v2rayn.exe",
    "v2raya",
    "sing-box.exe",
    "mihomo.exe",
    "verge-mihomo",
    "verge-mihomo-alpha",
    "clash.exe",
    "clash-meta.exe",
    "clash-premium",
    "clash-rs",
    "clash-verge.exe",
    "clash-verge-service.exe",
    "clash-nyanpasu.exe",
    "clashx",
    "clashx meta",
    "flclash.exe",
    "flclashcore",
    "ss-local.exe",
    "sslocal",
    "naive.exe",
    "hysteria",
    "tuic-client",
    "juicity-client",
    "trojan",
    "trojan-go",
    "gost",
    "brook",
    "nekobox_core",
    "nekoray_core",
    "hiddifycli",
    "dnscrypt-proxy.exe",
];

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
            && (self
                .exempt_process_names
                .iter()
                .any(|item| same_program(base, item))
                || BUILTIN_PROXY_CORES
                    .iter()
                    .any(|item| same_program(base, item)))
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

/// Returns true if `ip` belongs to the RFC 2544 / upstream FakeIP range `198.18.0.0/15`.
pub fn is_fake_ip(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            a == 198 && (b == 18 || b == 19)
        }
        IpAddr::V6(_) => false,
    }
}

/// Returns true if `ip` is multicast, broadcast, link-local or unspecified.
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn mapped_addresses_follow_ipv4_classification() {
        let addr = Ipv4Addr::new(198, 18, 0, 1);
        let mapped = IpAddr::V6(addr.to_ipv6_mapped());
        assert!(is_fake_ip(mapped));
        assert!(is_multicast_or_link_local(
            "::ffff:224.0.0.1".parse().unwrap()
        ));
        assert!(!is_fake_ip("::ffff:198.20.0.1".parse().unwrap()));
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
        // Saved configs keep their old list; built-in names still apply.
        let old = DnsAndLeakConfig {
            exempt_process_names: vec!["xray.exe".into()],
            ..DnsAndLeakConfig::default()
        };
        for core in [
            "verge-mihomo",
            "hysteria",
            "sslocal",
            "nekobox_core",
            "gost",
        ] {
            assert_eq!(
                old.check_auto_bypass(core, "", 443),
                Some(AutoBypassReason::ProxyCore),
                "{core}"
            );
        }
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
