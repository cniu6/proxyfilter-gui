//! The Windows accent colour, used as the app's primary fill and subtle links.
//!
//! Reads the user's Windows Personalization palette through WinRT
//! `UISettings::GetColorValue`: `AccentLight2` in dark mode (bright, airy over
//! dark Mica) and `AccentDark1` in light mode (rich, legible on light glass),
//! falling back to `GetSysColor(COLOR_HIGHLIGHT)` if WinRT is unavailable.
//!
//! Two rules keep any chosen accent usable rather than merely faithful:
//! - A primary fill must carry its own label at 4.5:1, and must stay visible
//!   against the surface behind it at 3:1.
//! - The label is chosen from the fill's luminance (`#101010` or `#ffffff`).
use super::palette::contrast_ratio;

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
pub(super) fn system(dark: bool) -> Option<u32> {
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

#[cfg(not(windows))]
pub(super) fn system(_dark: bool) -> Option<u32> {
    None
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
