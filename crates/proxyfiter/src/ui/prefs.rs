//! Small UI preferences persisted next to `config.toml` as `ui_prefs.toml`.
//! The file is a flat `key = "value"` list; anything unreadable resets to
//! defaults rather than blocking startup, and writes are best-effort.
use super::views::rules::RuleStyle;
use std::path::{Path, PathBuf};

/// Three-state appearance preference. `System` follows Windows app mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeChoice {
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    fn parse(value: &str) -> Self {
        match value {
            "light" => Self::Light,
            "dark" => Self::Dark,
            _ => Self::System,
        }
    }
}

/// Preferences owned by the desktop shell, not by the routing policy.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UiPrefs {
    pub rule_style: RuleStyle,
    pub theme: ThemeChoice,
}

impl UiPrefs {
    /// Read `ui_prefs.toml` inside `data_dir`. Missing or malformed files and
    /// individual bad values all degrade to defaults; the file is never
    /// treated as policy and never blocks the app from starting.
    pub fn load(data_dir: &Path) -> Self {
        let mut prefs = Self::default();
        let Ok(raw) = std::fs::read_to_string(prefs_path(data_dir)) else {
            return prefs;
        };
        let mut seen = std::collections::HashSet::new();
        for line in raw.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                return Self::default();
            };
            let key = key.trim();
            let value = value.trim();
            let Some(inner) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) else {
                return Self::default();
            };
            if inner.contains('"') || inner.len() > 64 || !seen.insert(key.to_owned()) {
                return Self::default();
            }
            // Unknown keys are ignored so newer builds stay readable.
            if key == "rule_style" {
                prefs.rule_style = RuleStyle::parse(inner);
            } else if key == "theme" {
                prefs.theme = ThemeChoice::parse(inner);
            }
        }
        prefs
    }

    /// Persist preferences. Failure is reported by the caller as a status
    /// message; it must never panic or roll back unrelated state.
    pub fn save(&self, data_dir: &Path) -> std::io::Result<()> {
        let body = format!(
            "rule_style = \"{}\"\ntheme = \"{}\"\n",
            self.rule_style.key(),
            self.theme.key()
        );
        std::fs::write(prefs_path(data_dir), body)
    }
}

fn prefs_path(data_dir: &Path) -> PathBuf {
    data_dir.join("ui_prefs.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "proxyfiter-prefs-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn roundtrip_and_missing_file() {
        let dir = dir();
        assert_eq!(UiPrefs::load(&dir), UiPrefs::default());
        let prefs = UiPrefs {
            rule_style: RuleStyle::Cards,
            theme: ThemeChoice::Dark,
        };
        prefs.save(&dir).unwrap();
        assert_eq!(UiPrefs::load(&dir), prefs);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn unknown_values_and_keys_fall_back_without_losing_known_keys() {
        let dir = dir();
        std::fs::write(
            prefs_path(&dir),
            "rule_style = \"mosaic\"\ntheme = \"sepia\"\nfuture_key = \"x\"\n",
        )
        .unwrap();
        assert_eq!(UiPrefs::load(&dir).rule_style, RuleStyle::Classic);
        assert_eq!(UiPrefs::load(&dir).theme, ThemeChoice::System);
        std::fs::write(
            prefs_path(&dir),
            "rule_style = \"cards\"\ntheme = \"light\"\n",
        )
        .unwrap();
        assert_eq!(UiPrefs::load(&dir).rule_style, RuleStyle::Cards);
        assert_eq!(UiPrefs::load(&dir).theme, ThemeChoice::Light);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn files_from_before_the_theme_preference_still_load() {
        let dir = dir();
        std::fs::write(prefs_path(&dir), "rule_style = \"cards\"\n").unwrap();
        let prefs = UiPrefs::load(&dir);
        assert_eq!(prefs.rule_style, RuleStyle::Cards);
        assert_eq!(prefs.theme, ThemeChoice::System);
        prefs.save(&dir).unwrap();
        assert_eq!(UiPrefs::load(&dir), prefs);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn malformed_duplicate_and_overlong_files_reset_to_defaults() {
        let dir = dir();
        for body in [
            "not a line\n",
            "rule_style = cards\n",
            "rule_style = \"a\"\nrule_style = \"b\"\n",
            "theme = \"light\"\ntheme = \"dark\"\n",
            &format!("rule_style = \"{}\"\n", "x".repeat(65)),
            "rule_style = \"a\"b\"\n",
        ] {
            std::fs::write(prefs_path(&dir), body).unwrap();
            assert_eq!(UiPrefs::load(&dir), UiPrefs::default(), "{body}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn save_failure_is_an_error_not_a_panic() {
        let missing = Path::new("Z:\\definitely\\missing\\proxyfiter-prefs");
        let prefs = UiPrefs::default();
        assert!(prefs.save(missing).is_err());
    }
}
