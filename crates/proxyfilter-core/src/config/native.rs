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

fn decode<'de>(de: impl serde::Deserializer<'de>) -> Result<AppConfig> {
    let mut unknown = false;
    let cfg: AppConfig = serde_ignored::deserialize(de, |_| unknown = true)
        // serde errors may echo the entire line, including a password.
        .map_err(|_| anyhow!(Issue::InvalidFields))?;
    ensure!(!unknown, Issue::UnknownFields);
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
