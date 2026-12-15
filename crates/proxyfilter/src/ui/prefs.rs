//! Small UI preferences persisted next to `config.toml` as `ui_prefs.toml`.
//! The file is a flat `key = "value"` list; anything unreadable resets to
//! defaults rather than blocking startup, and writes are best-effort.
use super::views::connections::ConnectionStyle;
use super::views::rules::{PageSizeChoice, RuleStyle};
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

/// Window backdrop material on Windows 11/10. `Auto` picks Mica on 22H2+ and Solid below.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BackdropChoice {
    #[default]
    Auto,
    Mica,
    MicaAlt,
    Acrylic,
    Solid,
}

impl BackdropChoice {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Mica => "mica",
            Self::MicaAlt => "mica_alt",
            Self::Acrylic => "acrylic",
            Self::Solid => "solid",
        }
    }

    fn parse(value: &str) -> Self {
        match value {
            "mica" => Self::Mica,
            "mica_alt" => Self::MicaAlt,
            "acrylic" => Self::Acrylic,
            "solid" => Self::Solid,
            _ => Self::Auto,
        }
    }
}

/// Supported desktop scale presets (percentage).
pub(crate) const UI_SCALES: [u16; 4] = [85, 100, 115, 125];

fn parse_scale(value: &str) -> u16 {
    value
        .parse::<u16>()
        .ok()
        .filter(|scale| UI_SCALES.contains(scale))
        .unwrap_or(100)
}

fn parse_flag(value: &str, default: bool) -> bool {
    match value {
        "yes" => true,
        "no" => false,
        _ => default,
    }
}

fn flag_key(value: bool) -> &'static str {
    if value {
        "yes"
    } else {
        "no"
    }
}

/// Preferences owned by the desktop shell, not by the routing policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiPrefs {
    pub rule_style: RuleStyle,
    pub rule_page_size: PageSizeChoice,
    pub conn_style: ConnectionStyle,
    pub theme: ThemeChoice,
    pub backdrop: BackdropChoice,
    pub animations: bool,
    pub close_to_tray: bool,
    pub always_on_top: bool,
    pub ui_scale: u16,
    /// The welcome screen has been completed once on this device.
    pub onboarded: bool,
    /// Give resident memory back while the window is in the background.
    pub trim_memory: bool,
    /// Optional external JSON language pack tag under `<exe_dir|data_dir>/locales/`.
    pub custom_locale: String,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            rule_style: RuleStyle::default(),
            rule_page_size: PageSizeChoice::default(),
            conn_style: ConnectionStyle::default(),
            theme: ThemeChoice::default(),
            backdrop: BackdropChoice::default(),
            animations: true,
            close_to_tray: true,
            always_on_top: false,
            ui_scale: 100,
            onboarded: false,
            trim_memory: true,
            custom_locale: String::new(),
        }
    }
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
            match key {
                "rule_style" => prefs.rule_style = RuleStyle::parse(inner),
                "rule_page_size" => prefs.rule_page_size = PageSizeChoice::parse(inner),
                "conn_style" => prefs.conn_style = ConnectionStyle::parse(inner),
                "theme" => prefs.theme = ThemeChoice::parse(inner),
                "backdrop" => prefs.backdrop = BackdropChoice::parse(inner),
                "animations" => prefs.animations = parse_flag(inner, true),
                "close_to_tray" => prefs.close_to_tray = parse_flag(inner, true),
                "always_on_top" => prefs.always_on_top = parse_flag(inner, false),
                "ui_scale" => prefs.ui_scale = parse_scale(inner),
                "onboarded" => prefs.onboarded = parse_flag(inner, false),
                "trim_memory" => prefs.trim_memory = parse_flag(inner, true),
                "custom_locale" => prefs.custom_locale = inner.trim().to_owned(),
                _ => {}
            }
        }
        prefs
    }

    /// Persist preferences. Failure is reported by the caller as a status
    /// message; it must never panic or roll back unrelated state.
    pub fn save(&self, data_dir: &Path) -> std::io::Result<()> {
        let line = |key: &str, value: &str| format!("{key} = \"{value}\"\n");
        let scale = self.ui_scale.to_string();
        let body = [
            line("rule_style", self.rule_style.key()),
            line("rule_page_size", self.rule_page_size.key()),
            line("conn_style", self.conn_style.key()),
            line("theme", self.theme.key()),
            line("backdrop", self.backdrop.key()),
            line("animations", flag_key(self.animations)),
            line("close_to_tray", flag_key(self.close_to_tray)),
            line("always_on_top", flag_key(self.always_on_top)),
            line("ui_scale", &scale),
            line("onboarded", flag_key(self.onboarded)),
            line("trim_memory", flag_key(self.trim_memory)),
            line("custom_locale", &self.custom_locale),
        ]
        .concat();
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
            "proxyfilter-prefs-{}-{}",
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
            rule_page_size: PageSizeChoice::Size50,
            conn_style: ConnectionStyle::Compact,
            theme: ThemeChoice::Dark,
            backdrop: BackdropChoice::Acrylic,
            animations: false,
            close_to_tray: false,
            always_on_top: true,
            ui_scale: 115,
            onboarded: true,
            trim_memory: false,
            custom_locale: "ko-KR".into(),
        };
        prefs.save(&dir).unwrap();
        assert_eq!(UiPrefs::load(&dir), prefs);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_new_device_is_not_onboarded_and_trims_memory_by_default() {
        let prefs = UiPrefs::default();
        assert!(!prefs.onboarded);
        assert!(prefs.trim_memory);
        assert!(prefs.animations);
        assert!(prefs.close_to_tray);
        assert!(!prefs.always_on_top);
        assert_eq!(prefs.ui_scale, 100);
        assert_eq!(prefs.backdrop, BackdropChoice::Auto);
        let dir = dir();
        std::fs::write(
            prefs_path(&dir),
            "onboarded = \"maybe\"\ntrim_memory = \"maybe\"\nui_scale = \"999\"\nbackdrop = \"fog\"\n",
        )
        .unwrap();
        let loaded = UiPrefs::load(&dir);
        assert!(!loaded.onboarded && loaded.trim_memory);
        assert_eq!(loaded.ui_scale, 100);
        assert_eq!(loaded.backdrop, BackdropChoice::Auto);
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
            "rule_style = \"cards\"\ntheme = \"light\"\nbackdrop = \"mica_alt\"\n",
        )
        .unwrap();
        assert_eq!(UiPrefs::load(&dir).rule_style, RuleStyle::Cards);
        assert_eq!(UiPrefs::load(&dir).theme, ThemeChoice::Light);
        assert_eq!(UiPrefs::load(&dir).backdrop, BackdropChoice::MicaAlt);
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
        let missing = Path::new("Z:\\definitely\\missing\\proxyfilter-prefs");
        let prefs = UiPrefs::default();
        assert!(prefs.save(missing).is_err());
    }
}
