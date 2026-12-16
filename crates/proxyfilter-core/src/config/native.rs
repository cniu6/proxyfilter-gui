use super::{AppConfig, CURRENT_SCHEMA_VERSION};
use crate::issue::Issue;
use anyhow::{anyhow, ensure, Result};

/// Only unreadable syntax qualifies for backup recovery. Unsupported schemas,
/// selectors or options must NOT activate an older, potentially broader policy.
#[derive(Debug, thiserror::Error)]
#[error("{0} 文件已损坏或格式错误")]
pub struct Corrupt(pub &'static str);

fn check_version(version: u64) -> Result<()> {
    ensure!(
        version <= u64::from(CURRENT_SCHEMA_VERSION),
        Issue::FutureVersion
    );
    Ok(())
}

fn is_removed_dev_field(path: &serde_ignored::Path<'_>) -> bool {
    let key = path.to_string();
    matches!(
        key.as_str(),
        "manual_pac_enabled"
            | "dns_hijack"
            | "nic_bindings"
            | "autostart"
            | "autostart.launch_on_login"
            | "extensions"
            | "dns_and_leak.dns_mode"
            | "dns_and_leak.bootstrap_dns"
            | "dns_and_leak.remote_dns"
            | "dns_and_leak.strict_route_anti_dns_leak"
            | "dns_and_leak.cig_sandbox_auto_fallback"
            | "advanced_protection.profile_encryption"
            | "advanced_protection.service_scope"
            | "advanced_protection.http_proxy_compat"
            | "advanced_protection.loop_detection.auto_exempt_core_instead_of_disable"
    ) || key.starts_with("autostart.")
        || key.starts_with("nic_bindings.")
        || key.starts_with("extensions.")
        || key.starts_with("advanced_protection.profile_encryption.")
        || key.starts_with("advanced_protection.service_scope.")
        || key.starts_with("advanced_protection.http_proxy_compat.")
}

fn decode<'de>(de: impl serde::Deserializer<'de>) -> Result<AppConfig> {
    let mut unknown = false;
    let mut cfg: AppConfig = serde_ignored::deserialize(de, |path| {
        if !is_removed_dev_field(&path) {
            unknown = true;
        }
    })
    // serde errors may echo the entire line, including a password.
    .map_err(|_| anyhow!(Issue::InvalidFields))?;
    ensure!(!unknown, Issue::UnknownFields);
    ensure!(
        (1..=CURRENT_SCHEMA_VERSION).contains(&cfg.schema_version),
        Issue::IncompatibleProfile
    );
    cfg.schema_version = CURRENT_SCHEMA_VERSION;
    cfg.validate()?;
    Ok(cfg)
}

pub(crate) fn decode_toml(raw: &str) -> Result<AppConfig> {
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let root: toml::Table = toml::from_str(raw).map_err(|_| Corrupt("TOML"))?;
    if root.is_empty() {
        return Err(Corrupt("TOML").into());
    }
    if let Some(version) = root.get("schema_version") {
        let v = version
            .as_integer()
            .and_then(|v| u64::try_from(v).ok())
            .ok_or_else(|| anyhow!(Issue::InvalidVersion))?;
        check_version(v)?;
    }
    drop(root);
    decode(toml::Deserializer::new(raw))
}

fn check_json(raw: &str) -> Result<()> {
    let value: serde_json::Value = serde_json::from_str(raw).map_err(|_| Corrupt("JSON"))?;
    let root = value.as_object().ok_or(Corrupt("JSON"))?;
    if root.is_empty() {
        return Err(Corrupt("JSON").into());
    }
    if let Some(version) = root.get("schema_version") {
        let v = version
            .as_u64()
            .ok_or_else(|| anyhow!(Issue::InvalidVersion))?;
        check_version(v)?;
    }
    Ok(())
}

pub(crate) fn decode_json(raw: &str) -> Result<AppConfig> {
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    check_json(raw)?;
    // Parse the original stream again so duplicate fields are rejected by serde.
    decode(&mut serde_json::Deserializer::from_str(raw))
}
