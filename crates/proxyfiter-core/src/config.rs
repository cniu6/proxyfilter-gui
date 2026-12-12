use crate::dns::DnsAndLeakConfig;
use crate::model::{EngineMode, NicBindingPolicy, ProxyNode, RoutingRule, RuleAction};
use crate::protection::{AdvancedProtectionConfig, AutostartConfig};
mod validate;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Current configuration schema version for non-breaking forward migrations.
pub const CURRENT_SCHEMA_VERSION: u32 = 3;

/// Local settings and routing profile. Missing version means a legacy profile.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    #[serde(default)]
    pub schema_version: u32,
    pub active_engine: EngineMode,
    pub mixed_listen_addr: String,
    pub tun_name: String,
    pub tun_mtu: u16,
    pub dns_hijack: bool,
    pub dns_and_leak: DnsAndLeakConfig,
    pub advanced_protection: AdvancedProtectionConfig,
    pub autostart: AutostartConfig,
    pub default_action: RuleAction,
    pub proxies: Vec<ProxyNode>,
    pub rules: Vec<RoutingRule>,
    pub nic_bindings: Vec<NicBindingPolicy>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            // Honest default: MixedInbound is the verified real TCP relay today.
            active_engine: EngineMode::MixedInbound,
            mixed_listen_addr: "127.0.0.1:17890".to_string(),
            tun_name: "ProxyFiter-TUN".to_string(),
            tun_mtu: 1500,
            dns_hijack: true,
            dns_and_leak: DnsAndLeakConfig::default(),
            advanced_protection: AdvancedProtectionConfig::default(),
            autostart: AutostartConfig::default(),
            default_action: RuleAction::Direct,
            proxies: Vec::new(),
            rules: Vec::new(),
            nic_bindings: Vec::new(),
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
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UsageLedger {
    pub schema_version: u32,
    pub per_app_up_bytes: HashMap<String, u64>,
    pub per_app_down_bytes: HashMap<String, u64>,
    pub per_proxy_bytes: HashMap<String, u64>,
    pub direct_up_bytes: u64,
    pub direct_down_bytes: u64,
    pub proxy_up_bytes: u64,
    pub proxy_down_bytes: u64,
    pub unclassified_up_bytes: u64,
    pub unclassified_down_bytes: u64,
}

/// Handles low-frequency atomic persistence of config and cumulative usage totals.
/// High-frequency packet counters stay strictly in memory (`TelemetryStore`).
pub struct PersistenceStore {
    config_path: PathBuf,
    ledger_path: PathBuf,
}

impl PersistenceStore {
    pub fn new(base_dir: impl AsRef<Path>) -> Self {
        let dir = base_dir.as_ref();
        Self {
            config_path: dir.join("config.toml"),
            ledger_path: dir.join("usage_ledger.json"),
        }
    }

    pub fn load_or_default(&self) -> Result<AppConfig> {
        if !self.config_path.exists() {
            return Ok(AppConfig::default());
        }
        let text = fs::read_to_string(&self.config_path)?;
        let mut cfg: AppConfig = toml::from_str(&text)?;
        if cfg.migrate_if_needed() {
            let _ = self.save_config(&cfg);
        }
        Ok(cfg)
    }

    pub fn save_config(&self, cfg: &AppConfig) -> Result<()> {
        if let Some(parent) = self.config_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = self.config_path.with_extension("toml.tmp");
        let text = toml::to_string_pretty(cfg)?;
        fs::write(&tmp, text)?;
        fs::rename(&tmp, &self.config_path)?;
        Ok(())
    }

    pub fn save_ledger(&self, ledger: &UsageLedger) -> Result<()> {
        if let Some(parent) = self.ledger_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = self.ledger_path.with_extension("json.tmp");
        let json = serde_json::to_string_pretty(ledger)?;
        fs::write(&tmp, json)?;
        fs::rename(&tmp, &self.ledger_path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_v1_config_migrates_without_breaking() {
        let legacy_v1 = r#"
active_engine = "MixedInbound"
mixed_listen_addr = "127.0.0.1:17890"
"#;
        let mut cfg: AppConfig = toml::from_str(legacy_v1).unwrap();
        assert_eq!(cfg.schema_version, 0);
        assert!(cfg.migrate_if_needed());
        cfg.validate().unwrap();
        assert!(cfg.advanced_protection.block_non_a_aaaa_dns_over_proxy);
        assert!(
            cfg.advanced_protection
                .loop_detection
                .infinite_dns_loop_detection
        );
        cfg.schema_version = 1;
        assert!(cfg.migrate_if_needed());
        assert_eq!(cfg.schema_version, CURRENT_SCHEMA_VERSION);
    }
}
