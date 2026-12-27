//! Small UI preferences persisted next to `config.toml` as `ui_prefs.toml`.
//! The file is a flat `key = "value"` list; anything unreadable resets to
//! defaults rather than blocking startup, and writes are best-effort.
use super::table_prefs::{read_dialog, DialogSizes, TablePrefs};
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

/// Colour of primary buttons, switches and links. Blue unless the user picks
/// another one; `System` follows the OS accent, which may well be grey.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AccentChoice {
    #[default]
    Blue,
    Purple,
    Pink,
    Orange,
    Green,
    System,
}

impl AccentChoice {
    pub(crate) const ALL: [Self; 6] = [
        Self::Blue,
        Self::Purple,
        Self::Pink,
        Self::Orange,
        Self::Green,
        Self::System,
    ];

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Blue => "blue",
            Self::Purple => "purple",
            Self::Pink => "pink",
            Self::Orange => "orange",
            Self::Green => "green",
            Self::System => "system",
        }
    }

    fn parse(value: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|choice| choice.key() == value)
            .unwrap_or_default()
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

/// Where the page navigation sits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NavPlace {
    /// The grouped sidebar with the traffic chart.
    #[default]
    Side,
    /// One row of tabs under the title bar.
    Top,
}

impl NavPlace {
    fn key(self) -> &'static str {
        match self {
            Self::Side => "side",
            Self::Top => "top",
        }
    }

    fn parse(value: &str) -> Self {
        if value == "top" {
            Self::Top
        } else {
            Self::Side
        }
    }
}

/// When the overview band shows above the connection list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BandMode {
    /// While the window is tall enough to keep a useful list below it.
    #[default]
    Auto,
    Always,
    Never,
}

impl BandMode {
    fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Always => "always",
            Self::Never => "never",
        }
    }

    fn parse(value: &str) -> Self {
        match value {
            "always" => Self::Always,
            "never" => Self::Never,
            _ => Self::Auto,
        }
    }
}

/// Seconds between window refreshes offered in the status bar.
pub(crate) const REFRESH_CHOICES: [u8; 3] = [1, 2, 5];

fn parse_refresh(value: &str) -> u8 {
    value
        .parse::<u8>()
        .ok()
        .filter(|secs| REFRESH_CHOICES.contains(secs))
        .unwrap_or(1)
}

/// Width range of the details panel; its default is `tokens::SIDE_PANEL_W`.
pub(crate) const DETAILS_W: std::ops::RangeInclusive<u16> = 260..=560;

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

/// Last normal (non-maximized) window frame in logical pixels, so a reopened
/// window lands where the user left it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowGeometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl WindowGeometry {
    fn parse(value: &str) -> Option<Self> {
        let mut parts = value.split(',');
        let next = |part: Option<&str>| part?.trim().parse::<i32>().ok();
        let x = next(parts.next())?;
        let y = next(parts.next())?;
        let width = next(parts.next())?;
        let height = next(parts.next())?;
        if parts.next().is_some() {
            return None;
        }
        // Sanity bounds reject corrupt or hostile values without clamping real
        // multi-monitor layouts: negative origins are normal left of the
        // primary display.
        if !(-16384..=16384).contains(&x) || !(-16384..=16384).contains(&y) {
            return None;
        }
        if !(320..=16384).contains(&width) || !(320..=16384).contains(&height) {
            return None;
        }
        Some(Self {
            x,
            y,
            width: width as u32,
            height: height as u32,
        })
    }

    fn encode(self) -> String {
        format!("{},{},{},{}", self.x, self.y, self.width, self.height)
    }
}

/// Preferences owned by the desktop shell, not by the routing policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiPrefs {
    pub theme: ThemeChoice,
    pub accent: AccentChoice,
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
    /// Restored window frame; `None` centers a default-size window.
    pub window_geometry: Option<WindowGeometry>,
    /// Linux only: let the window manager draw the title bar and buttons
    /// instead of the app.
    pub system_frame: bool,
    pub nav: NavPlace,
    pub band: BandMode,
    /// Seconds between window refreshes.
    pub refresh_secs: u8,
    /// Show the details panel when a connection is selected.
    pub details: bool,
    /// Dragged width of the details panel; `None` keeps the default.
    pub details_width: Option<u16>,
    /// Connections folded by program instead of one flat list.
    pub conn_grouped: bool,
    /// Live tables keep their row order while the pointer is on them.
    pub hold_order: bool,
    /// Column widths, hidden columns and sorting the user changed.
    pub tables: TablePrefs,
    /// Dialogs the user sized.
    pub dialogs: DialogSizes,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::default(),
            accent: AccentChoice::default(),
            backdrop: BackdropChoice::default(),
            animations: true,
            close_to_tray: true,
            always_on_top: false,
            ui_scale: 100,
            onboarded: false,
            trim_memory: true,
            custom_locale: String::new(),
            window_geometry: None,
            system_frame: false,
            nav: NavPlace::default(),
            band: BandMode::default(),
            refresh_secs: 1,
            details: true,
            details_width: None,
            conn_grouped: false,
            hold_order: true,
            tables: TablePrefs::default(),
            dialogs: DialogSizes::default(),
        }
    }
}

impl UiPrefs {
    /// Read `ui_prefs.toml` inside `data_dir`. Missing or malformed files and
    /// individual bad values all degrade to defaults; the file is never
    /// treated as policy and never blocks the app from starting.
    pub fn load(data_dir: &Path) -> Self {
        crate::core::read_ui_file(&prefs_path(data_dir))
            .map_or_else(|_| Self::default(), |raw| Self::parse(&raw))
    }

    /// The file's text as settings, with the same leniency as [`Self::load`].
    pub fn parse(raw: &str) -> Self {
        let mut prefs = Self::default();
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
                "theme" => prefs.theme = ThemeChoice::parse(inner),
                "accent" => prefs.accent = AccentChoice::parse(inner),
                "backdrop" => prefs.backdrop = BackdropChoice::parse(inner),
                "animations" => prefs.animations = parse_flag(inner, true),
                "close_to_tray" => prefs.close_to_tray = parse_flag(inner, true),
                "always_on_top" => prefs.always_on_top = parse_flag(inner, false),
                "ui_scale" => prefs.ui_scale = parse_scale(inner),
                "onboarded" => prefs.onboarded = parse_flag(inner, false),
                "trim_memory" => prefs.trim_memory = parse_flag(inner, true),
                "custom_locale" => prefs.custom_locale = inner.trim().to_owned(),
                "window_geometry" => prefs.window_geometry = WindowGeometry::parse(inner),
                "system_frame" => prefs.system_frame = parse_flag(inner, false),
                // Not "nav": builds that started with the tabs on top wrote that
                // key on every save, whether or not anyone had chosen them.
                "nav_place" => prefs.nav = NavPlace::parse(inner),
                "band" => prefs.band = BandMode::parse(inner),
                "refresh_secs" => prefs.refresh_secs = parse_refresh(inner),
                "details" => prefs.details = parse_flag(inner, true),
                "details_width" => {
                    prefs.details_width = inner.parse().ok().filter(|w| DETAILS_W.contains(w));
                }
                "conn_grouped" => prefs.conn_grouped = parse_flag(inner, false),
                "hold_order" => prefs.hold_order = parse_flag(inner, true),
                _ => match key.strip_prefix("dlg.") {
                    Some(name) => read_dialog(&mut prefs.dialogs, name, inner),
                    None => prefs.tables.read(key, inner),
                },
            }
        }
        prefs
    }

    /// Persist preferences. Failure is reported by the caller as a status
    /// message; it must never panic or roll back unrelated state.
    pub fn save(&self, data_dir: &Path) -> std::io::Result<()> {
        crate::core::write_ui_file(&prefs_path(data_dir), &self.encode())
    }

    /// The preferences file's text.
    pub fn encode(&self) -> String {
        let line = |key: &str, value: &str| format!("{key} = \"{value}\"\n");
        let scale = self.ui_scale.to_string();
        let geometry = self
            .window_geometry
            .map(WindowGeometry::encode)
            .unwrap_or_default();
        let details_width = self
            .details_width
            .map(|w| w.to_string())
            .unwrap_or_default();
        let dialogs: String = self
            .dialogs
            .iter()
            .map(|(name, (width, height))| {
                line(&format!("dlg.{name}"), &format!("{width},{height}"))
            })
            .collect();
        [
            line("theme", self.theme.key()),
            line("accent", self.accent.key()),
            line("backdrop", self.backdrop.key()),
            line("animations", flag_key(self.animations)),
            line("close_to_tray", flag_key(self.close_to_tray)),
            line("always_on_top", flag_key(self.always_on_top)),
            line("ui_scale", &scale),
            line("onboarded", flag_key(self.onboarded)),
            line("trim_memory", flag_key(self.trim_memory)),
            line("custom_locale", &self.custom_locale),
            line("window_geometry", &geometry),
            line("system_frame", flag_key(self.system_frame)),
            line("nav_place", self.nav.key()),
            line("band", self.band.key()),
            line("refresh_secs", &self.refresh_secs.to_string()),
            line("details", flag_key(self.details)),
            line("details_width", &details_width),
            line("conn_grouped", flag_key(self.conn_grouped)),
            line("hold_order", flag_key(self.hold_order)),
            self.tables.write(line),
            dialogs,
        ]
        .concat()
    }
}

fn prefs_path(data_dir: &Path) -> PathBuf {
    data_dir.join("ui_prefs.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> PathBuf {
        // Parallel Windows tests can observe the same system clock tick.
        tempfile::tempdir().unwrap().keep()
    }

    #[test]
    fn roundtrip_and_missing_file() {
        let dir = dir();
        assert_eq!(UiPrefs::load(&dir), UiPrefs::default());
        let prefs = UiPrefs {
            theme: ThemeChoice::Dark,
            accent: AccentChoice::Green,
            backdrop: BackdropChoice::Acrylic,
            animations: false,
            close_to_tray: false,
            always_on_top: true,
            ui_scale: 115,
            onboarded: true,
            trim_memory: false,
            custom_locale: "ko-KR".into(),
            window_geometry: Some(WindowGeometry {
                x: -1200,
                y: 64,
                width: 1200,
                height: 780,
            }),
            system_frame: true,
            nav: NavPlace::Top,
            band: BandMode::Never,
            refresh_secs: 5,
            details: false,
            details_width: Some(420),
            conn_grouped: true,
            hold_order: false,
            tables: {
                let mut tables = TablePrefs::default();
                tables.set_width("conn", "app", Some(210));
                tables.set_hidden("conn", "pid", true);
                tables.set_sort("conn", Some(("down", true)));
                tables
            },
            dialogs: DialogSizes::from([("picker".into(), (1200, 700)), ("tun".into(), (640, 0))]),
        };
        prefs.save(&dir).unwrap();
        assert_eq!(UiPrefs::load(&dir), prefs);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn window_geometry_rejects_corrupt_values_and_keeps_real_edges() {
        // Multi-monitor layouts legitimately carry negative origins.
        assert!(WindowGeometry::parse("-1600,40,1200,780").is_some());
        assert!(WindowGeometry::parse("0,0,320,320").is_some());
        for bad in [
            "",
            "1,2,3",
            "1,2,3,4,5",
            "0,0,319,780",
            "0,0,1200,20000",
            "-20000,0,1200,780",
            "a,b,c,d",
        ] {
            assert!(WindowGeometry::parse(bad).is_none(), "{bad}");
        }
        let dir = dir();
        std::fs::write(prefs_path(&dir), "window_geometry = \"10,20,1200,780\"\n").unwrap();
        let loaded = UiPrefs::load(&dir);
        assert_eq!(
            loaded.window_geometry,
            Some(WindowGeometry {
                x: 10,
                y: 20,
                width: 1200,
                height: 780,
            })
        );
        std::fs::write(prefs_path(&dir), "window_geometry = \"a,b,c,d\"\n").unwrap();
        assert_eq!(UiPrefs::load(&dir).window_geometry, None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_sidebar_is_the_default_and_an_old_unchosen_top_is_dropped() {
        assert_eq!(UiPrefs::default().nav, NavPlace::Side);
        let dir = dir();
        for (body, nav) in [
            ("nav = \"top\"\n", NavPlace::Side),
            ("nav_place = \"left\"\n", NavPlace::Side),
            ("nav = \"side\"\nnav_place = \"top\"\n", NavPlace::Top),
        ] {
            std::fs::write(prefs_path(&dir), body).unwrap();
            assert_eq!(UiPrefs::load(&dir).nav, nav, "{body}");
        }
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
        assert!(!prefs.system_frame);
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
    fn a_device_that_never_chose_an_accent_gets_blue() {
        assert_eq!(UiPrefs::default().accent, AccentChoice::Blue);
        // Files written before the accent setting existed have no such key.
        let old = UiPrefs::parse("theme = \"dark\"\nonboarded = \"yes\"\n");
        assert_eq!(old.accent, AccentChoice::Blue);
        assert_eq!(
            UiPrefs::parse("accent = \"plaid\"\n").accent,
            AccentChoice::Blue
        );
        for choice in AccentChoice::ALL {
            let prefs = UiPrefs {
                accent: choice,
                ..UiPrefs::default()
            };
            assert_eq!(UiPrefs::parse(&prefs.encode()).accent, choice);
        }
    }

    #[test]
    fn unknown_values_and_keys_fall_back_without_losing_known_keys() {
        let dir = dir();
        std::fs::write(
            prefs_path(&dir),
            "theme = \"sepia\"\nbackdrop = \"mica_alt\"\nfuture_key = \"x\"\n",
        )
        .unwrap();
        assert_eq!(UiPrefs::load(&dir).theme, ThemeChoice::System);
        assert_eq!(UiPrefs::load(&dir).backdrop, BackdropChoice::MicaAlt);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn retired_table_style_keys_are_ignored() {
        // Builds before the dense tables stored a list style and a page size.
        let dir = dir();
        std::fs::write(
            prefs_path(&dir),
            "rule_style = \"cards\"\nrule_page_size = \"50\"\nconn_style = \"compact\"\ntheme = \"light\"\n",
        )
        .unwrap();
        let prefs = UiPrefs::load(&dir);
        assert_eq!(prefs.theme, ThemeChoice::Light);
        prefs.save(&dir).unwrap();
        let saved = std::fs::read_to_string(prefs_path(&dir)).unwrap();
        assert!(!saved.contains("rule_style") && !saved.contains("conn_style"));
        assert_eq!(UiPrefs::load(&dir), prefs);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn malformed_duplicate_and_overlong_files_reset_to_defaults() {
        let dir = dir();
        for body in [
            "not a line\n",
            "theme = light\n",
            "backdrop = \"a\"\nbackdrop = \"b\"\n",
            "theme = \"light\"\ntheme = \"dark\"\n",
            &format!("custom_locale = \"{}\"\n", "x".repeat(65)),
            "theme = \"a\"b\"\n",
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
