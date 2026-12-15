use super::{AppConfig, UsageLedger, CURRENT_SCHEMA_VERSION};
use crate::issue::Issue;
use anyhow::{anyhow, ensure, Result};
use serde_ignored::Path;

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

// These are the only removed v1/v2 fields. They represented session state, not policy.
fn old_counter(path: Path<'_>) -> bool {
    let Path::Map {
        parent:
            Path::Seq {
                parent:
                    Path::Map {
                        parent: Path::Root,
                        key: collection,
                    },
                ..
            },
        key,
    } = path
    else {
        return false;
    };
    matches!(
        (collection.as_str(), key.as_str()),
        ("proxies", "latency_ms" | "healthy")
            | ("rules", "hit_count")
            | ("nic_bindings", "active_pid_count")
    )
}

fn migrate<'de>(de: impl serde::Deserializer<'de>) -> Result<AppConfig> {
    let mut unknown = false;
    let mut cfg: AppConfig = serde_ignored::deserialize(de, |path| unknown |= !old_counter(path))
        // serde errors may echo the entire line, including a password.
        .map_err(|_| anyhow!(Issue::InvalidFields))?;
    ensure!(!unknown, Issue::UnknownFields);
    cfg.migrate_if_needed();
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
    migrate(toml::Deserializer::new(raw))
}

fn check_json(raw: &str) -> Result<()> {
    let value: serde_json::Value = serde_json::from_str(raw).map_err(|_| Corrupt("JSON"))?;
    let root = value.as_object().ok_or(Corrupt("JSON"))?;
    if root.is_empty() {
        return Err(Corrupt("JSON").into());
    }
    if let Some(version) = root.get("schema_version") {
        check_version(
            version
                .as_u64()
                .ok_or_else(|| anyhow!(Issue::InvalidVersion))?,
        )?;
    }
    Ok(())
}

pub(crate) fn decode_json(raw: &str) -> Result<AppConfig> {
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    check_json(raw)?;
    // Parse the original stream again so duplicate fields are rejected by serde.
    migrate(&mut serde_json::Deserializer::from_str(raw))
}

pub(super) fn decode_ledger(raw: &str) -> Result<UsageLedger> {
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    check_json(raw)?;
    serde_json::from_str(raw).map_err(|_| anyhow!(Issue::LedgerFields))
}

// HashMap's standard deserializer silently overwrites earlier JSON keys.
// Neither summing nor picking the last copy is safe for cumulative counters.
pub(super) fn unique_counters<'de, D: serde::Deserializer<'de>>(
    de: D,
) -> std::result::Result<std::collections::HashMap<String, u64>, D::Error> {
    use serde::de::{Error, MapAccess, Visitor};
    use std::collections::HashMap;
    struct Counters;
    impl<'de> Visitor<'de> for Counters {
        type Value = HashMap<String, u64>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("唯一 ID 到累计字节数的映射")
        }
        fn visit_map<A: MapAccess<'de>>(
            self,
            mut entries: A,
        ) -> std::result::Result<Self::Value, A::Error> {
            let mut result = HashMap::new();
            while let Some((id, bytes)) = entries.next_entry()? {
                if result.insert(id, bytes).is_some() {
                    return Err(A::Error::custom("账本 ID 重复"));
                }
            }
            Ok(result)
        }
    }
    de.deserialize_map(Counters)
}
