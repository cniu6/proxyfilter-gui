use serde::{Deserialize, Serialize};
use std::net::IpAddr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EngineMode {
    /// Virtual TUN adapter (wintun / utun) + userspace TCP/IP stack (smoltcp)
    #[cfg_attr(
        not(any(target_os = "linux", all(windows, not(target_arch = "aarch64")))),
        serde(alias = "DirectNic")
    )]
    Tun,
    /// Kernel packet/socket interception without DLL injection (WinDivert / ProxyBridge style)
    #[cfg_attr(all(windows, not(target_arch = "aarch64")), serde(alias = "DirectNic"))]
    WinDivert,
    /// Native Windows Filtering Platform (user-mode firewall permit/block/NIC pin)
    WfpFirewall,
    /// Local HTTP CONNECT and SOCKS5 inbound proxy server
    MixedInbound,
    /// Linux nftables: TCP `redirect` and UDP `tproxy` to a loopback relay; per-app decisions
    /// come from the socket owner.
    #[cfg_attr(target_os = "linux", serde(alias = "DirectNic"))]
    NftRedirect,
    /// Linux eBPF cgroup socket hooks rewrite `connect`/`sendmsg` to a loopback relay
    /// and record the original destination and process id.
    EbpfRedirect,
    /// macOS pf `route-to lo0` plus `rdr` to a loopback relay (no signing needed).
    PfRedirect,
    /// macOS Network Extension transparent proxy (needs an Apple-signed system extension).
    NetworkExtension,
    /// Windows: NT KERNEL's WinpkFilter NDIS driver rewrites
    /// packets below the IP stack.
    NdisFilter,
    /// Linux nftables TPROXY: TCP and UDP that other devices route through this
    /// machine are relayed by the rules. Takes none of this machine's own traffic.
    Gateway,
}

impl EngineMode {
    /// Compact display name for tables.
    pub fn short_name(&self) -> &'static str {
        match self {
            Self::Tun => "TUN",
            Self::WinDivert => "WinDivert",
            Self::WfpFirewall => "WFP-FW",
            Self::MixedInbound => "Mixed",
            Self::NftRedirect => "nftables",
            Self::EbpfRedirect => "eBPF",
            Self::PfRedirect => "pf",
            Self::NetworkExtension => "NE",
            Self::NdisFilter => "NDIS",
            Self::Gateway => "Gateway",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum TransportProtocol {
    Tcp,
    Udp,
    Quic,
    Icmp,
    Any,
}

impl TransportProtocol {
    /// Localized display name for this value.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Tcp => "TCP",
            Self::Udp => "UDP",
            Self::Quic => "QUIC",
            Self::Icmp => "ICMP",
            Self::Any => "ANY",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProxyProtocol {
    Socks5,
    Socks4a,
    Http,
    Https,
    Shadowsocks,
    /// An L2TPv2 server with PPP sign-in, dialled by the app itself.
    L2tp,
    /// A PPTP server: PPP with MS-CHAP-V2 and MPPE over GRE, dialled by the
    /// app itself.
    Pptp,
}

impl ProxyProtocol {
    /// Localized display name for this value.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Socks5 => "SOCKS5 (TCP+UDP)",
            Self::Socks4a => "SOCKS4a (TCP)",
            Self::Http => "HTTP CONNECT",
            Self::Https => "HTTPS (TLS)",
            Self::Shadowsocks => "Shadowsocks",
            Self::L2tp => "L2TP VPN",
            Self::Pptp => "PPTP VPN",
        }
    }

    /// Protocol capability. A usable route also requires node and engine support.
    pub fn supports_udp(&self) -> bool {
        matches!(
            self,
            Self::Socks5 | Self::Shadowsocks | Self::L2tp | Self::Pptp
        )
    }

    /// A VPN server rather than a proxy: one signed-in link carries every
    /// connection, and the app opens it from this machine.
    pub fn is_vpn(&self) -> bool {
        matches!(self, Self::L2tp | Self::Pptp)
    }

    /// Upstream TCP protocols the engines can speak. Every variant is a TCP
    /// tunnel: SOCKS4a, SOCKS5, HTTP CONNECT, HTTP CONNECT inside TLS, and
    /// Shadowsocks AEAD.
    pub fn supports_mixed_tcp(&self) -> bool {
        matches!(
            self,
            Self::Http
                | Self::Https
                | Self::Socks5
                | Self::Socks4a
                | Self::Shadowsocks
                | Self::L2tp
                | Self::Pptp
        )
    }

    /// Upstream UDP protocols supported by the engines' UDP relays.
    pub fn supports_mixed_udp(&self) -> bool {
        matches!(
            self,
            Self::Socks5 | Self::Shadowsocks | Self::L2tp | Self::Pptp
        )
    }

    /// Whether the protocol can carry a username (SOCKS4a user id, SOCKS5
    /// RFC 1929, HTTP Basic).
    pub fn supports_username(&self) -> bool {
        matches!(
            self,
            Self::Socks5 | Self::Socks4a | Self::Http | Self::Https | Self::L2tp | Self::Pptp
        )
    }

    /// Whether the protocol carries a separate password. SOCKS4 has only a
    /// user id; Shadowsocks uses the password as pre-shared key material.
    pub fn supports_password(&self) -> bool {
        matches!(
            self,
            Self::Socks5 | Self::Http | Self::Https | Self::Shadowsocks | Self::L2tp | Self::Pptp
        )
    }

    /// Whether the connection to the proxy itself is wrapped in TLS.
    pub fn uses_tls(&self) -> bool {
        matches!(self, Self::Https)
    }

    /// Whether this protocol carries application payloads in plaintext over TCP,
    /// so splitting the first outgoing TLS ClientHello across two TCP writes can
    /// bypass middleboxes that reset single-packet SNI.
    pub fn supports_tls_fragment(&self) -> bool {
        matches!(self, Self::Socks5 | Self::Socks4a | Self::Http)
    }
}

impl std::fmt::Display for ProxyProtocol {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

/// Shadowsocks AEAD cipher (SIP004). Stream ciphers are intentionally absent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ShadowsocksCipher {
    #[serde(rename = "aes-128-gcm")]
    Aes128Gcm,
    #[serde(rename = "aes-256-gcm")]
    Aes256Gcm,
    #[serde(rename = "chacha20-ietf-poly1305")]
    Chacha20IetfPoly1305,
}

impl ShadowsocksCipher {
    /// Every supported cipher, in UI order.
    pub const ALL: [Self; 3] = [Self::Aes128Gcm, Self::Aes256Gcm, Self::Chacha20IetfPoly1305];

    /// Canonical wire/config name (also the Clash `cipher` value).
    pub fn name(&self) -> &'static str {
        match self {
            Self::Aes128Gcm => "aes-128-gcm",
            Self::Aes256Gcm => "aes-256-gcm",
            Self::Chacha20IetfPoly1305 => "chacha20-ietf-poly1305",
        }
    }

    /// Parse a canonical cipher name; unknown or legacy stream ciphers fail.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }

    /// Key length in bytes; SIP004 salts are the same size.
    pub fn key_len(&self) -> usize {
        match self {
            Self::Aes128Gcm => 16,
            Self::Aes256Gcm | Self::Chacha20IetfPoly1305 => 32,
        }
    }
}

impl std::fmt::Display for ShadowsocksCipher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// Longest organizational group name (in Unicode scalar values).
pub const MAX_GROUP_NAME_CHARS: usize = 48;
/// Longest organizational tag label (in Unicode scalar values).
pub const MAX_TAG_CHARS: usize = 32;
/// Most organizational tags attached to a single rule or node.
pub const MAX_TAGS_PER_ITEM: usize = 16;

/// Trim an optional group name, returning `None` when blank.
pub fn normalize_group(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// Trim, drop empties, and deduplicate tags case-insensitively while preserving order.
pub fn normalize_tags(raw: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for item in raw {
        let trimmed = item.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_lowercase()) {
            out.push(trimmed.to_owned());
        }
    }
    out
}

/// Split a `;` or `,`-delimited tag string into normalized tags.
pub fn parse_tags(raw: &str) -> Vec<String> {
    normalize_tags(raw.split([';', ',', '；', '，']).map(str::to_owned))
}

/// Whether a stored group name is valid (trimmed, bounded, no control chars).
pub fn valid_group(group: &str) -> bool {
    !group.is_empty()
        && group.trim() == group
        && group.chars().count() <= MAX_GROUP_NAME_CHARS
        && !group.chars().any(char::is_control)
}

/// Whether stored tags are valid (bounded count/length, trimmed, unique case-insensitively).
pub fn valid_tags(tags: &[String]) -> bool {
    if tags.len() > MAX_TAGS_PER_ITEM {
        return false;
    }
    let mut seen = std::collections::HashSet::with_capacity(tags.len());
    tags.iter().all(|tag| {
        !tag.is_empty()
            && tag.trim() == tag
            && tag.chars().count() <= MAX_TAG_CHARS
            && !tag.chars().any(char::is_control)
            && seen.insert(tag.to_lowercase())
    })
}

/// The bare form of a node host. Some import formats write IPv6 literals as
/// `[::1]`; every consumer expects `::1`, so a bracketed IP loses its brackets
/// while anything else (including a malformed pair) is returned unchanged.
pub fn bare_ip_host(host: &str) -> &str {
    match host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        Some(inner) if inner.parse::<std::net::IpAddr>().is_ok() => inner,
        _ => host,
    }
}

fn de_node_host<'de, D: serde::Deserializer<'de>>(de: D) -> Result<String, D::Error> {
    let raw = String::deserialize(de)?;
    Ok(bare_ip_host(&raw).to_owned())
}

/// Configured upstream. Debug output omits addresses, labels and credentials.
#[derive(Clone, Serialize, Deserialize)]
pub struct ProxyNode {
    pub id: String,
    pub name: String,
    pub protocol: ProxyProtocol,
    #[serde(deserialize_with = "de_node_host")]
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    /// Shadowsocks AEAD cipher. Required for, and only valid with, `Shadowsocks`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cipher: Option<ShadowsocksCipher>,
    /// Skip TLS certificate verification for `Https` nodes. Off by default; an
    /// unverified proxy can read every credential and request.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tls_skip_verify: bool,
    /// Split the first outgoing TLS ClientHello on each proxied TCP flow into
    /// two TCP writes (5-byte record header first, remainder next). Only valid
    /// on plaintext TCP proxy protocols (`Socks5`, `Socks4a`, `Http`); off by
    /// default and not encryption.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tls_fragment: bool,
    /// IPsec pre-shared key of an L2TP server that asks for one. Only valid
    /// with `L2tp`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipsec_psk: Option<String>,
    pub supports_udp: bool,
    pub bind_nic_id: Option<String>,
    /// Resolvers of this node's own (`ip[:port]` or `https://…`), used for its
    /// server address and, through the node, for the names it is asked to
    /// reach. Empty follows the global DNS and lets the proxy resolve names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dns: Vec<String>,
    /// Optional organizational labels/tags (independent from `ProxyGroup` routing membership).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Elapsed probe time. None means the current session has no observation.
    #[serde(skip)]
    pub latency_ms: Option<u32>,
    /// Probe outcome for this session. Ignore stale data in saved or imported profiles.
    #[serde(skip)]
    pub healthy: bool,
}

/// Longest username or password an RFC 1929 SOCKS5 request can carry.
pub const MAX_CREDENTIAL_BYTES: usize = 255;

fn valid_secret(value: &str) -> bool {
    !value.is_empty() && value.len() <= MAX_CREDENTIAL_BYTES && !value.chars().any(char::is_control)
}

impl ProxyNode {
    /// Whether any proxy-authentication secret or user id is configured.
    pub fn has_credentials(&self) -> bool {
        self.username.is_some() || self.password.is_some()
    }

    /// First structural problem in the node's authentication, cipher and TLS
    /// options for its protocol, or `None` when they are consistent. Values are
    /// never included in the result.
    pub fn auth_issue(&self) -> Option<crate::issue::Issue> {
        use crate::issue::Issue;
        let user = self.username.as_deref();
        let pass = self.password.as_deref();
        if user.is_some_and(|u| !valid_secret(u)) || pass.is_some_and(|p| !valid_secret(p)) {
            return Some(Issue::Credentials);
        }
        // A VPN server signs its users in, so both halves are needed.
        if self.protocol.is_vpn() && (user.is_none() || pass.is_none()) {
            return Some(Issue::Credentials);
        }
        if let Some(psk) = &self.ipsec_psk {
            if self.protocol != ProxyProtocol::L2tp || !valid_secret(psk) {
                return Some(Issue::Credentials);
            }
        }
        if self.protocol == ProxyProtocol::Shadowsocks {
            // The password is the pre-shared key; there is no user name.
            if user.is_some() || pass.is_none() || self.cipher.is_none() {
                return Some(Issue::ProxyCipher);
            }
        } else if self.cipher.is_some() {
            return Some(Issue::ProxyCipher);
        } else if (user.is_some() && !self.protocol.supports_username())
            || (pass.is_some() && !self.protocol.supports_password())
            // A password without a user name has no wire representation.
            || (pass.is_some() && user.is_none())
            // HTTP Basic joins the two with ':'.
            || (self.protocol == ProxyProtocol::Http || self.protocol == ProxyProtocol::Https)
                && user.is_some_and(|u| u.contains(':'))
        {
            return Some(Issue::Credentials);
        }
        if self.tls_skip_verify && !self.protocol.uses_tls() {
            return Some(Issue::ProxyTls);
        }
        if self.tls_fragment && !self.protocol.supports_tls_fragment() {
            return Some(Issue::ProxyTls);
        }
        None
    }
}

impl std::fmt::Debug for ProxyNode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProxyNode")
            .field("protocol", &self.protocol)
            .field("supports_udp", &self.supports_udp)
            .field("latency_ms", &self.latency_ms)
            .field("healthy", &self.healthy)
            .finish_non_exhaustive()
    }
}

/// Strategy used by a logical [`ProxyGroup`] when picking its active upstream node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum ProxyGroupStrategy {
    /// Operator chooses the active member explicitly.
    #[default]
    Manual,
    /// Selects the lowest-latency healthy member within `max_latency_ms`.
    AutoFastest,
    /// Tries members in configured priority order and fails over past unhealthy ones.
    Failover,
    /// Rotates across healthy compatible members per flow.
    LoadBalance,
    /// Any healthy compatible member, picked anew for each flow.
    Random,
}

const fn default_group_latency_ms() -> u32 {
    2500
}

const fn default_group_tolerance_ms() -> u32 {
    30
}

/// Logical upstream selector referenced by rules identically to a single proxy node.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyGroup {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub strategy: ProxyGroupStrategy,
    #[serde(default)]
    pub members: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_member: Option<String>,
    #[serde(default = "default_group_latency_ms")]
    pub max_latency_ms: u32,
    #[serde(default = "default_group_tolerance_ms")]
    pub tolerance_ms: u32,
    #[serde(default)]
    pub fallback_direct: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bind_nic_id: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

impl Default for ProxyGroup {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            strategy: ProxyGroupStrategy::Manual,
            members: Vec::new(),
            selected_member: None,
            max_latency_ms: default_group_latency_ms(),
            tolerance_ms: default_group_tolerance_ms(),
            fallback_direct: false,
            bind_nic_id: None,
            notes: String::new(),
        }
    }
}

impl std::fmt::Debug for ProxyGroup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProxyGroup")
            .field("strategy", &self.strategy)
            .field("members", &self.members.len())
            .field("max_latency_ms", &self.max_latency_ms)
            .field("tolerance_ms", &self.tolerance_ms)
            .field("fallback_direct", &self.fallback_direct)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkInterfaceInfo {
    pub id: String,
    pub luid: u64,
    pub if_index: u32,
    pub name: String,
    pub friendly_name: String,
    pub ipv4: Vec<String>,
    pub ipv6: Vec<String>,
    pub gateway: Option<String>,
    pub mac: Option<String>,
    pub speed_mbps: u64,
    pub is_up: bool,
    pub is_physical: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuleAction {
    /// Route through a specific proxy node ID
    Proxy(String),
    /// Direct connection via default gateway
    Direct,
    /// Request per-socket interface binding. Binding failure must abort the route.
    DirectNic(String),
    /// Reject the flow in the engine handling it.
    Block,
    /// Choose the fastest measured healthy candidate within the limit. Unknown health cannot authorize direct fallback.
    AdaptiveGroup {
        candidates: Vec<String>,
        fallback_direct: bool,
        max_latency_ms: u32,
    },
}

impl RuleAction {
    /// Format a routing action without including any node credentials.
    pub fn summary(&self) -> String {
        match self {
            Self::Proxy(id) => format!("代理 -> {id}"),
            Self::Direct => "直连 (默认网卡)".to_string(),
            Self::DirectNic(nic) => format!("指定网卡直连 -> {nic}"),
            Self::Block => "阻断".to_string(),
            Self::AdaptiveGroup { candidates, .. } => {
                format!("自适应优选 ({} 节点)", candidates.len())
            }
        }
    }
}

/// Policy when a rule's bound egress NIC (`DirectNic` or `via_nic`) is missing or offline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum NicMissingPolicy {
    /// Fail-closed: block the connection so traffic never leaks onto another NIC.
    #[default]
    Block,
    /// Automatically fall back to the OS default egress (direct without NIC binding).
    FallbackDirect,
}

fn is_default_nic_missing_policy(policy: &NicMissingPolicy) -> bool {
    *policy == NicMissingPolicy::Block
}

/// The egress adapter of a rule's UDP action when it differs from `via_nic`.
/// Absent means the UDP action shares the rule's `via_nic`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UdpEgress {
    /// No rule-level adapter: the node or group binding, else the system route.
    System,
    /// Bind the UDP proxy hop to this adapter.
    Nic(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutingRule {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub priority: i32,
    /// Case-insensitive names or full paths. `*` spans any text, `?` one character.
    pub processes: Vec<String>,
    /// Domain patterns: exact ("api.github.com"), suffix (".google.com"), keyword ("*openai*")
    pub domains: Vec<String>,
    /// CIDR subnets: e.g., ["192.168.0.0/16", "10.0.0.0/8"]
    pub cidrs: Vec<String>,
    /// Port specs: "443", "8000-9000"
    pub ports: Vec<String>,
    pub protocol: TransportProtocol,
    pub action: RuleAction,
    /// Egress adapter for the proxy hop selected by Proxy/AdaptiveGroup (including an adaptive direct fallback).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_nic: Option<String>,
    /// What happens when the bound NIC (`DirectNic` or `via_nic`) disappears or goes offline.
    #[serde(default, skip_serializing_if = "is_default_nic_missing_policy")]
    pub nic_missing_policy: NicMissingPolicy,
    /// Action for UDP/QUIC flows. TCP keeps using `action`. Only valid with `protocol == Any`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub udp_action: Option<RuleAction>,
    /// Adapter of a proxied `udp_action` when it must differ from `via_nic`.
    /// A direct UDP action carries its adapter in `DirectNic` instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub udp_egress: Option<UdpEgress>,
    /// With both `domains` and `cidrs` set: true = domain OR address match, false = both required.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub match_any_host: bool,
    /// Optional organizational group name. Visual grouping only; never alters matching order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Optional organizational labels/tags for filtering and display.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Initial in-memory count. Profile imports must not manufacture live hits.
    #[serde(skip)]
    pub hit_count: u64,
}

impl RoutingRule {
    /// The rule-level egress adapter that applies to flows of `protocol`.
    pub fn via_nic_for(&self, protocol: TransportProtocol) -> Option<&str> {
        let udp = matches!(protocol, TransportProtocol::Udp | TransportProtocol::Quic);
        match &self.udp_egress {
            Some(UdpEgress::System) if udp => None,
            Some(UdpEgress::Nic(id)) if udp => Some(id),
            _ => self.via_nic.as_deref(),
        }
    }

    /// Drop a UDP adapter choice that no longer has a proxied UDP action.
    pub fn prune_udp_egress(&mut self) {
        if !matches!(
            self.udp_action,
            Some(RuleAction::Proxy(_) | RuleAction::AdaptiveGroup { .. })
        ) {
            self.udp_egress = None;
        }
    }
}

impl Default for RoutingRule {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            enabled: true,
            priority: 0,
            processes: Vec::new(),
            domains: Vec::new(),
            cidrs: Vec::new(),
            ports: Vec::new(),
            protocol: TransportProtocol::Any,
            action: RuleAction::Direct,
            via_nic: None,
            nic_missing_policy: NicMissingPolicy::Block,
            udp_action: None,
            udp_egress: None,
            match_any_host: false,
            group: None,
            tags: Vec::new(),
            hit_count: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConnectionState {
    Active,
    Closed,
    Blocked,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImplementationStage {
    /// Verified real data-plane implementation
    Real,
    /// Partially implemented / experimental
    Experimental,
    /// Pre-registered extension slot awaiting driver/kernel implementation
    PreRegisteredStub,
}

impl ImplementationStage {
    /// Whether the engine has a data plane that may be started. Experimental
    /// engines run but have not been verified on every target machine.
    pub fn runnable(&self) -> bool {
        !matches!(self, Self::PreRegisteredStub)
    }
}
/// Origin of a rule label. Older records keep their literal text: a user can
/// legitimately choose the same name or ID as a built-in routing decision.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuleSource {
    #[default]
    User,
    Default,
    Invalid,
    UdpListenerLoop,
    UdpUpstreamLoop,
    DnsTypeBlocked,
    InvalidDnsQuestion,
    DnsQuestionLoop,
    UdpNonUnicast,
    UdpNoCandidate,
    UdpMissingProxy,
    UdpUnsupportedProxy,
    UdpPolicy,
    UdpLimit,
    UdpGuard,
    LoopGuard,
}

/// A bounded connection event. `rule_name` retains its original text for logs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectionRecord {
    pub id: u64,
    pub timestamp_ms: u64,
    pub pid: u32,
    pub process_name: String,
    pub process_path: String,
    pub protocol: TransportProtocol,
    pub is_ipv6: bool,
    pub src_addr: String,
    pub dst_host: String,
    pub dst_ip: Option<IpAddr>,
    pub dst_port: u16,
    pub rule_name: String,
    #[serde(default)]
    pub rule_source: RuleSource,
    pub action_label: String,
    pub engine_used: EngineMode,
    pub nic_name: String,
    pub up_bytes: u64,
    pub down_bytes: u64,
    pub rtt_ms: u32,
    pub lifetime_ms: u64,
    pub state: ConnectionState,
    /// Why a failed connection failed, when the engine could tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<FailureReason>,
}

/// Coarse, user-facing cause of a failed connection. Never carries addresses
/// or raw error text, so it is safe to show and to copy into diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FailureReason {
    /// The rule's network adapter does not exist or is down on this machine.
    NicMissing,
    /// The adapter is up but has no address of the target's IP family.
    NicFamily,
    /// The destination or upstream proxy refused the connection.
    Refused,
    /// The destination or upstream proxy did not answer in time.
    Timeout,
    /// The connection was reset or aborted after it started.
    Reset,
    /// The target name could not be resolved.
    Resolve,
    /// The upstream proxy rejected the request or spoke an unexpected protocol.
    ProxyRejected,
    /// Any other cause.
    Other,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppUsageSummary {
    pub process_name: String,
    pub process_path: String,
    pub active_conns: u32,
    pub total_conns: u64,
    pub up_bytes: u64,
    pub down_bytes: u64,
    pub up_bps: u64,
    pub down_bps: u64,
    pub primary_action: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RouteFlowSummary {
    pub process_name: String,
    pub process_path: String,
    pub rule_name: String,
    pub rule_source: RuleSource,
    pub action_label: String,
    pub route_kind: String,
    pub route_target: String,
    pub active_conns: u32,
    pub total_conns: u64,
    pub up_bytes: u64,
    pub down_bytes: u64,
}

#[cfg(test)]
mod tests;
