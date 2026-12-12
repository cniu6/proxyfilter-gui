use serde::{Deserialize, Serialize};
use std::net::IpAddr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EngineMode {
    /// Proxifier v4 style kernel WFP ALE_CONNECT_REDIRECT / ALE_BIND_REDIRECT driver
    WfpCalloutRedirect,
    /// Virtual TUN adapter (wintun / utun) + userspace TCP/IP stack (smoltcp)
    Tun,
    /// Kernel packet/socket interception without DLL injection (WinDivert / ProxyBridge style)
    WinDivert,
    /// Native Windows Filtering Platform (user-mode firewall permit/block/NIC pin)
    WfpFirewall,
    /// Kernel-level NIC binding (IP_UNICAST_IF / OS Route / ALE_BIND_REDIRECT): survives software exit
    DirectNic,
    /// User-mode Winsock DLL injection / API hook (ForceBindIP / SocksCap64 style)
    WinsockHook,
    /// Local HTTP/HTTPS/SOCKS5 inbound proxy server
    MixedInbound,
    /// Windows WinINET / Registry system proxy & PAC script
    SystemProxyPac,
}

impl EngineMode {
    pub fn label(&self) -> &'static str {
        match self {
            Self::WfpCalloutRedirect => "WFP Callout 内核重定向 (Proxifier v4 路线)",
            Self::Tun => "TUN 虚拟网卡 + smoltcp (Clash / sing-box 路线)",
            Self::WinDivert => "WinDivert 无注入透明拦截 (ProxyBridge 路线)",
            Self::WfpFirewall => "Windows WFP 原生防火墙与接口隔离",
            Self::DirectNic => "指定物理网卡直连 (关软件不断链)",
            Self::WinsockHook => "Win 程序注入 / Winsock Hook (SocksCap64 / ForceBindIP)",
            Self::MixedInbound => "本地 Mixed 代理入站 (HTTP / SOCKS5 实装)",
            Self::SystemProxyPac => "系统代理 / PAC 脚本 (WinINET 零权限)",
        }
    }

    pub fn short_name(&self) -> &'static str {
        match self {
            Self::WfpCalloutRedirect => "WFP-Redirect",
            Self::Tun => "TUN",
            Self::WinDivert => "WinDivert",
            Self::WfpFirewall => "WFP-FW",
            Self::DirectNic => "DirectNIC",
            Self::WinsockHook => "DLL-Hook",
            Self::MixedInbound => "Mixed",
            Self::SystemProxyPac => "SysProxy",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TransportProtocol {
    Tcp,
    Udp,
    Quic,
    Icmp,
    Any,
}

impl TransportProtocol {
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
    pub fn label(&self) -> &'static str {
        match self {
            Self::Socks5 => "SOCKS5 (TCP+UDP)",
            Self::Socks4a => "SOCKS4a (TCP)",
            Self::Http => "HTTP CONNECT",
            Self::Https => "HTTPS (TLS)",
            Self::Shadowsocks => "Shadowsocks",
        }
    }

    pub fn supports_udp(&self) -> bool {
        matches!(self, Self::Socks5 | Self::Shadowsocks)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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
    pub latency_ms: Option<u32>,
    pub healthy: bool,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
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
    /// Bind directly to a physical NIC (zero-drop on app close when using kernel route / IP_UNICAST_IF)
    DirectNic(String),
    /// Block / drop connection (WFP or engine drop)
    Block,
    /// Adaptive group: auto-select fastest healthy proxy or fallback direct
    AdaptiveGroup {
        candidates: Vec<String>,
        fallback_direct: bool,
        max_latency_ms: u32,
    },
}

impl RuleAction {
    pub fn summary(&self) -> String {
        match self {
            Self::Proxy(id) => format!("代理 -> {id}"),
            Self::Direct => "直连 (默认网卡)".to_string(),
            Self::DirectNic(nic) => format!("指定网卡直连 -> {nic}"),
            Self::Block => "阻断 (DROP)".to_string(),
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
    /// Process names or wildcard globs, e.g., ["chrome.exe", "curl*"]
    pub processes: Vec<String>,
    /// Domain patterns: exact ("api.github.com"), suffix (".google.com"), keyword ("*openai*")
    pub domains: Vec<String>,
    /// CIDR subnets: e.g., ["192.168.0.0/16", "10.0.0.0/8"]
    pub cidrs: Vec<String>,
    /// Port specs: "443", "8000-9000"
    pub ports: Vec<String>,
    pub protocol: TransportProtocol,
    /// Preferred interception engine override for this rule (e.g., force DirectNic for anti-cheat games)
    pub preferred_engine: Option<EngineMode>,
    pub action: RuleAction,
    pub anti_cheat_safe: bool,
    pub hit_count: u64,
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
    pub fn label(&self) -> &'static str {
        match self {
            Self::Real => "已实装可用",
            Self::Experimental => "实验阶段",
            Self::PreRegisteredStub => "已预留接口 (待实装)",
        }
    }
}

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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NicBindingPolicy {
    pub id: String,
    pub process_pattern: String,
    pub target_nic_id: String,
    pub target_nic_name: String,
    /// Persistent kernel route / WFP / IP_UNICAST_IF strategy so app exit never breaks connection
    pub zero_drop_on_exit: bool,
    pub active_pid_count: u32,
    pub enabled: bool,
}
