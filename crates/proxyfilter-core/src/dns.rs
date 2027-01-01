use crate::dns_upstream::{parse_dns_upstream, DnsUpstream, MAX_DOH_URLS};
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
    /// Built-in DNS resolver / FakeIP. Old profiles load with the resolver off.
    pub server: DnsServerConfig,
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
                "verge-mihomo.exe".to_string(),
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
            server: DnsServerConfig::default(),
        }
    }
}

/// How the built-in resolver answers address queries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum DnsServerMode {
    /// Allocate reserved addresses and remember the domain behind each.
    #[default]
    FakeIp,
    /// Forward A/AAAA to the configured upstream resolvers.
    Normal,
}

/// Built-in DNS resolver. Users (or the TUN engine) point clients at it
/// explicitly; only `takeover_system_dns` changes what the system asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DnsServerConfig {
    pub enabled: bool,
    pub mode: DnsServerMode,
    /// IPv4 FakeIP pool (CIDR). Default `198.18.0.0/15`.
    pub fake_ip_pool_v4: String,
    /// IPv6 FakeIP pool (CIDR, ULA). Used only when TUN IPv6 is on.
    pub fake_ip_pool_v6: String,
    /// Upstream resolvers as `ip` or `ip:port` (plain UDP, TCP on truncation).
    pub upstreams: Vec<String>,
    /// Loopback UDP+TCP listener for Mixed mode; 0 disables the listener.
    pub listen_port: u16,
    /// Bound on remembered domain<->address mappings (LRU eviction).
    pub max_mappings: u32,
    /// Idle lifetime of a mapping in seconds.
    pub mapping_ttl_secs: u32,
    /// Global DNS: the engines' own lookups (node addresses, direct
    /// connections by name) use these servers instead of the system's.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub app_lookups: bool,
    /// Ask over HTTPS, using `doh_urls`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub doh: bool,
    /// `https://` resolver addresses.
    #[serde(skip_serializing_if = "is_default_doh_urls")]
    pub doh_urls: Vec<String>,
    /// Forced DoH: never fall back to plain DNS.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub doh_only: bool,
    /// TUN: make the system ask the built-in resolver. The tunnel adapter
    /// gets it as its DNS server; on Windows port 53 outside the tunnel is
    /// also blocked and the DNS Client service stops being exempt.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub takeover_system_dns: bool,
}

/// DoH servers offered until the user writes their own. Numeric, so reaching
/// them needs no other lookup.
pub const DOH_URLS_DEFAULT: [&str; 2] = ["https://1.1.1.1/dns-query", "https://8.8.8.8/dns-query"];

fn default_doh_urls() -> Vec<String> {
    DOH_URLS_DEFAULT.iter().map(|u| (*u).to_owned()).collect()
}

fn is_default_doh_urls(urls: &[String]) -> bool {
    urls == DOH_URLS_DEFAULT
}

pub const FAKE_IP_V4_DEFAULT: &str = "198.18.0.0/15";
pub const FAKE_IP_V6_DEFAULT: &str = "fdfe:dcba:9876::/64";
pub const DNS_MAPPINGS_RANGE: std::ops::RangeInclusive<u32> = 64..=1_000_000;
pub const DNS_MAPPING_TTL_RANGE: std::ops::RangeInclusive<u32> = 30..=86_400;

impl Default for DnsServerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: DnsServerMode::FakeIp,
            fake_ip_pool_v4: FAKE_IP_V4_DEFAULT.into(),
            fake_ip_pool_v6: FAKE_IP_V6_DEFAULT.into(),
            upstreams: vec!["1.1.1.1".into(), "8.8.8.8".into()],
            listen_port: 0,
            max_mappings: 65_536,
            mapping_ttl_secs: 3_600,
            app_lookups: false,
            doh: false,
            doh_urls: default_doh_urls(),
            doh_only: false,
            takeover_system_dns: false,
        }
    }
}

/// Parse `ip` or `ip:port` / `[v6]:port` (default port 53), canonicalizing
/// IPv4-mapped IPv6 addresses to plain IPv4 so socket families match.
pub fn parse_resolver_addr(text: &str) -> Option<std::net::SocketAddr> {
    let text = text.trim();
    if let Ok(sa) = text.parse::<std::net::SocketAddr>() {
        return Some(std::net::SocketAddr::new(sa.ip().to_canonical(), sa.port()));
    }
    let bare = text
        .strip_prefix('[')
        .and_then(|t| t.strip_suffix(']'))
        .unwrap_or(text);
    bare.parse::<IpAddr>()
        .ok()
        .map(|ip| std::net::SocketAddr::new(ip.to_canonical(), 53))
}

fn is_reserved_fake_v4_pool(net: ipnet::Ipv4Net) -> bool {
    use std::net::Ipv4Addr;
    const BENCHMARK: ipnet::Ipv4Net = ipnet::Ipv4Net::new_assert(Ipv4Addr::new(198, 18, 0, 0), 15);
    const CGNAT: ipnet::Ipv4Net = ipnet::Ipv4Net::new_assert(Ipv4Addr::new(100, 64, 0, 0), 10);
    const RFC1918_10: ipnet::Ipv4Net = ipnet::Ipv4Net::new_assert(Ipv4Addr::new(10, 0, 0, 0), 8);
    const RFC1918_172: ipnet::Ipv4Net =
        ipnet::Ipv4Net::new_assert(Ipv4Addr::new(172, 16, 0, 0), 12);
    const RFC1918_192: ipnet::Ipv4Net =
        ipnet::Ipv4Net::new_assert(Ipv4Addr::new(192, 168, 0, 0), 16);
    [BENCHMARK, CGNAT, RFC1918_10, RFC1918_172, RFC1918_192]
        .iter()
        .any(|allowed| allowed.contains(&net))
}

impl DnsServerConfig {
    pub fn pool_v4(&self) -> anyhow::Result<ipnet::Ipv4Net> {
        let net: ipnet::Ipv4Net = self
            .fake_ip_pool_v4
            .trim()
            .parse()
            .map_err(|_| anyhow::anyhow!("FakeIP IPv4 地址池不是有效的 CIDR"))?;
        anyhow::ensure!(
            (8..=24).contains(&net.prefix_len()),
            "FakeIP IPv4 地址池前缀须在 /8 到 /24 之间"
        );
        anyhow::ensure!(
            net.network() == net.addr() && is_reserved_fake_v4_pool(net),
            "FakeIP IPv4 地址池必须是对齐的保留网段"
        );
        Ok(net)
    }

    pub fn pool_v6(&self) -> anyhow::Result<ipnet::Ipv6Net> {
        let net: ipnet::Ipv6Net = self
            .fake_ip_pool_v6
            .trim()
            .parse()
            .map_err(|_| anyhow::anyhow!("FakeIP IPv6 地址池不是有效的 CIDR"))?;
        anyhow::ensure!(
            (48..=112).contains(&net.prefix_len()),
            "FakeIP IPv6 地址池前缀须在 /48 到 /112 之间"
        );
        anyhow::ensure!(
            net.network() == net.addr() && (net.network().segments()[0] & 0xfe00) == 0xfc00,
            "FakeIP IPv6 地址池必须是对齐的 ULA（fc00::/7）网段"
        );
        Ok(net)
    }

    /// Servers in the order they are asked: DoH first when it is on, then
    /// plain DNS unless DoH is forced.
    pub fn servers(&self) -> Vec<DnsUpstream> {
        let doh = self
            .doh
            .then_some(&self.doh_urls)
            .into_iter()
            .flatten()
            .filter_map(|u| parse_dns_upstream(u))
            .filter(|u| matches!(u, DnsUpstream::Https(_)));
        let plain = (!(self.doh && self.doh_only))
            .then(|| self.resolvers())
            .into_iter()
            .flatten()
            .map(DnsUpstream::Plain);
        doh.chain(plain).collect()
    }

    /// Whether anything asks these servers.
    pub fn in_use(&self) -> bool {
        self.enabled || self.app_lookups
    }

    /// The configured plain resolvers.
    pub fn resolvers(&self) -> Vec<std::net::SocketAddr> {
        self.upstreams
            .iter()
            .filter_map(|u| parse_resolver_addr(u))
            .collect()
    }

    /// Whether an upstream DNS server (global or per-node) is usable, outside
    /// FakeIP pools, and does not loop back to the built-in DNS listener.
    pub(crate) fn allows_upstream(&self, server: &DnsUpstream) -> anyhow::Result<bool> {
        let pool_v4 = self.pool_v4()?;
        let pool_v6 = self.pool_v6()?;
        Ok(self.allows_upstream_with_pools(server, pool_v4, pool_v6))
    }

    fn allows_upstream_with_pools(
        &self,
        server: &DnsUpstream,
        pool_v4: ipnet::Ipv4Net,
        pool_v6: ipnet::Ipv6Net,
    ) -> bool {
        if !server.is_usable() {
            return false;
        }
        if self.listen_port != 0 && server.port() == self.listen_port && server.is_loopback_target()
        {
            return false;
        }
        match server.ip().map(|ip| ip.to_canonical()) {
            Some(IpAddr::V4(v4)) => !pool_v4.contains(&v4),
            Some(IpAddr::V6(v6)) => !pool_v6.contains(&v6),
            None => true,
        }
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        let pool_v4 = self.pool_v4()?;
        let pool_v6 = self.pool_v6()?;
        anyhow::ensure!(
            DNS_MAPPINGS_RANGE.contains(&self.max_mappings),
            "FakeIP 映射上限超出范围"
        );
        anyhow::ensure!(
            DNS_MAPPING_TTL_RANGE.contains(&self.mapping_ttl_secs),
            "FakeIP 映射有效期超出范围"
        );
        anyhow::ensure!(self.upstreams.len() <= 8, "上游 DNS 数量过多");
        for upstream in &self.upstreams {
            let addr = parse_resolver_addr(upstream)
                .ok_or_else(|| anyhow::anyhow!("上游 DNS 地址无效"))?;
            let ip = addr.ip().to_canonical();
            anyhow::ensure!(
                addr.port() != 0
                    && !ip.is_unspecified()
                    && !ip.is_multicast()
                    && !matches!(ip, IpAddr::V4(v4) if v4.is_broadcast()),
                "上游 DNS 地址无效"
            );
            anyhow::ensure!(
                !(self.listen_port != 0 && ip.is_loopback() && addr.port() == self.listen_port),
                "上游 DNS 不能指向内置解析器自身"
            );
            let in_pool = match ip {
                IpAddr::V4(v4) => pool_v4.contains(&v4),
                IpAddr::V6(v6) => pool_v6.contains(&v6),
            };
            anyhow::ensure!(!in_pool, "上游 DNS 不能位于 FakeIP 地址池");
        }
        if self.doh {
            anyhow::ensure!(self.doh_urls.len() <= MAX_DOH_URLS, "DoH 地址数量过多");
            anyhow::ensure!(!self.doh_urls.is_empty(), "启用 DoH 需要至少一个 DoH 地址");
            let has_plain_bootstrap = !self.doh_only && !self.upstreams.is_empty();
            for url in &self.doh_urls {
                let server = parse_dns_upstream(url)
                    .filter(|u| matches!(u, DnsUpstream::Https(_)) && u.is_usable())
                    .ok_or_else(|| anyhow::anyhow!("DoH 地址无效"))?;
                // A DoH server named by host needs at least one plain DNS upstream to bootstrap it.
                anyhow::ensure!(
                    has_plain_bootstrap || server.ip().is_some(),
                    "无普通上游 DNS 或强制 DoH 时地址须写成 IP，例如 https://1.1.1.1/dns-query"
                );
                anyhow::ensure!(
                    !(self.listen_port != 0
                        && server.port() == self.listen_port
                        && server.is_loopback_target()),
                    "上游 DNS 不能指向内置解析器自身"
                );
                let in_pool = match server.ip().map(|ip| ip.to_canonical()) {
                    Some(IpAddr::V4(v4)) => pool_v4.contains(&v4),
                    Some(IpAddr::V6(v6)) => pool_v6.contains(&v6),
                    None => false,
                };
                anyhow::ensure!(!in_pool, "上游 DNS 不能位于 FakeIP 地址池");
            }
        }
        // Direct flows and Normal mode both need a resolver to ask.
        anyhow::ensure!(
            !self.in_use() || !self.servers().is_empty(),
            "启用 DNS 需要至少一个上游 DNS"
        );
        Ok(())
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
    /// Whether the TUN engine should answer the system's own DNS queries.
    pub fn takes_over_system_dns(&self) -> bool {
        self.server.enabled && self.server.takeover_system_dns
    }

    /// Checks verified local peer identity for proxy-core recursion or Windows Dnscache port-53 loops.
    pub fn check_auto_bypass(
        &self,
        process_name: &str,
        process_path: &str,
        dst_port: u16,
    ) -> Option<AutoBypassReason> {
        let source = if !process_name.is_empty() {
            process_name
        } else {
            process_path
        };
        let base = source.rsplit(['\\', '/']).next().unwrap_or("").trim();
        if base.is_empty() {
            return None;
        }
        if self.prevent_dnscache_loop && dst_port == 53 && same_program(base, "svchost.exe") {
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
        assert_eq!(
            cfg.check_auto_bypass("verge-mihomo.exe", "", 443),
            Some(AutoBypassReason::ProxyCore)
        );
        assert!(cfg
            .exempt_process_names
            .iter()
            .any(|name| name.eq_ignore_ascii_case("verge-mihomo.exe")));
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

    #[test]
    fn check_auto_bypass_handles_full_path_in_process_name_and_extensionless_svchost() {
        let cfg = DnsAndLeakConfig::default();
        assert_eq!(
            cfg.check_auto_bypass(r"C:\Windows\System32\svchost.exe", "", 53),
            Some(AutoBypassReason::DnsCacheLoop)
        );
        assert_eq!(
            cfg.check_auto_bypass("svchost", "", 53),
            Some(AutoBypassReason::DnsCacheLoop)
        );
        assert_eq!(
            cfg.check_auto_bypass("/usr/local/bin/xray", "", 443),
            Some(AutoBypassReason::ProxyCore)
        );
    }

    fn server() -> DnsServerConfig {
        DnsServerConfig {
            enabled: true,
            ..DnsServerConfig::default()
        }
    }

    #[test]
    fn server_defaults_validate_and_old_profiles_load_with_it_off() {
        server().validate().unwrap();
        let old: DnsAndLeakConfig =
            serde_json::from_str(r#"{"auto_exempt_proxy_cores":false}"#).unwrap();
        assert!(!old.server.enabled);
        assert_eq!(old.server, DnsServerConfig::default());
        assert!(old.server.validate().is_ok());
        let partial: DnsAndLeakConfig =
            serde_json::from_str(r#"{"server":{"enabled":true,"mode":"normal"}}"#).unwrap();
        assert!(partial.server.enabled && partial.server.mode == DnsServerMode::Normal);
        assert_eq!(partial.server.fake_ip_pool_v4, FAKE_IP_V4_DEFAULT);
        let round: DnsAndLeakConfig =
            serde_json::from_str(&serde_json::to_string(&partial).unwrap()).unwrap();
        assert_eq!(round.server, partial.server);
    }

    #[test]
    fn doh_is_off_by_default_and_forced_doh_drops_plain_dns() {
        let cfg = server();
        assert!(!cfg.doh && !cfg.doh_only && !cfg.app_lookups);
        assert!(cfg
            .servers()
            .iter()
            .all(|s| matches!(s, DnsUpstream::Plain(_))));
        // Untouched settings are not written, so older builds still load them.
        let text = serde_json::to_string(&DnsServerConfig::default()).unwrap();
        for key in ["app_lookups", "doh", "doh_urls", "doh_only"] {
            assert!(!text.contains(&format!("\"{key}\"")), "{key}");
        }
        let doh = DnsServerConfig {
            doh: true,
            ..server()
        };
        doh.validate().unwrap();
        assert!(matches!(doh.servers()[0], DnsUpstream::Https(_)));
        assert_eq!(doh.servers().len(), 4);
        let forced = DnsServerConfig {
            doh_only: true,
            upstreams: vec![],
            ..doh.clone()
        };
        forced.validate().unwrap();
        assert_eq!(forced.servers().len(), 2);
        for urls in [
            vec![],
            vec!["1.1.1.1".to_owned()],
            vec!["https://dns.example/dns-query".to_owned()],
            vec!["https://198.18.0.9/dns-query".to_owned()],
        ] {
            let bad = DnsServerConfig {
                doh_urls: urls.clone(),
                ..forced.clone()
            };
            assert!(bad.validate().is_err(), "{urls:?}");
        }
        // A named server is fine while plain DNS may still find it.
        let named = DnsServerConfig {
            doh_urls: vec!["https://dns.example/dns-query".into()],
            ..doh
        };
        named.validate().unwrap();
        let app = DnsServerConfig {
            app_lookups: true,
            upstreams: vec![],
            ..DnsServerConfig::default()
        };
        assert!(app.validate().is_err());
    }

    #[test]
    fn doh_rejects_self_loop_and_unguarded_named_servers_without_plain_resolvers() {
        // DoH URL pointing to the built-in DNS listener port must be rejected.
        for loop_url in [
            "https://127.0.0.1:5300/dns-query",
            "https://[::1]:5300/dns-query",
            "https://localhost:5300/dns-query",
        ] {
            let bad = DnsServerConfig {
                doh: true,
                listen_port: 5300,
                doh_urls: vec![loop_url.into()],
                ..server()
            };
            assert!(bad.validate().is_err(), "{loop_url}");
        }

        // Named DoH server without any plain DNS upstream to bootstrap it must be rejected
        // even when `doh_only == false`.
        let unbootstrapped = DnsServerConfig {
            doh: true,
            doh_only: false,
            upstreams: vec![],
            doh_urls: vec!["https://dns.example/dns-query".into()],
            ..server()
        };
        assert!(unbootstrapped.validate().is_err());
    }

    #[test]
    fn server_pools_are_validated() {
        for bad in [
            "198.18.0.0/25", // smaller than a /24
            "198.18.0.0/7",  // larger than a /8
            "198.18.0.5/24", // not aligned
            "127.0.0.0/24",  // loopback
            "224.0.0.0/24",  // multicast
            "0.0.0.0/8",     // unspecified
            "169.254.0.0/16",
            "1.1.1.0/24",
            "8.8.8.0/24",
            "nonsense",
            "",
        ] {
            let cfg = DnsServerConfig {
                fake_ip_pool_v4: bad.into(),
                ..server()
            };
            assert!(cfg.validate().is_err(), "{bad}");
        }
        for good in ["198.18.0.0/15", "10.200.0.0/16", "100.64.0.0/24"] {
            let cfg = DnsServerConfig {
                fake_ip_pool_v4: good.into(),
                ..server()
            };
            assert!(cfg.validate().is_ok(), "{good}");
        }
        for bad in [
            "2001:db8::/64",
            "fdfe:dcba:9876::/120",
            "fdfe:dcba:9876::1/64",
            "fd00::/32",
        ] {
            let cfg = DnsServerConfig {
                fake_ip_pool_v6: bad.into(),
                ..server()
            };
            assert!(cfg.validate().is_err(), "{bad}");
        }
    }

    #[test]
    fn server_upstreams_limits_and_listener_are_validated() {
        let with = |upstreams: &[&str], listen_port: u16| DnsServerConfig {
            upstreams: upstreams.iter().map(|s| s.to_string()).collect(),
            listen_port,
            ..server()
        };
        assert!(with(
            &["1.1.1.1", "8.8.8.8:5353", "[2606:4700::1111]:53", "::1"],
            0
        )
        .validate()
        .is_ok());
        for bad in [
            &["not-an-ip"][..],
            &["0.0.0.0"],
            &["224.0.0.1"],
            &["1.1.1.1:0"],
            &["198.18.0.9"],
            &[],
        ] {
            assert!(with(bad, 0).validate().is_err(), "{bad:?}");
        }
        // Disabled configs may keep an empty list while the user edits it.
        let off = DnsServerConfig {
            enabled: false,
            upstreams: vec![],
            ..server()
        };
        assert!(off.validate().is_ok());
        // The resolver may not forward to its own loopback listener.
        assert!(with(&["198.18.0.9"], 0).validate().is_err());
        assert!(with(&["fdfe:dcba:9876::5"], 0).validate().is_err());
        let custom_pool = DnsServerConfig {
            fake_ip_pool_v4: "10.200.0.0/16".into(),
            upstreams: vec!["10.200.0.5".into()],
            ..server()
        };
        assert!(custom_pool.validate().is_err());
        assert!(with(&["127.0.0.1:5300"], 5300).validate().is_err());
        assert!(with(&["127.0.0.1:5301"], 5300).validate().is_ok());
        let many: Vec<&str> = vec!["1.1.1.1"; 9];
        assert!(with(&many, 0).validate().is_err());
        for bad in [
            DnsServerConfig {
                max_mappings: 1,
                ..server()
            },
            DnsServerConfig {
                max_mappings: 5_000_000,
                ..server()
            },
            DnsServerConfig {
                mapping_ttl_secs: 1,
                ..server()
            },
        ] {
            assert!(bad.validate().is_err());
        }
        assert_eq!(
            parse_resolver_addr(" 9.9.9.9 "),
            Some("9.9.9.9:53".parse().unwrap())
        );
        assert_eq!(
            parse_resolver_addr("[2001:db8::1]"),
            Some("[2001:db8::1]:53".parse().unwrap())
        );
        assert_eq!(parse_resolver_addr("example.com"), None);
    }
}
