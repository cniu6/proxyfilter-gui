use serde::{Deserialize, Serialize};
use std::net::IpAddr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EngineMode {
    /// Windows WFP connect-redirect callout driver (needs a Microsoft-signed driver)
    WfpCalloutRedirect,
    /// Virtual TUN adapter (wintun / utun) + userspace TCP/IP stack (smoltcp)
    Tun,
    /// Kernel packet/socket interception without DLL injection (WinDivert / ProxyBridge style)
    WinDivert,
    /// Native Windows Filtering Platform (user-mode firewall permit/block/NIC pin)
    WfpFirewall,
    /// Reserved interface-routing backend, distinct from per-socket binding
    DirectNic,
    /// Reserved Winsock engine
    WinsockHook,
    /// Local HTTP CONNECT and SOCKS5 inbound proxy server
    MixedInbound,
    /// Manual PAC endpoint on the Mixed listener. Leaves system proxy settings untouched.
    SystemProxyPac,
    /// Linux nftables: TCP `redirect` and UDP `tproxy` to a loopback relay; per-app decisions
    /// come from the socket owner.
    NftRedirect,
    /// Linux eBPF cgroup socket hooks rewrite `connect`/`sendmsg` to a loopback relay
    /// and record the original destination and process id.
    EbpfRedirect,
    /// macOS pf `route-to lo0` plus `rdr` to a loopback relay (no signing needed).
    PfRedirect,
    /// macOS Network Extension transparent proxy (needs an Apple-signed system extension).
    NetworkExtension,
}

impl EngineMode {
    /// Localized display name for this value.
    pub fn label(&self) -> &'static str {
        match self {
            Self::WfpCalloutRedirect => "WFP Callout 内核重定向",
            Self::Tun => "TUN 虚拟网卡",
            Self::WinDivert => "WinDivert",
            Self::WfpFirewall => "Windows WFP 原生防火墙与接口隔离",
            Self::DirectNic => "指定网卡直连",
            Self::WinsockHook => "Winsock Hook",
            Self::MixedInbound => "本地 Mixed 入站 (HTTP CONNECT / SOCKS5)",
            Self::SystemProxyPac => "本机手动 PAC (不修改系统代理)",
            Self::NftRedirect => "nftables 按程序重定向",
            Self::EbpfRedirect => "eBPF 连接钩子",
            Self::PfRedirect => "pf 重定向",
            Self::NetworkExtension => "Network Extension 透明代理",
        }
    }

    /// Compact display name for tables.
    pub fn short_name(&self) -> &'static str {
        match self {
            Self::WfpCalloutRedirect => "WFP-Redirect",
            Self::Tun => "TUN",
            Self::WinDivert => "WinDivert",
            Self::WfpFirewall => "WFP-FW",
            Self::DirectNic => "DirectNIC",
            Self::WinsockHook => "DLL-Hook",
            Self::MixedInbound => "Mixed",
            Self::SystemProxyPac => "手动 PAC",
            Self::NftRedirect => "nftables",
            Self::EbpfRedirect => "eBPF",
            Self::PfRedirect => "pf",
            Self::NetworkExtension => "NE",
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
        }
    }

    /// Protocol capability. A usable route also requires node and engine support.
    pub fn supports_udp(&self) -> bool {
        matches!(self, Self::Socks5 | Self::Shadowsocks)
    }

    /// Upstream TCP protocols supported by the active Mixed relay.
    pub fn supports_mixed_tcp(&self) -> bool {
        matches!(self, Self::Http | Self::Socks5)
    }

    /// Upstream UDP protocols supported by the active Mixed relay.
    pub fn supports_mixed_udp(&self) -> bool {
        matches!(self, Self::Socks5)
    }
}

/// Configured upstream. Debug output omits addresses, labels and credentials.
#[derive(Clone, Serialize, Deserialize)]
pub struct ProxyNode {
    pub id: String,
    pub name: String,
    pub protocol: ProxyProtocol,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    pub supports_udp: bool,
    pub bind_nic_id: Option<String>,
    /// Elapsed probe time. None means the current session has no observation.
    #[serde(skip)]
    pub latency_ms: Option<u32>,
    /// Probe outcome for this session. Ignore stale data in saved or imported profiles.
    #[serde(skip)]
    pub healthy: bool,
    #[serde(default)]
    pub tx_bytes: u64,
    #[serde(default)]
    pub rx_bytes: u64,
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
    pub tx_bps: u64,
    pub rx_bps: u64,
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
    /// Stored preference only. A match does not switch the active engine.
    pub preferred_engine: Option<EngineMode>,
    pub action: RuleAction,
    /// Legacy annotation, not a verified compatibility guarantee.
    #[serde(default)]
    pub anti_cheat_safe: bool,
    /// Egress adapter for the proxy hop selected by Proxy/AdaptiveGroup (including an adaptive direct fallback).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_nic: Option<String>,
    /// Action for UDP/QUIC flows. TCP keeps using `action`. Only valid with `protocol == Any`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub udp_action: Option<RuleAction>,
    /// With both `domains` and `cidrs` set: true = domain OR address match, false (legacy) = both required.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub match_any_host: bool,
    /// Operator annotation / rationale for this rule.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// Optional rule labels for grouping, filtering and forward extensions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Initial in-memory count. Profile imports must not manufacture live hits.
    #[serde(skip)]
    pub hit_count: u64,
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
            preferred_engine: None,
            action: RuleAction::Direct,
            anti_cheat_safe: false,
            via_nic: None,
            udp_action: None,
            match_any_host: false,
            notes: String::new(),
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

    /// Localized display name for this value.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Real => "已实装可用",
            Self::Experimental => "实验阶段",
            Self::PreRegisteredStub => "已预留接口 (待实装)",
        }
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
#[derive(Debug, Clone, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NicBindingPolicy {
    pub id: String,
    pub process_pattern: String,
    pub target_nic_id: String,
    pub target_nic_name: String,
    /// Legacy preference only. Socket lifetime depends on the selected backend.
    pub zero_drop_on_exit: bool,
    #[serde(skip)]
    pub active_pid_count: u32,
    pub enabled: bool,
}

#[cfg(test)]
mod tests {
    use super::EngineMode;

    #[test]
    fn pac_labels_describe_manual_client_configuration() {
        let pac = EngineMode::SystemProxyPac;
        assert!(pac.label().contains("手动 PAC"));
        assert_eq!(pac.short_name(), "手动 PAC");
    }
}
