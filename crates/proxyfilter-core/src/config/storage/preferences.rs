//! Local-only preferences. Routing profiles never read or serialize this file.
use super::{atomic_write, backup_path, read, Corrupt, Document, PersistenceStore, ACCESS};
use anyhow::{anyhow, ensure, Result};
use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;

const SCHEMA: u16 = 1;
const MAX_BYTES: usize = 16 * 1024;

/// UI language preference. `System` is resolved by the application, not the router.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[default]
    #[serde(rename = "system")]
    System,
    #[serde(rename = "en", alias = "en-US")]
    En,
    #[serde(rename = "zh-CN", alias = "zh-Hans")]
    Zh,
    #[serde(rename = "zh-TW", alias = "zh-Hant")]
    ZhTw,
    #[serde(rename = "ja-JP", alias = "ja")]
    Ja,
    #[serde(rename = "es", alias = "es-ES")]
    Es,
    #[serde(rename = "de", alias = "de-DE")]
    De,
    #[serde(rename = "ko", alias = "ko-KR")]
    Ko,
    #[serde(rename = "fr", alias = "fr-FR")]
    Fr,
    #[serde(rename = "ru", alias = "ru-RU")]
    Ru,
    #[serde(rename = "tr", alias = "tr-TR")]
    Tr,
    #[serde(rename = "pt-BR", alias = "pt")]
    PtBr,
    #[serde(rename = "he", alias = "he-IL", alias = "iw")]
    He,
    #[serde(rename = "uk", alias = "uk-UA")]
    Uk,
    #[serde(rename = "ar")]
    Ar,
}

/// Device-local UI and diagnostic preferences, independent of the active profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preferences {
    pub language: Language,
    pub retention_days: u16,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            language: Language::System,
            retention_days: 14,
        }
    }
}

impl Preferences {
    /// Validate the retention window before changing the file or in-memory settings.
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1..=90).contains(&self.retention_days),
            "日志保留天数须为 1 至 90 天"
        );
        Ok(())
    }
}

// The disk version belongs to this small file, not to AppConfig's migration.
#[derive(Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Stored {
    schema_version: u16,
    language: Language,
    retention_days: u16,
}

impl From<Preferences> for Stored {
    fn from(value: Preferences) -> Self {
        Self {
            schema_version: SCHEMA,
            language: value.language,
            retention_days: value.retention_days,
        }
    }
}

impl Default for Stored {
    fn default() -> Self {
        Preferences::default().into()
    }
}

fn decode(raw: &str) -> Result<Preferences> {
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let table = raw.parse::<toml::Table>().map_err(|_| Corrupt("TOML"))?;
    if table.is_empty() {
        return Err(Corrupt("TOML").into());
    }
    let stored: Stored = table
        .try_into()
        .map_err(|_| anyhow!("偏好设置含未支持的字段或字段值"))?;
    ensure!(
        stored.schema_version == SCHEMA,
        "偏好设置版本不兼容，已保留原件"
    );
    let result = Preferences {
        language: stored.language,
        retention_days: stored.retention_days,
    };
    result.validate()?;
    Ok(result)
}

impl PersistenceStore {
    fn preferences_document(&self) -> Document<Preferences> {
        Document {
            path: self.config_path.with_file_name("preferences.toml"),
            limit: MAX_BYTES,
            decode,
        }
    }

    /// Never write during startup. Recover missing/malformed files in memory only;
    /// incompatible settings or I/O errors must not prevent routing from starting.
    pub fn load_preferences_with_warning(&self) -> Result<(Preferences, Option<String>)> {
        let _guard = ACCESS.lock();
        Ok(match self.preferences_document().load(None) {
            Ok((value, None)) => (value, None),
            Ok((value, Some(_))) => (value, Some("偏好设置已从备份读取，原件未改动".into())),
            Err(_) => (
                Preferences::default(),
                Some("偏好设置不可用，暂用默认值，原件未改动".into()),
            ),
        })
    }

    /// Atomically replace validated preferences. Unlike a deliberate routing edit,
    /// changing UI language must never overwrite even a damaged primary or backup.
    pub fn save_preferences(&self, prefs: &Preferences) -> Result<()> {
        prefs.validate()?;
        let text = toml::to_string_pretty(&Stored::from(*prefs))
            .map_err(|_| anyhow!("无法序列化偏好设置"))?;
        let _guard = ACCESS.lock();
        let file = self.preferences_document();
        let backup = backup_path(&file.path);
        let primary = read(&file.path, file.limit)?;
        if let Some(bytes) = read(&backup, file.limit)? {
            file.parse(&bytes)?;
        }
        if let Some(bytes) = primary {
            file.parse(&bytes)?;
            atomic_write(&backup, &bytes).map_err(|_| anyhow!("无法备份偏好设置"))?;
        }
        atomic_write(&file.path, text.as_bytes()).map_err(|_| anyhow!("无法保存偏好设置"))
    }
}
