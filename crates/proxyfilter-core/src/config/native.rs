use super::{AppConfig, CURRENT_SCHEMA_VERSION};
use crate::issue::{ConfigDiagnostic, Issue};
use anyhow::{anyhow, Result};

/// Only unreadable syntax qualifies for backup recovery. Unsupported schemas,
/// selectors or options must NOT activate an older, potentially broader policy.
#[derive(Debug, thiserror::Error)]
#[error("{0} 文件已损坏或格式错误")]
pub struct Corrupt(pub &'static str);

fn check_version(version: u64) -> Result<()> {
    if version > u64::from(CURRENT_SCHEMA_VERSION) {
        return Err(anyhow!(ConfigDiagnostic(format!(
            "schema_version = {version} (supported <= {CURRENT_SCHEMA_VERSION})"
        )))
        .context(Issue::FutureVersion));
    }
    Ok(())
}

/// Redact double-quoted user values (e.g. `string "secret"`) and unknown variant values
/// (`unknown variant \`...\``) while preserving schema field names, line numbers, and expected options.
fn redact_quoted_values(input: &str) -> String {
    let mut sanitized = input.to_string();
    if let Some(pos) = sanitized.find("unknown variant `") {
        let val_start = pos + "unknown variant `".len();
        if let Some(rel_end) = sanitized[val_start..].find('`') {
            sanitized.replace_range(val_start..val_start + rel_end, "<invalid>");
        }
    }
    let mut out = String::with_capacity(sanitized.len());
    let mut in_quotes = false;
    let mut escaped = false;
    for ch in sanitized.chars() {
        if in_quotes {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_quotes = false;
                out.push_str("<redacted>\"");
            }
        } else if ch == '"' {
            in_quotes = true;
            out.push('"');
        } else {
            out.push(ch);
        }
    }
    out
}

/// Key name on the TOML line a parse error points at (`line N`); values are never read.
fn failing_key(err: &str, source: &str) -> Option<String> {
    let line_no: usize = err
        .split("line ")
        .nth(1)?
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()?;
    let line = source.lines().nth(line_no.checked_sub(1)?)?;
    let key = line.split('=').next()?.trim();
    let ok = !key.is_empty()
        && key.len() <= 64
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    ok.then(|| key.to_string())
}

/// Extract a secret-safe structural reason from a TOML/JSON serde error without echoing raw file lines.
fn sanitize_serde_detail(raw: &str, source: Option<&str>) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(key) = source.and_then(|src| failing_key(raw, src)) {
        parts.push(format!("field: {key}"));
    }
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with('|')
            || trimmed.starts_with('^')
            || trimmed
                .split_once('|')
                .is_some_and(|(lhs, _)| lhs.trim().chars().all(|c| c.is_ascii_digit()))
        {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        let safe =
            if lower.contains("password") || lower.contains("secret") || lower.contains("token") {
                "sensitive field has invalid type or value".to_string()
            } else {
                redact_quoted_values(trimmed)
                    .split(", expected one of")
                    .next()
                    .unwrap_or_default()
                    .to_string()
            };
        if !parts.contains(&safe) {
            parts.push(safe);
        }
        if parts.len() >= 3 {
            break;
        }
    }
    let joined = parts.join(" — ");
    let mut out: String = joined.chars().take(220).collect();
    if joined.chars().count() > 220 {
        out.push_str("...");
    }
    out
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

fn decode<'de>(de: impl serde::Deserializer<'de>, source: Option<&str>) -> Result<AppConfig> {
    let mut unknown_keys: Vec<String> = Vec::new();
    let mut cfg: AppConfig = serde_ignored::deserialize(de, |path| {
        if !is_removed_dev_field(&path) {
            let key = path.to_string();
            if unknown_keys.len() < 8 && !unknown_keys.contains(&key) {
                unknown_keys.push(key);
            }
        }
    })
    // Sanitize serde errors so raw config lines or passwords are never echoed.
    .map_err(|err| {
        let detail = sanitize_serde_detail(&err.to_string(), source);
        if detail.is_empty() {
            anyhow!(Issue::InvalidFields)
        } else {
            anyhow!(ConfigDiagnostic(detail)).context(Issue::InvalidFields)
        }
    })?;
    if !unknown_keys.is_empty() {
        return Err(anyhow!(ConfigDiagnostic(format!(
            "unknown fields: {}",
            unknown_keys.join(", ")
        )))
        .context(Issue::UnknownFields));
    }
    if !(1..=CURRENT_SCHEMA_VERSION).contains(&cfg.schema_version) {
        return Err(anyhow!(ConfigDiagnostic(format!(
            "schema_version = {} (supported 1..={CURRENT_SCHEMA_VERSION})",
            cfg.schema_version
        )))
        .context(Issue::IncompatibleProfile));
    }
    cfg.adopt_default_port();
    cfg.adopt_default_mtu();
    cfg.adopt_default_protection();
    cfg.validate()?;
    cfg.schema_version = CURRENT_SCHEMA_VERSION;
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
    decode(toml::Deserializer::new(raw), Some(raw))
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
    decode(&mut serde_json::Deserializer::from_str(raw), None)
}
