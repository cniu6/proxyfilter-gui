//! Full native profiles and deliberately limited, explicit routing conversions.
mod clash;
mod identity;
mod ppx;
#[cfg(test)]
mod tests;

use crate::config::{atomic_write, decode_json, decode_toml, AppConfig, MAX_PROFILE_BYTES};
use crate::issue::Issue;
use crate::model::{ProxyNode, ProxyProtocol, RoutingRule, RuleAction, TransportProtocol};
use crate::profiles::RoutingProfile;
use anyhow::{anyhow, ensure, Result};
use ipnet::IpNet;
use std::cmp::Reverse;
use std::path::{Path, PathBuf};

/// External formats transfer nodes, ordered rules and the default action only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Toml,
    Json,
    ProxifierPpx,
    ClashYaml,
}

impl ExportFormat {
    /// Display name including the scope of non-native formats.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Toml => "ProxyFilter 原生 (.toml)",
            Self::Json => "结构化配置 (.json)",
            Self::ProxifierPpx => "Proxifier 路由子集 (.ppx)",
            Self::ClashYaml => "Clash / Mihomo 路由子集 (.yaml)",
        }
    }

    /// Conventional extension, excluding the leading dot.
    pub fn extension(&self) -> &'static str {
        match self {
            Self::Toml => "toml",
            Self::Json => "json",
            Self::ProxifierPpx => "ppx",
            Self::ClashYaml => "yaml",
        }
    }

    /// Fixed basename, never derived from untrusted profile contents.
    pub fn default_filename(&self) -> &'static str {
        match self {
            Self::Toml => "proxyfilter-profile.toml",
            Self::Json => "proxyfilter-profile.json",
            Self::ProxifierPpx => "proxyfilter-export.ppx",
            Self::ClashYaml => "proxyfilter-clash-rules.yaml",
        }
    }
}

/// Generate a validated profile suitable for preview, clipboard or file export.
///
/// `active_profile` is local machine state and never travels with shared
/// files, so it is cleared before serializing in every format.
pub fn export_config_string(cfg: &AppConfig, format: ExportFormat) -> Result<String> {
    let mut local = cfg.clone();
    local.active_profile = None;
    local.validate()?;
    let text = match format {
        ExportFormat::Toml => {
            toml::to_string_pretty(&local).map_err(|_| anyhow!(Issue::TomlExport))?
        }
        ExportFormat::Json => {
            serde_json::to_string_pretty(&local).map_err(|_| anyhow!(Issue::JsonExport))?
        }
        ExportFormat::ProxifierPpx => ppx::render(&local, ordered(&local)?)?,
        ExportFormat::ClashYaml => clash::render(&local, ordered(&local)?)?,
    };
    ensure!(text.len() <= MAX_PROFILE_BYTES, Issue::ProfileSize);
    Ok(text)
}

/// Validate before creating any directories or replacing an existing export.
pub fn export_config_to_dir(
    cfg: &AppConfig,
    export_dir: impl AsRef<Path>,
    format: ExportFormat,
) -> Result<PathBuf> {
    let path = export_dir.as_ref().join(format.default_filename());
    let content = export_config_string(cfg, format)?;
    atomic_write(&path, content.as_bytes())?;
    Ok(path)
}

/// Parse an untrusted profile without writing a file or changing the live policy.
pub fn import_config_from_str(raw: &str, format: ExportFormat) -> Result<AppConfig> {
    import_routing_into(&AppConfig::default(), raw, format)
}

/// Native profiles replace the whole configuration. External routing subsets keep
/// local listener, protection, engine, autostart and interface preferences intact.
pub fn import_routing_into(base: &AppConfig, raw: &str, format: ExportFormat) -> Result<AppConfig> {
    ensure!(raw.len() <= MAX_PROFILE_BYTES, Issue::ProfileSize);
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let mut result = match format {
        ExportFormat::Toml => {
            let mut cfg = decode_toml(raw)?;
            // Imported content belongs to no local profile.
            cfg.active_profile = None;
            return Ok(cfg);
        }
        ExportFormat::Json => {
            let mut cfg = decode_json(raw)?;
            cfg.active_profile = None;
            return Ok(cfg);
        }
        _ => base.clone(),
    };
    result.proxies.clear();
    result.proxy_groups.clear();
    result.rules.clear();
    result.default_action = if format == ExportFormat::ProxifierPpx {
        ppx::parse(raw, &mut result)?
    } else {
        clash::parse(raw, &mut result)?
    };
    identity::reconcile(&base.proxies, &mut result)?;
    result.active_profile = None;
    result.validate()?;
    Ok(result)
}

/// What a profile import discarded, so the UI can warn before applying it.
#[derive(Debug)]
pub struct ProfileImport {
    /// Routing snapshot decoded from the input.
    pub profile: RoutingProfile,
    /// Native files carry a full local-settings section that is dropped here.
    pub dropped_local_settings: bool,
}

/// Export one saved routing snapshot. Native formats emit a complete config
/// view containing only the profile's routing items plus default local
/// settings; foreign formats emit their usual routing subset.
pub fn export_profile_string(profile: &RoutingProfile, format: ExportFormat) -> Result<String> {
    export_config_string(&AppConfig::default().with_routing(profile), format)
}

/// Decode an untrusted profile file/string into a routing snapshot. Native
/// formats keep only the routing subset; listener, protection and other local
/// settings in the file are discarded rather than applied.
pub fn import_profile_from_str(
    raw: &str,
    format: ExportFormat,
    name: &str,
) -> Result<ProfileImport> {
    let cfg = import_routing_into(&AppConfig::default(), raw, format)?;
    let native = matches!(format, ExportFormat::Toml | ExportFormat::Json);
    Ok(ProfileImport {
        profile: cfg.routing_profile(name),
        dropped_local_settings: native,
    })
}

fn ordered(cfg: &AppConfig) -> Result<Vec<&RoutingRule>> {
    ensure!(
        !cfg.nic_bindings.iter().any(|p| p.enabled)
            && cfg.proxies.iter().all(|n| n.bind_nic_id.is_none()),
        Issue::InterfaceExport
    );
    // Foreign formats only carry strict CIDRs, plain domains and Direct/Block/Proxy
    // actions to concrete nodes; proxy groups and richer fields stay native TOML/JSON.
    ensure!(
        cfg.proxy_groups.is_empty()
            && cfg.rules.iter().all(|r| {
                r.via_nic.is_none()
                    && r.udp_action.is_none()
                    && !r.match_any_host
                    && r.cidrs.iter().all(|c| c.trim().parse::<IpNet>().is_ok())
            }),
        Issue::ExtendedExport
    );
    let mut rules: Vec<_> = cfg.rules.iter().collect();
    // Stable sort matches the engine, including ties. Foreign formats are first-match.
    rules.sort_by_key(|r| Reverse(r.priority));
    Ok(rules)
}

fn node(
    id: String,
    name: String,
    host: String,
    port: u16,
    protocol: ProxyProtocol,
    supports_udp: bool,
) -> ProxyNode {
    ProxyNode {
        id,
        name,
        host,
        port,
        protocol,
        supports_udp,
        username: None,
        password: None,
        bind_nic_id: None,
        latency_ms: None,
        healthy: false,
        tx_bytes: 0,
        rx_bytes: 0,
    }
}

fn rule(origin: &str, index: usize, action: RuleAction) -> RoutingRule {
    let id = format!("{origin}-rule-{}", index + 1);
    RoutingRule {
        name: id.clone(),
        id,
        enabled: true,
        priority: -(index as i32),
        processes: vec![],
        domains: vec![],
        cidrs: vec![],
        ports: vec![],
        protocol: TransportProtocol::Any,
        preferred_engine: None,
        action,
        anti_cheat_safe: false,
        via_nic: None,
        nic_missing_policy: Default::default(),
        udp_action: None,
        match_any_host: false,
        notes: String::new(),
        tags: Vec::new(),
        hit_count: 0,
    }
}
