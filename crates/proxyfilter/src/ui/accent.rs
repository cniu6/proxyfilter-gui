//! The accent colour, used as the app's primary fill and subtle links.
//!
//! The user picks it (`AccentChoice`); blue is the default. `System` reads the
//! OS: on Windows the WinRT `UISettings` palette (`AccentLight2` in dark mode,
//! bright over dark Mica, and `AccentDark1` in light mode, legible on light
//! glass), falling back to `GetSysColor(COLOR_HIGHLIGHT)`; on macOS and Linux
//! the desktop's accent. The web page shows the accent of the computer that
//! serves it.
//!
//! Two rules keep any chosen accent usable rather than merely faithful:
//! - A primary fill must carry its own label at 4.5:1, and must stay visible
//!   against the surface behind it at 3:1.
//! - The label is chosen from the fill's luminance (`#101010` or `#ffffff`).
use super::palette::contrast_ratio;
use super::prefs::AccentChoice;
use std::sync::atomic::{AtomicU8, Ordering};

/// The running windows' choice, as an index into [`AccentChoice::ALL`].
static CHOICE: AtomicU8 = AtomicU8::new(0);

/// Remember the choice for the next `palette::apply`.
pub(crate) fn set_choice(choice: AccentChoice) {
    let index = AccentChoice::ALL.iter().position(|c| *c == choice);
    CHOICE.store(index.unwrap_or(0) as u8, Ordering::Relaxed);
}

pub(super) fn choice() -> AccentChoice {
    AccentChoice::ALL
        .get(usize::from(CHOICE.load(Ordering::Relaxed)))
        .copied()
        .unwrap_or_default()
}

/// The colour of a built-in choice. `Blue` is the theme's own primary and
/// `System` comes from the OS, so neither has an entry here.
pub(super) fn preset(choice: AccentChoice, dark: bool) -> Option<u32> {
    let (light, night) = match choice {
        AccentChoice::Purple => (0x744da9, 0xb4a0ff),
        AccentChoice::Pink => (0xbf0077, 0xff8fc7),
        AccentChoice::Orange => (0xb34a00, 0xff9e45),
        AccentChoice::Green => (0x0f7b0f, 0x6ccb5f),
        AccentChoice::Blue | AccentChoice::System => return None,
    };
    Some(if dark { night } else { light })
}

/// A primary fill and the colour its label must use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Accent {
    pub fill: u32,
    pub label: u32,
}

const WHITE: u32 = 0xffffff;
/// Nearly black, matching Windows 11 dark-on-accent typography (`#101010`).
const INK: u32 = 0x101010;

/// Mix `a` toward `b` by `t` in 0..=1, channel by channel.
fn mix(a: u32, b: u32, t: f32) -> u32 {
    let channel = |shift: u32| {
        let av = ((a >> shift) & 0xff) as f32;
        let bv = ((b >> shift) & 0xff) as f32;
        (av + (bv - av) * t).round().clamp(0., 255.) as u32
    };
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

/// The label colour for a fill: dark ink when the fill is light, white when dark.
fn label_for(fill: u32) -> u32 {
    if contrast_ratio(INK, fill) >= contrast_ratio(WHITE, fill) {
        INK
    } else {
        WHITE
    }
}

/// Turn any accent into a fill whose label is legible and distinct from `backdrop`.
pub(super) fn legible(accent: u32, dark: bool, backdrop: u32) -> Accent {
    let mut fill = accent & 0xffffff;
    let label_floor = 4.5;
    let surface_floor = 3.0;
    for _ in 0..24 {
        let label = label_for(fill);
        let readable = contrast_ratio(label, fill) >= label_floor;
        let distinct = contrast_ratio(fill, backdrop) >= surface_floor;
        if readable && distinct {
            return Accent { fill, label };
        }
        fill = mix(fill, if dark { 0xffffff } else { 0x000000 }, 0.06);
    }
    let label = label_for(fill);
    Accent { fill, label }
}

/// Mode-tuned Windows accent colour (`AccentLight2` in dark mode, `AccentDark1`
/// in light mode), falling back to classic `COLOR_HIGHLIGHT` if needed.
#[cfg(windows)]
pub(crate) fn system(dark: bool) -> Option<u32> {
    use windows::UI::ViewManagement::{UIColorType, UISettings};
    use windows_sys::Win32::Graphics::Gdi::GetSysColor;

    if let Ok(settings) = UISettings::new() {
        let primary_slot = if dark {
            UIColorType::AccentLight2
        } else {
            UIColorType::AccentDark1
        };
        if let Ok(color) = settings
            .GetColorValue(primary_slot)
            .or_else(|_| settings.GetColorValue(UIColorType::Accent))
        {
            let rgb = (u32::from(color.R) << 16) | (u32::from(color.G) << 8) | u32::from(color.B);
            if rgb != 0 {
                return Some(rgb);
            }
        }
    }

    const COLOR_HIGHLIGHT: i32 = 13;
    // SAFETY: `GetSysColor` reads one system colour into a `COLORREF` (0x00BBGGRR).
    let colorref = unsafe { GetSysColor(COLOR_HIGHLIGHT) };
    let (r, g, b) = (
        colorref & 0xff,
        (colorref >> 8) & 0xff,
        (colorref >> 16) & 0xff,
    );
    (r | g | b != 0).then_some((r << 16) | (g << 8) | b)
}

/// Convert normalized sRGB floats (0.0..=1.0) into packed `0xRRGGBB`.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn srgb_to_rgb24(r: f64, g: f64, b: f64) -> Option<u32> {
    if !r.is_finite() || !g.is_finite() || !b.is_finite() {
        return None;
    }
    let ch = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    let rgb = (ch(r) << 16) | (ch(g) << 8) | ch(b);
    (rgb != 0).then_some(rgb)
}

/// Parse KDE Plasma's `kdeglobals` `[General]` `AccentColor=R,G,B` entry.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn parse_kde_accent(text: &str) -> Option<u32> {
    let mut in_general = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_general = line == "[General]";
            continue;
        }
        if !in_general {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "AccentColor" {
            continue;
        }
        let mut parts = value.split(',').map(|p| p.trim().parse::<u8>().ok());
        let (r, g, b) = (parts.next()??, parts.next()??, parts.next()??);
        if parts.next().is_some() {
            return None;
        }
        let rgb = (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b);
        return (rgb != 0).then_some(rgb);
    }
    None
}

#[cfg(target_os = "macos")]
pub(crate) fn system(_dark: bool) -> Option<u32> {
    use objc2_app_kit::{NSColor, NSColorSpace};

    let accent = NSColor::controlAccentColor();
    let srgb = accent.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
    srgb_to_rgb24(
        srgb.redComponent(),
        srgb.greenComponent(),
        srgb.blueComponent(),
    )
}

#[cfg(target_os = "linux")]
pub(crate) fn system(_dark: bool) -> Option<u32> {
    // The desktop portal covers GNOME 47+, KDE 6 and others, and also reports
    // live changes; KDE's own config file remains the fallback for older Plasma.
    if let Some(accent) = crate::system::portal::cached_accent() {
        return Some(accent);
    }
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .map(|home| home.join(".config"))
        })?;
    let text = std::fs::read_to_string(config.join("kdeglobals")).ok()?;
    parse_kde_accent(&text)
}

#[cfg(not(any(
    windows,
    target_os = "macos",
    target_os = "linux",
    target_arch = "wasm32"
)))]
pub(crate) fn system(_dark: bool) -> Option<u32> {
    None
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn system(dark: bool) -> Option<u32> {
    let [light, night] = crate::core::host().accent?;
    Some(if dark { night } else { light })
}

#[cfg(test)]
mod tests {
    use super::{label_for, legible, mix, INK, WHITE};
    use crate::ui::palette::contrast_ratio;

    const BLUE: u32 = 0x0067c0;

    #[test]
    fn a_default_accent_keeps_itself_and_gets_white_text() {
        let accent = legible(BLUE, false, 0xfcfcfc);
        assert_eq!(accent.fill, BLUE);
        assert_eq!(accent.label, WHITE);
    }

    #[test]
    fn a_pale_yellow_accent_keeps_dark_ink_and_stays_visible_on_light_cards() {
        let accent = legible(0xfef08a, false, 0xfcfcfc);
        assert_eq!(accent.label, INK);
        assert!(contrast_ratio(accent.label, accent.fill) >= 4.5);
        assert!(contrast_ratio(accent.fill, 0xfcfcfc) >= 3.0);
    }

    #[test]
    fn white_and_black_extremes_are_nudged_away_from_matching_the_card() {
        let on_light = legible(0xffffff, false, 0xfcfcfc);
        assert!(contrast_ratio(on_light.fill, 0xfcfcfc) >= 3.0);
        assert!(contrast_ratio(on_light.label, on_light.fill) >= 4.5);

        let on_dark = legible(0x000000, true, 0x282828);
        assert!(contrast_ratio(on_dark.fill, 0x282828) >= 3.0);
        assert!(contrast_ratio(on_dark.label, on_dark.fill) >= 4.5);
    }

    #[test]
    fn label_picks_whichever_extreme_has_more_contrast() {
        assert_eq!(label_for(0xfacc15), INK);
        assert_eq!(label_for(0x0078d4), WHITE);
    }

    #[test]
    fn mix_moves_halfway_between_colours() {
        assert_eq!(mix(0x000000, 0xffffff, 0.5), 0x808080);
    }

    #[test]
    fn kde_accent_and_srgb_parsers_extract_valid_rgb() {
        let kde = "[Colors:Window]\nAccentColor=1,2,3\n[General]\nAccentColor=61, 174, 233\n";
        assert_eq!(super::parse_kde_accent(kde), Some(0x3daee9));
        assert_eq!(
            super::parse_kde_accent("[General]\nAccentColor=0,0,0\n"),
            None
        );
        assert_eq!(
            super::parse_kde_accent("[General]\nAccentColor=300,0,0\n"),
            None
        );
        assert_eq!(super::srgb_to_rgb24(0.0, 0.48, 1.0), Some(0x007aff));
        assert_eq!(super::srgb_to_rgb24(0.0, 0.0, 0.0), None);
        assert_eq!(super::srgb_to_rgb24(f64::NAN, 0.5, 0.5), None);
    }

    #[test]
    fn every_preset_is_readable_in_both_modes_without_adjustment() {
        use crate::ui::prefs::AccentChoice;
        for choice in AccentChoice::ALL {
            for (dark, panel) in [(false, 0xfbfbfb), (true, 0x2a2a2b)] {
                let Some(colour) = super::preset(choice, dark) else {
                    continue;
                };
                let accent = legible(colour, dark, panel);
                assert_eq!(accent.fill, colour, "{choice:?} dark={dark}");
                assert!(contrast_ratio(accent.label, accent.fill) >= 4.5);
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_reports_readable_mode_tuned_accents() {
        let dark = super::system(true).expect("Windows accent available in dark mode");
        let light = super::system(false).expect("Windows accent available in light mode");
        let on_dark = legible(dark, true, 0x282828);
        let on_light = legible(light, false, 0xfcfcfc);
        assert!(contrast_ratio(on_dark.label, on_dark.fill) >= 4.5);
        assert!(contrast_ratio(on_light.label, on_light.fill) >= 4.5);
    }
}
