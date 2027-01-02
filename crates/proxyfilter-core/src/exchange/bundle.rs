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
    /// Enabled local port-forwarding rules.
    pub port_forwards: usize,
    /// Enabled port-forwarding rules that listen beyond loopback.
    pub non_loopback_forwards: usize,
    pub listen: String,
    pub auto_start: bool,
    /// Rules, groups and nodes tied to a network adapter of the old computer.
    pub adapter_bound: usize,
    /// Selected primary traffic engine.
    pub active_engine: crate::model::EngineMode,
    /// Whether TUN IPv6 capture is enabled.
    pub tun_ipv6: bool,
    /// Whether the main listen address parses as a non-loopback IP.
    pub non_loopback_listen: bool,
    /// Independent proxy ports that bind at least one non-loopback address.
    pub non_loopback_ports: usize,
    /// Whether the main listener requires authentication.
    pub mixed_auth: bool,
    /// Independent proxy ports that require authentication.
    pub auth_ports: usize,
    /// Whether the built-in DNS/FakeIP server is enabled.
    pub dns_enabled: bool,
    /// Whether the app's own lookups use the configured DNS servers.
    pub dns_app_lookups: bool,
    /// Whether DNS-over-HTTPS is enabled.
    pub dns_doh: bool,
    /// Whether plain DNS fallback is disabled (forced DoH).
    pub dns_doh_only: bool,
    /// Whether plain DNS upstreams or DoH URLs differ from the defaults.
    pub dns_custom_upstreams: bool,
    /// HTTPS proxy nodes that skip TLS certificate verification.
    pub tls_skip_verify_nodes: usize,
    /// Whether connection or DNS loop detection is turned off.
    pub loop_detection_disabled: bool,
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
    ensure!(bundle.ui_prefs.len() <= MAX_UI_BYTES, Issue::ProfileSize);
    ensure!(bundle.profiles.len() <= MAX_PROFILES, Issue::InvalidFields);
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
    ensure!(stored.config.len() <= MAX_PROFILE_BYTES, Issue::ProfileSize);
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
    drop(root);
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
            .count()
        + cfg
            .proxy_ports
            .iter()
            .filter(|port| {
                port.listen_nic_id.is_some()
                    || port.outbound_nic_id.is_some()
                    || port.more_listen.iter().any(|m| m.nic_id.is_some())
            })
            .count()
        + cfg
            .port_forwards
            .iter()
            .filter(|fwd| fwd.listen_nic_id.is_some() || fwd.outbound_nic_id.is_some())
            .count();
    let non_loopback_listen = cfg
        .mixed_listen_addr
        .trim()
        .parse::<std::net::SocketAddr>()
        .is_ok_and(|addr| !addr.ip().is_loopback());
    let non_loopback_ports = cfg
        .proxy_ports
        .iter()
        .filter(|port| {
            port.addresses().iter().any(|addr| !addr.ip().is_loopback())
                || port.more_listen.iter().any(|m| !m.addr.is_loopback())
        })
        .count();
    let port_forwards = cfg.port_forwards.iter().filter(|fwd| fwd.enabled).count();
    let non_loopback_forwards = cfg
        .port_forwards
        .iter()
        .filter(|fwd| fwd.enabled && fwd.reaches_network())
        .count();
    let auth_ports = cfg
        .proxy_ports
        .iter()
        .filter(|port| port.auth.is_some())
        .count();
    let default_dns = crate::dns::DnsServerConfig::default();
    let dns = &cfg.dns_and_leak.server;
    let dns_custom_upstreams =
        dns.upstreams != default_dns.upstreams || dns.doh_urls != default_dns.doh_urls;
    let tls_skip_verify_nodes = cfg
        .proxies
        .iter()
        .filter(|node| node.tls_skip_verify)
        .count();
    let loops = &cfg.advanced_protection.loop_detection;
    let loop_detection_disabled =
        !loops.infinite_connection_loop_detection || !loops.infinite_dns_loop_detection;
    BundleSummary {
        nodes: cfg.proxies.len(),
        groups: cfg.proxy_groups.len(),
        chains: cfg.proxy_chains.len(),
        rules: cfg.rules.len(),
        profiles: bundle.profiles.len(),
        ports: cfg.proxy_ports.len(),
        port_forwards,
        non_loopback_forwards,
        listen: cfg.mixed_listen_addr.clone(),
        auto_start: cfg.auto_start_listener,
        adapter_bound,
        active_engine: cfg.active_engine,
        tun_ipv6: cfg.tun_ipv6,
        non_loopback_listen,
        non_loopback_ports,
        mixed_auth: cfg.mixed_auth.is_some(),
        auth_ports,
        dns_enabled: dns.enabled,
        dns_app_lookups: dns.app_lookups,
        dns_doh: dns.doh,
        dns_doh_only: dns.doh_only,
        dns_custom_upstreams,
        tls_skip_verify_nodes,
        loop_detection_disabled,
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
    fn summary_captures_security_critical_settings() {
        let defaults = summarize_bundle(&sample());
        assert_eq!(defaults.active_engine, crate::EngineMode::Tun);
        assert!(!defaults.tun_ipv6);
        assert!(!defaults.non_loopback_listen);
        assert_eq!(defaults.non_loopback_ports, 0);
        assert!(!defaults.mixed_auth);
        assert_eq!(defaults.auth_ports, 0);
        assert!(!defaults.dns_enabled);
        assert!(!defaults.dns_app_lookups);
        assert!(!defaults.dns_doh);
        assert!(!defaults.dns_doh_only);
        assert!(!defaults.dns_custom_upstreams);
        assert_eq!(defaults.tls_skip_verify_nodes, 0);
        assert!(!defaults.loop_detection_disabled);

        let mut bundle = sample();
        bundle.config.active_engine = crate::EngineMode::MixedInbound;
        bundle.config.tun_ipv6 = true;
        bundle.config.mixed_auth = Some(crate::PortAuth {
            username: "admin".into(),
            password: "secret".into(),
        });
        bundle.config.proxy_ports.push(crate::ProxyPort {
            id: "lan".into(),
            name: "LAN".into(),
            enabled: true,
            listen_addr: "192.168.1.10:18080".into(),
            listen_nic_id: Some("eth0".into()),
            allowed_clients: vec!["192.168.1.0/24".into()],
            auth: Some(crate::PortAuth {
                username: "lan".into(),
                password: "pw".into(),
            }),
            ..crate::ProxyPort::default()
        });
        bundle.config.proxy_ports.push(crate::ProxyPort {
            id: "local".into(),
            name: "Local".into(),
            enabled: false,
            listen_addr: "127.0.0.1:18081".into(),
            ..crate::ProxyPort::default()
        });
        bundle.config.dns_and_leak.server.enabled = true;
        bundle.config.dns_and_leak.server.app_lookups = true;
        bundle.config.dns_and_leak.server.doh = true;
        bundle.config.dns_and_leak.server.doh_only = true;
        bundle.config.dns_and_leak.server.upstreams = vec!["9.9.9.9".into()];
        bundle.config.proxies.push(
            toml::from_str(
                "id = \"tls\"\nname = \"tls\"\nprotocol = \"Https\"\nhost = \"10.0.0.2\"\n\
                 port = 443\nsupports_udp = false\ntls_skip_verify = true\n",
            )
            .unwrap(),
        );
        bundle
            .config
            .advanced_protection
            .loop_detection
            .infinite_dns_loop_detection = false;

        let summary = summarize_bundle(&bundle);
        assert_eq!(summary.active_engine, crate::EngineMode::MixedInbound);
        assert!(summary.tun_ipv6);
        assert!(!summary.non_loopback_listen);
        assert_eq!(summary.non_loopback_ports, 1);
        assert!(summary.mixed_auth);
        assert_eq!(summary.auth_ports, 1);
        assert_eq!(summary.ports, 2);
        assert!(summary.dns_enabled);
        assert!(summary.dns_app_lookups);
        assert!(summary.dns_doh);
        assert!(summary.dns_doh_only);
        assert!(summary.dns_custom_upstreams);
        assert_eq!(summary.tls_skip_verify_nodes, 1);
        assert!(summary.loop_detection_disabled);
    }

    #[test]
    fn bundle_summary_counts_all_adapter_bindings_and_rejects_invalid_version_numbers() {
        let mut bundle = sample();
        let node = crate::ProxyNode {
            ipsec_psk: None,
            id: "n1".into(),
            name: "n1".into(),
            protocol: crate::ProxyProtocol::Socks5,
            host: "198.51.100.1".into(),
            port: 1080,
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            tls_fragment: false,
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
