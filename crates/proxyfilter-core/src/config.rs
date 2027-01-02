use crate::chain::ProxyChain;
use crate::dns::DnsAndLeakConfig;
use crate::model::{EngineMode, ProxyGroup, ProxyNode, RoutingRule, RuleAction};
use crate::protection::AdvancedProtectionConfig;
mod crypto;
#[cfg(test)]
mod crypto_tests;
mod encryption;
mod forwards;
mod listeners;
mod native;
mod ports;
mod stack;
pub use crypto::{
    decrypt_bytes, encrypt_bytes, is_encrypted_bytes, unlock_from_bytes, validate_passphrase,
    Argon2Params, CryptoError, DocKind, SessionKey, SessionKeyHandle, ENVELOPE_MAGIC,
    MAX_ENCRYPTED_BYTES, MAX_PASSPHRASE_BYTES,
};
pub use forwards::{PortForward, PortForwardProtocol, MAX_PORT_FORWARDS};
pub use listeners::PortProtocol;
pub use ports::{PortListen, ProxyPort, MAX_PORT_LISTENS, MAX_PROXY_PORTS};
pub use stack::{PortAuth, DEFAULT_PORT, PORT_RANGE};
mod storage;
#[cfg(test)]
mod tests;
mod validate;

pub(crate) use native::{decode_json, decode_toml};
use serde::{Deserialize, Serialize};
pub use storage::atomic_write;
pub(crate) use storage::open_regular_file;
pub use storage::{
    create_folder, give_to_folder_owner, Language, PersistenceStore, Preferences, MAX_PROFILE_BYTES,
};
pub(crate) use validate::valid_proxy_host;

/// Engine a fresh profile starts with. TUN takes over traffic for every app
/// without opening a local port, so a new install never listens on anything.
/// The loopback port (with optional Clash-style OS system proxy) is opt-in.
pub const DEFAULT_ENGINE: EngineMode = EngineMode::Tun;

/// Current configuration schema version.
pub const CURRENT_SCHEMA_VERSION: u32 = 8;

fn default_true() -> bool {
    true
}

fn is_true(v: &bool) -> bool {
    *v
}

// A missing version is a legacy file, even when the application default has advanced.
fn unversioned_schema() -> u32 {
    1
}

/// Local settings and routing profile.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    #[serde(default = "unversioned_schema")]
    pub schema_version: u32,
    pub active_engine: EngineMode,
    /// Auto-start the active engine and local listener when opening the desktop UI.
    /// Defaults to `true`; saving `false` keeps it off across restarts.
    #[serde(default = "default_true")]
    pub auto_start_listener: bool,
    /// Automatically trigger the OS elevation prompt when launching with a mode
    /// that requires administrator/root rights. Defaults to `true`; saving `false`
    /// disables automatic prompts while keeping manual elevation available.
    #[serde(default = "default_true")]
    pub auto_elevate: bool,
    pub mixed_listen_addr: String,
    /// Password of the main Mixed port. None leaves it open to this machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mixed_auth: Option<PortAuth>,
    /// Client protocols the main port accepts.
    #[serde(skip_serializing_if = "PortProtocol::is_mixed")]
    pub mixed_protocol: PortProtocol,
    /// Engines that run next to `active_engine`; see [`AppConfig::companions`].
    pub stacked_engines: Vec<EngineMode>,
    /// Independent, machine-local HTTP/SOCKS listeners, opt-in per entry.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proxy_ports: Vec<ProxyPort>,
    /// Local TCP/UDP port-forwarding rules, opt-in per entry.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub port_forwards: Vec<PortForward>,
    /// Explicit permission for the TUN engine to take over IPv6 routes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tun_ipv6: bool,
    /// Retired with the NIC-pinning mode. Read so older files still load,
    /// never written back.
    #[doc(hidden)]
    #[serde(default, rename = "independent_nic_path", skip_serializing)]
    pub retired_independent_nic_path: bool,
    pub tun_name: String,
    pub tun_mtu: u16,
    pub dns_and_leak: DnsAndLeakConfig,
    pub advanced_protection: AdvancedProtectionConfig,
    pub default_action: RuleAction,
    /// Whether the built-in Default fallback rule is active during evaluation.
    /// Defaults to `true`; can be toggled on/off but never deleted.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub default_rule_enabled: bool,
    /// Evaluation priority of the built-in Default rule relative to user rules.
    /// `None` places it at the bottom after all user rules; `Some(p)` interleaves it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_rule_priority: Option<i32>,
    /// Address nodes and chains are timed against. None means
    /// [`crate::DEFAULT_LATENCY_TEST_URL`]; an empty string turns the request
    /// off and only the node's TCP port is checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_test_url: Option<String>,
    pub proxies: Vec<ProxyNode>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proxy_groups: Vec<ProxyGroup>,
    /// Multi-hop upstreams. Omitted when empty so older builds still load
    /// profiles that do not use chains.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proxy_chains: Vec<ProxyChain>,
    pub rules: Vec<RoutingRule>,
    /// Subscribed rule lists that rules name as `list:name`. Machine settings,
    /// kept when the profile changes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rule_lists: Vec<crate::rulesets::RuleList>,
    /// Saved profile this configuration belongs to, if any. Local machine
    /// state: it is stripped from shared exports and never travels with them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_profile: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            active_engine: DEFAULT_ENGINE,
            auto_start_listener: true,
            auto_elevate: true,
            mixed_listen_addr: format!("127.0.0.1:{DEFAULT_PORT}"),
            mixed_auth: None,
            mixed_protocol: PortProtocol::Mixed,
            stacked_engines: stack::default_stack(),
            tun_name: "ProxyFilter-TUN".to_string(),
            tun_mtu: 9000,
            tun_ipv6: false,
            retired_independent_nic_path: false,
            proxy_ports: Vec::new(),
            port_forwards: Vec::new(),
            dns_and_leak: DnsAndLeakConfig::default(),
            advanced_protection: AdvancedProtectionConfig::default(),
            default_action: RuleAction::Direct,
            default_rule_enabled: true,
            default_rule_priority: None,
            latency_test_url: None,
            proxies: Vec::new(),
            proxy_groups: Vec::new(),
            proxy_chains: Vec::new(),
            rules: Vec::new(),
            rule_lists: Vec::new(),
            active_profile: None,
        }
    }
}

impl AppConfig {
    /// The request used to time nodes, or None when only TCP ports are checked.
    pub fn latency_target(&self) -> Option<crate::LatencyTarget> {
        crate::LatencyTarget::parse(
            self.latency_test_url
                .as_deref()
                .unwrap_or(crate::DEFAULT_LATENCY_TEST_URL),
        )
    }
}

impl std::fmt::Debug for AppConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.profile_summary())
    }
}

pub use native::Corrupt;
