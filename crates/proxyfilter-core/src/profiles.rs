//! Saved routing snapshots under `<data_dir>/profiles/<id>.toml`.
//!
//! A profile carries only the routing subset of a configuration: proxy nodes,
//! ordered rules and the default action. Local settings (listener address,
//! engine, protection, PAC, ... ) never travel with it. Files are written
//! atomically with a single-generation `.bak`, and every decode path rejects
//! unknown fields and newer versions rather than guessing.

mod library;
#[cfg(test)]
mod tests;

pub use library::ProfileLibrary;

use crate::config::AppConfig;
use crate::model::{ProxyGroup, ProxyNode, RoutingRule, RuleAction};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Maximum number of profile files kept under `profiles/`.
pub const MAX_PROFILES: usize = 64;
/// Display-name limit measured in characters after trimming.
pub const MAX_PROFILE_NAME_CHARS: usize = 48;

/// Current saved profile schema version (backward-compatible with v1).
pub const CURRENT_PROFILE_VERSION: u32 = 2;
const PROFILE_VERSION: u32 = CURRENT_PROFILE_VERSION;

fn default_true() -> bool {
    true
}

fn is_true(v: &bool) -> bool {
    *v
}

pub use library::{decode_profile_toml, encode_profile_toml, toml_error_location};
/// A saved routing snapshot: nodes, proxy groups, ordered rules and default action.
///
/// `profile_version` is checked on decode so a file written by a newer build is
/// refused instead of silently losing fields.
#[derive(Clone, Serialize, Deserialize)]
pub struct RoutingProfile {
    /// Snapshot format version; currently v2 (reads v1 seamlessly).
    pub profile_version: u32,
    /// Display name shown in profile pickers; unique per library, case-insensitive.
    pub name: String,
    /// Optional human description for this routing profile.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Optional profile tags for grouping and future organization features.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Proxy nodes referenced by rules, proxy groups and actions.
    pub proxies: Vec<ProxyNode>,
    /// Logical proxy groups referenced like first-class nodes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proxy_groups: Vec<ProxyGroup>,
    /// Ordered rules; storage order and priority order are kept aligned.
    pub rules: Vec<RoutingRule>,
    /// Fallback action when no rule matches.
    pub default_action: RuleAction,
    /// Whether the built-in Default fallback rule is enabled.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub default_rule_enabled: bool,
    /// Optional explicit evaluation priority for the built-in Default rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_rule_priority: Option<i32>,
    /// Reserved forward-compatible metadata entries for additive profile upgrades.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: BTreeMap<String, String>,
}

/// Counts-only view of a profile for list UIs; never includes node data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileSummary {
    /// Number of proxy nodes in the snapshot.
    pub nodes: usize,
    /// Number of proxy groups in the snapshot.
    pub groups: usize,
    /// Number of routing rules in the snapshot.
    pub rules: usize,
    /// Number of rules that are currently enabled.
    pub enabled_rules: usize,
    /// Neutral action label that carries no node or adapter identifiers.
    pub default_action: String,
}

/// Directory entry describing one profile file, including unreadable ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileInfo {
    /// File stem used as the profile ID.
    pub id: String,
    /// Display name when the file decoded; empty otherwise.
    pub name: String,
    /// Counts and neutral labels when the file decoded; `None` on error.
    pub summary: Option<ProfileSummary>,
    /// File modification time in milliseconds since the Unix epoch.
    pub modified_ms: Option<u64>,
    /// Decode or validation failure; corrupt profiles stay listed and deletable.
    pub error: Option<String>,
}

impl RoutingProfile {
    /// Enforce name rules plus the same node/rule/default-action validation a
    /// live `AppConfig` goes through, so stored snapshots are always loadable.
    pub fn validate(&self) -> Result<()> {
        ensure!(
            valid_profile_name(&self.name),
            "档案名称需为 1 至 {MAX_PROFILE_NAME_CHARS} 个字符且不含控制字符"
        );
        ensure!(
            self.profile_version <= PROFILE_VERSION,
            "文件来自更新版本，无法降级或覆盖"
        );
        AppConfig::default().with_routing(self).validate()
    }

    /// Build the counts-only summary shown by pickers.
    pub fn summary(&self) -> ProfileSummary {
        ProfileSummary {
            nodes: self.proxies.len(),
            groups: self.proxy_groups.len(),
            rules: self.rules.len(),
            enabled_rules: self.rules.iter().filter(|rule| rule.enabled).count(),
            default_action: neutral_label(&self.default_action),
        }
    }
}

impl std::fmt::Debug for RoutingProfile {
    /// Avoid leaking node endpoints into logs; counts are enough to identify it.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RoutingProfile")
            .field("profile_version", &self.profile_version)
            .field("name", &self.name)
            .field("proxies", &self.proxies.len())
            .field("proxy_groups", &self.proxy_groups.len())
            .field("rules", &self.rules.len())
            .field("default_action", &neutral_label(&self.default_action))
            .finish()
    }
}

/// Profile IDs double as file stems, so they stay inside a strict lowercase
/// alphabet that cannot express separators, drive letters or device names.
pub(crate) fn valid_profile_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if !(1..=40).contains(&bytes.len()) {
        return false;
    }
    let first = bytes[0];
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
    {
        return false;
    }
    // Windows device names are unreachable through this alphabet's shape, but
    // keep the guard explicit so the file mapping stays safe on any OS.
    const RESERVED: &[&str] = &[
        "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
        "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
    ];
    !RESERVED.contains(&id)
}

pub(crate) fn valid_profile_name(name: &str) -> bool {
    let trimmed = name.trim();
    (1..=MAX_PROFILE_NAME_CHARS).contains(&trimmed.chars().count())
        && !name.chars().any(char::is_control)
}

/// Action label safe for pickers: kind only, never node IDs or adapter names.
fn neutral_label(action: &RuleAction) -> String {
    match action {
        RuleAction::Proxy(_) => "代理节点".to_string(),
        RuleAction::Direct => "直连".to_string(),
        RuleAction::DirectNic(_) => "指定网卡直连".to_string(),
        RuleAction::Block => "阻断".to_string(),
        RuleAction::AdaptiveGroup { .. } => "自适应优选".to_string(),
    }
}

impl AppConfig {
    /// Copy only the routing subset into a saveable snapshot.
    pub fn routing_profile(&self, name: &str) -> RoutingProfile {
        RoutingProfile {
            profile_version: PROFILE_VERSION,
            name: name.to_string(),
            description: String::new(),
            tags: Vec::new(),
            proxies: self.proxies.clone(),
            proxy_groups: self.proxy_groups.clone(),
            rules: self.rules.clone(),
            default_action: self.default_action.clone(),
            default_rule_enabled: self.default_rule_enabled,
            default_rule_priority: self.default_rule_priority,
            extensions: self.extensions.clone(),
        }
    }

    /// Replace only the routing subset; every local setting stays untouched.
    /// Transient probe observations are reset and re-learned after publish.
    pub fn with_routing(&self, profile: &RoutingProfile) -> AppConfig {
        let mut cfg = self.clone();
        cfg.proxies = profile.proxies.clone();
        cfg.proxy_groups = profile.proxy_groups.clone();
        cfg.rules = profile.rules.clone();
        cfg.default_action = profile.default_action.clone();
        cfg.default_rule_enabled = profile.default_rule_enabled;
        cfg.default_rule_priority = profile.default_rule_priority;
        cfg.extensions = profile.extensions.clone();
        for node in &mut cfg.proxies {
            node.latency_ms = None;
            node.healthy = false;
        }
        for rule in &mut cfg.rules {
            rule.hit_count = 0;
        }
        cfg
    }
}
