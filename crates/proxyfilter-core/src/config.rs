use crate::dns::DnsAndLeakConfig;
use crate::model::{EngineMode, NicBindingPolicy, ProxyGroup, ProxyNode, RoutingRule, RuleAction};
use crate::protection::{AdvancedProtectionConfig, AutostartConfig};
mod native;
mod storage;
#[cfg(test)]
mod tests;
mod validate;

pub(crate) use native::{decode_json, decode_toml};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
pub(crate) use storage::atomic_write;
pub use storage::{Language, PersistenceStore, Preferences, MAX_PROFILE_BYTES};

/// Engine a fresh profile starts with. TUN takes over traffic for every app
/// without opening a local port or serving PAC, so a new install never
/// listens on anything. The loopback port and PAC are opt-in alternatives.
pub const DEFAULT_ENGINE: EngineMode = EngineMode::Tun;

/// Current configuration schema version for non-breaking forward migrations.
pub const CURRENT_SCHEMA_VERSION: u32 = 4;

fn default_true() -> bool {
    true
}

fn is_true(v: &bool) -> bool {
    *v
}

/// Local settings and routing profile. Missing version means a legacy profile.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    #[serde(default)]
    pub schema_version: u32,
    pub active_engine: EngineMode,
    /// Explicit operator opt-in. Legacy PAC engine preferences must not open a URL.
    #[serde(default)]
    pub manual_pac_enabled: bool,
    /// Auto-start the local proxy listener when opening the desktop UI.
    /// Defaults to `false` so desktop startup never opens ports unexpectedly.
    #[serde(default)]
    pub auto_start_listener: bool,
    pub mixed_listen_addr: String,
    pub tun_name: String,
    pub tun_mtu: u16,
    pub dns_hijack: bool,
    pub dns_and_leak: DnsAndLeakConfig,
    pub advanced_protection: AdvancedProtectionConfig,
    pub autostart: AutostartConfig,
    pub default_action: RuleAction,
    /// Whether the built-in Default fallback rule is active during evaluation.
    /// Defaults to `true`; can be toggled on/off but never deleted.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub default_rule_enabled: bool,
    /// Evaluation priority of the built-in Default rule relative to user rules.
    /// `None` places it at the bottom after all user rules; `Some(p)` interleaves it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_rule_priority: Option<i32>,
    pub proxies: Vec<ProxyNode>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proxy_groups: Vec<ProxyGroup>,
    pub rules: Vec<RoutingRule>,
    pub nic_bindings: Vec<NicBindingPolicy>,
    /// Reserved forward-compatible metadata/extension entries for future schema additions.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: BTreeMap<String, String>,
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
            manual_pac_enabled: false,
            auto_start_listener: false,
            mixed_listen_addr: "127.0.0.1:17890".to_string(),
            tun_name: "ProxyFilter-TUN".to_string(),
            tun_mtu: 1500,
            dns_hijack: true,
            dns_and_leak: DnsAndLeakConfig::default(),
            advanced_protection: AdvancedProtectionConfig::default(),
            autostart: AutostartConfig::default(),
            default_action: RuleAction::Direct,
            default_rule_enabled: true,
            default_rule_priority: None,
            proxies: Vec::new(),
            proxy_groups: Vec::new(),
            rules: Vec::new(),
            nic_bindings: Vec::new(),
            extensions: BTreeMap::new(),
            active_profile: None,
        }
    }
}

impl AppConfig {
    /// Non-breaking in-place migration from older schema versions to `CURRENT_SCHEMA_VERSION`.
    pub fn migrate_if_needed(&mut self) -> bool {
        if self.schema_version >= CURRENT_SCHEMA_VERSION {
            return false;
        }
        self.schema_version = CURRENT_SCHEMA_VERSION;
        true
    }
}

impl std::fmt::Debug for AppConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.profile_summary())
    }
}

/// Cumulative counters. Legacy ledgers have no split by route and start those fields at zero.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UsageLedger {
    pub schema_version: u32,
    #[serde(deserialize_with = "native::unique_counters")]
    pub per_app_up_bytes: HashMap<String, u64>,
    #[serde(deserialize_with = "native::unique_counters")]
    pub per_app_down_bytes: HashMap<String, u64>,
    #[serde(deserialize_with = "native::unique_counters")]
    pub per_proxy_bytes: HashMap<String, u64>,
    pub direct_up_bytes: u64,
    pub direct_down_bytes: u64,
    pub proxy_up_bytes: u64,
    pub proxy_down_bytes: u64,
    pub unclassified_up_bytes: u64,
    pub unclassified_down_bytes: u64,
}
pub use native::Corrupt;
