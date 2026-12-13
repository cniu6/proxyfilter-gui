//! Full native profiles and deliberately limited, explicit routing conversions.
mod clash;
mod identity;
mod ppx;
#[cfg(test)]
mod tests;

use crate::config::{atomic_write, decode_json, decode_toml, AppConfig, MAX_PROFILE_BYTES};
use crate::issue::Issue;
use crate::model::{ProxyNode, ProxyProtocol, RoutingRule, RuleAction, TransportProtocol};
use anyhow::{anyhow, ensure, Result};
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
            Self::Toml => "ProxyFiter 原生 (.toml)",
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
            Self::Toml => "proxyfiter-profile.toml",
            Self::Json => "proxyfiter-profile.json",
            Self::ProxifierPpx => "proxyfiter-export.ppx",
            Self::ClashYaml => "proxyfiter-clash-rules.yaml",
        }
    }
}

/// Generate a validated profile suitable for preview, clipboard or file export.
pub fn export_config_string(cfg: &AppConfig, format: ExportFormat) -> Result<String> {
    cfg.validate()?;
    let text = match format {
        ExportFormat::Toml => {
            toml::to_string_pretty(cfg).map_err(|_| anyhow!(Issue::TomlExport))?
        }
        ExportFormat::Json => {
            serde_json::to_string_pretty(cfg).map_err(|_| anyhow!(Issue::JsonExport))?
        }
        ExportFormat::ProxifierPpx => ppx::render(cfg, ordered(cfg)?)?,
        ExportFormat::ClashYaml => clash::render(cfg, ordered(cfg)?)?,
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
        ExportFormat::Toml => return decode_toml(raw),
        ExportFormat::Json => return decode_json(raw),
        _ => base.clone(),
    };
    result.proxies.clear();
    result.rules.clear();
    result.default_action = if format == ExportFormat::ProxifierPpx {
        ppx::parse(raw, &mut result)?
    } else {
        clash::parse(raw, &mut result)?
    };
    identity::reconcile(&base.proxies, &mut result)?;
    result.validate()?;
    Ok(result)
}

fn ordered(cfg: &AppConfig) -> Result<Vec<&RoutingRule>> {
    ensure!(
        !cfg.nic_bindings.iter().any(|p| p.enabled)
            && cfg.proxies.iter().all(|n| n.bind_nic_id.is_none()),
        Issue::InterfaceExport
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
        hit_count: 0,
    }
}
