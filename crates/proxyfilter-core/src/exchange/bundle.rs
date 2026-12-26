//! One file that carries a whole installation to another computer: the
//! configuration, the language and log preferences, every saved profile and
//! the window's own preferences.
//!
//! Unlike a routing file, a bundle restores listeners and protection settings
//! too, so callers must show [`BundleSummary`] and ask before applying one.
//! Operating system switches (autostart, strict mode, the system proxy) are
//! not in the configuration and therefore never travel.

use crate::config::{decode_toml, AppConfig, Language, Preferences, MAX_PROFILE_BYTES};
use crate::issue::Issue;
use crate::profiles::RoutingProfile;
use crate::{decode_profile_toml, encode_profile_toml, MAX_PROFILES};
use anyhow::{anyhow, ensure, Result};
use serde::{Deserialize, Serialize};

const KIND: &str = "proxyfilter-gui/config-bundle";
const VERSION: u32 = 1;
/// The configuration and a few dozen profiles; far above any real setup.
pub const MAX_BUNDLE_BYTES: usize = 4 * MAX_PROFILE_BYTES;
const MAX_UI_BYTES: usize = 64 * 1024;

/// A saved profile inside a bundle.
#[derive(Debug, Clone)]
pub struct BundleProfile {
    pub profile: RoutingProfile,
    /// The one the exporting computer was using.
    pub active: bool,
}

#[derive(Debug, Clone)]
pub struct ConfigBundle {
    pub config: AppConfig,
    pub preferences: Preferences,
    pub profiles: Vec<BundleProfile>,
    /// The window's preference file, carried as text: the desktop shell owns
    /// its format and ignores what it does not know.
    pub ui_prefs: String,
}

/// What a bundle would change, for the confirmation step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleSummary {
    pub nodes: usize,
    pub groups: usize,
    pub chains: usize,
    pub rules: usize,
    pub profiles: usize,
    pub ports: usize,
    pub listen: String,
    pub auto_start: bool,
    /// Rules, groups and nodes tied to a network adapter of the old computer.
    pub adapter_bound: usize,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    bundle: String,
    version: u32,
    language: Language,
    retention_days: u16,
    #[serde(default)]
    ui_prefs: String,
    config: String,
    #[serde(default)]
    profiles: Vec<StoredProfile>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredProfile {
    #[serde(default)]
    active: bool,
    toml: String,
}

/// Serialize a validated bundle. Proxy passwords are written in clear text.
pub fn encode_bundle(bundle: &ConfigBundle) -> Result<String> {
    let mut config = bundle.config.clone();
    config.validate()?;
    bundle.preferences.validate()?;
    config.active_profile = None;
    let stored = Stored {
        bundle: KIND.to_owned(),
        version: VERSION,
        language: bundle.preferences.language,
        retention_days: bundle.preferences.retention_days,
        ui_prefs: bundle.ui_prefs.clone(),
        config: toml::to_string_pretty(&config).map_err(|_| anyhow!(Issue::TomlExport))?,
        profiles: bundle
            .profiles
            .iter()
            .map(|entry| {
                Ok(StoredProfile {
                    active: entry.active,
                    toml: encode_profile_toml(&entry.profile)?,
                })
            })
            .collect::<Result<_>>()?,
    };
    let text = toml::to_string_pretty(&stored).map_err(|_| anyhow!(Issue::TomlExport))?;
    ensure!(text.len() <= MAX_BUNDLE_BYTES, Issue::ProfileSize);
    Ok(text)
}

/// Parse and validate an untrusted bundle. Nothing is written.
pub fn decode_bundle(raw: &str) -> Result<ConfigBundle> {
    ensure!(raw.len() <= MAX_BUNDLE_BYTES, Issue::ProfileSize);
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    // Say "newer version" before strict decoding rejects fields it added.
    let root: toml::Table = toml::from_str(raw).map_err(|_| anyhow!(Issue::InvalidFields))?;
    ensure!(
        root.get("bundle").and_then(|v| v.as_str()) == Some(KIND),
        Issue::InvalidFields
    );
    let version = root
        .get("version")
        .and_then(|v| v.as_integer())
        .ok_or_else(|| anyhow!(Issue::InvalidVersion))?;
    ensure!(version >= 1, Issue::InvalidVersion);
    ensure!(version <= i64::from(VERSION), Issue::FutureVersion);
    let stored: Stored = toml::from_str(raw).map_err(|_| anyhow!(Issue::InvalidFields))?;
    ensure!(stored.ui_prefs.len() <= MAX_UI_BYTES, Issue::ProfileSize);
    ensure!(stored.profiles.len() <= MAX_PROFILES, Issue::InvalidFields);
    ensure!(stored.config.len() <= MAX_PROFILE_BYTES, Issue::ProfileSize);

    let preferences = Preferences {
        language: stored.language,
        retention_days: stored.retention_days,
    };
    preferences.validate()?;
    let mut config = decode_toml(&stored.config)?;
    config.active_profile = None;
    for node in &mut config.proxies {
        node.latency_ms = None;
        node.healthy = false;
    }
    for chain in &mut config.proxy_chains {
        chain.latency_ms = None;
        chain.healthy = false;
    }
    config.validate()?;
    let mut active_seen = false;
    let profiles = stored
        .profiles
        .into_iter()
        .map(|entry| {
            let profile = decode_profile_toml(&entry.toml)?;
            profile.validate()?;
            let active = entry.active && !active_seen;
            active_seen |= active;
            Ok(BundleProfile { profile, active })
        })
        .collect::<Result<_>>()?;
    Ok(ConfigBundle {
        config,
        preferences,
        profiles,
        ui_prefs: stored.ui_prefs,
    })
}

pub fn summarize_bundle(bundle: &ConfigBundle) -> BundleSummary {
    let cfg = &bundle.config;
    let rule_adapter_bound = |rule: &crate::RoutingRule| {
        matches!(rule.action, crate::RuleAction::DirectNic(_))
            || rule.via_nic.is_some()
            || matches!(rule.udp_action, Some(crate::RuleAction::DirectNic(_)))
            || matches!(rule.udp_egress, Some(crate::model::UdpEgress::Nic(_)))
    };
    let adapter_bound = cfg.rules.iter().filter(|r| rule_adapter_bound(r)).count()
        + usize::from(matches!(
            cfg.default_action,
            crate::RuleAction::DirectNic(_)
        ))
        + cfg
            .proxies
            .iter()
            .filter(|node| node.bind_nic_id.is_some())
            .count()
        + cfg
            .proxy_groups
            .iter()
            .filter(|group| group.bind_nic_id.is_some())
            .count();
    BundleSummary {
        nodes: cfg.proxies.len(),
        groups: cfg.proxy_groups.len(),
        chains: cfg.proxy_chains.len(),
        rules: cfg.rules.len(),
        profiles: bundle.profiles.len(),
        ports: cfg.proxy_ports.len(),
        listen: cfg.mixed_listen_addr.clone(),
        auto_start: cfg.auto_start_listener,
        adapter_bound,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ConfigBundle {
        let config = AppConfig {
            auto_start_listener: true,
            mixed_listen_addr: "127.0.0.1:9100".to_owned(),
            ..AppConfig::default()
        };
        let profile = config.routing_profile("Office");
        ConfigBundle {
            config,
            preferences: Preferences {
                language: Language::Zh,
                retention_days: 7,
            },
            profiles: vec![BundleProfile {
                profile,
                active: true,
            }],
            ui_prefs: "theme = \"dark\"\n".to_owned(),
        }
    }

    #[test]
    fn a_bundle_comes_back_as_it_was_written() {
        let bundle = sample();
        let back = decode_bundle(&encode_bundle(&bundle).unwrap()).unwrap();
        assert_eq!(back.config.mixed_listen_addr, "127.0.0.1:9100");
        assert!(back.config.auto_start_listener);
        assert_eq!(back.preferences, bundle.preferences);
        assert_eq!(back.profiles.len(), 1);
        assert_eq!(back.profiles[0].profile.name, "Office");
        assert!(back.profiles[0].active);
        assert_eq!(back.ui_prefs, bundle.ui_prefs);
        let summary = summarize_bundle(&back);
        assert_eq!(summary.listen, "127.0.0.1:9100");
        assert_eq!(summary.profiles, 1);
    }

    #[test]
    fn global_and_node_dns_move_with_the_bundle() {
        let mut bundle = sample();
        let server = &mut bundle.config.dns_and_leak.server;
        server.app_lookups = true;
        server.doh = true;
        server.doh_only = true;
        server.doh_urls = vec!["https://9.9.9.9/dns-query".to_owned()];
        let node: crate::ProxyNode = toml::from_str(
            "id = \"a\"\nname = \"a\"\nprotocol = \"Socks5\"\nhost = \"10.0.0.1\"\n\
             port = 1080\nsupports_udp = false\ndns = [\"8.8.8.8\"]\n",
        )
        .unwrap();
        bundle.config.proxies.push(node);
        let back = decode_bundle(&encode_bundle(&bundle).unwrap()).unwrap();
        assert_eq!(
            back.config.dns_and_leak.server,
            bundle.config.dns_and_leak.server
        );
        assert_eq!(back.config.proxies[0].dns, ["8.8.8.8"]);
    }

    #[test]
    fn other_files_and_newer_bundles_are_refused() {
        assert!(decode_bundle("").is_err());
        assert!(decode_bundle("rules = []\n").is_err());
        let text = encode_bundle(&sample()).unwrap();
        let newer = text.replace("version = 1\n", "version = 2\nfuture = true\n");
        let error = decode_bundle(&newer).unwrap_err();
        assert!(error
            .chain()
            .any(|cause| matches!(cause.downcast_ref::<Issue>(), Some(Issue::FutureVersion))));
        let unknown = text.replace("version = 1\n", "version = 1\nsurprise = 1\n");
        assert!(decode_bundle(&unknown).is_err());
    }

    #[test]
    fn bundle_summary_counts_all_adapter_bindings_and_rejects_invalid_version_numbers() {
        let mut bundle = sample();
        let node = crate::ProxyNode {
            id: "n1".into(),
            name: "n1".into(),
            protocol: crate::ProxyProtocol::Socks5,
            host: "198.51.100.1".into(),
            port: 1080,
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            supports_udp: true,
            bind_nic_id: None,
            dns: Vec::new(),
            tags: Vec::new(),
            latency_ms: None,
            healthy: false,
        };
        bundle.config.proxies.push(node);
        bundle.config.rules.push(crate::RoutingRule {
            id: "r-via".into(),
            name: "r-via".into(),
            action: crate::RuleAction::Proxy("n1".into()),
            via_nic: Some("eth0".into()),
            ..Default::default()
        });
        bundle.config.rules.push(crate::RoutingRule {
            id: "r-udp-direct".into(),
            name: "r-udp-direct".into(),
            action: crate::RuleAction::Direct,
            udp_action: Some(crate::RuleAction::DirectNic("eth1".into())),
            ..Default::default()
        });
        bundle.config.rules.push(crate::RoutingRule {
            id: "r-udp-egress".into(),
            name: "r-udp-egress".into(),
            action: crate::RuleAction::Direct,
            udp_action: Some(crate::RuleAction::Proxy("n1".into())),
            udp_egress: Some(crate::model::UdpEgress::Nic("eth2".into())),
            ..Default::default()
        });
        bundle.config.default_action = crate::RuleAction::DirectNic("eth3".into());
        assert_eq!(summarize_bundle(&bundle).adapter_bound, 4);

        let valid = encode_bundle(&sample()).unwrap();
        let zero_ver = valid.replace("version = 1\n", "version = 0\n");
        let zero_err = decode_bundle(&zero_ver).unwrap_err();
        assert_eq!(
            zero_err.downcast_ref::<Issue>(),
            Some(&Issue::InvalidVersion)
        );

        let missing_ver = valid.replace("version = 1\n", "");
        let missing_err = decode_bundle(&missing_ver).unwrap_err();
        assert_eq!(
            missing_err.downcast_ref::<Issue>(),
            Some(&Issue::InvalidVersion)
        );
    }
}
