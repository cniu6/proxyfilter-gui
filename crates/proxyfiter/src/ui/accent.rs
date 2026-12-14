//! The Windows accent colour, used as the app's primary fill.
//!
//! `GetSysColor(COLOR_HIGHLIGHT)` is the colour Windows itself paints a
//! selection with, so it follows Settings → 个性化 → 颜色 and it is the value the
//! user actually sees next to the app. The explorer registry key
//! (`…\Explorer\Accent\AccentColorMenu`) looks like the obvious source but is a
//! palette slot that goes stale: on the machine this was written on it reported
//! purple while every system selection was drawn in `#0078d7`.
//!
//! Two rules keep the result usable rather than merely faithful:
//! - A primary fill must carry its own label at 4.5∶1, and must stay visible
//!   against the surface behind it at 3∶1. A very light accent (white, pale
//!   yellow) is darkened for the light theme and a very dark one is lifted for
//!   the dark theme, in small steps, until it passes.
//! - The label is chosen from the fill's luminance, not from the theme, so a
//!   yellow accent always gets dark text.
//!
//! The value is read when the theme is applied (startup and every theme switch).
//! Changing the system accent therefore takes effect on the next theme switch or
//! the next launch; the app does not listen for the setting change, which would
//! need a window-message hook for a purely cosmetic update.
use super::palette::contrast_ratio;

/// A primary fill and the colour its label must use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Accent {
    pub fill: u32,
    pub label: u32,
}

const WHITE: u32 = 0xffffff;
/// Nearly black, but not pure black: Windows labels light fills with `#101010`.
const INK: u32 = 0x101010;

/// `COLOR_HIGHLIGHT`: the system selection colour, which follows the accent.
#[cfg(windows)]
const COLOR_HIGHLIGHT: i32 = 13;

/// Mix `a` toward `b` by `t` in 0..=1, channel by channel.
fn mix(a: u32, b: u32, t: f32) -> u32 {
    let channel = |shift: u32| {
        let av = ((a >> shift) & 0xff) as f32;
        let bv = ((b >> shift) & 0xff) as f32;
        (av + (bv - av) * t).round().clamp(0., 255.) as u32
    };
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

/// The label colour for a fill: dark ink when the fill is light, white when it
/// is dark. Chosen by luminance so it stays correct for any accent.
fn label_for(fill: u32) -> u32 {
    if contrast_ratio(INK, fill) >= contrast_ratio(WHITE, fill) {
        INK
    } else {
        WHITE
    }
}

/// Turn any accent into a fill whose label is legible.
///
/// `backdrop` is the surface the fill sits on: a light accent would otherwise
/// vanish into the light canvas, so the fill is pushed away from it until it is
/// distinguishable as well as readable.
pub(super) fn legible(accent: u32, dark: bool, backdrop: u32) -> Accent {
    let mut fill = accent & 0xffffff;
    // The minimum for a filled control's own label, and a softer floor for the
    // fill against the page behind it (a fill is a large area, not text).
    let label_floor = 4.5;
    let surface_floor = 3.0;
    for _ in 0..24 {
        let label = label_for(fill);
        let readable = contrast_ratio(label, fill) >= label_floor;
        let distinct = contrast_ratio(fill, backdrop) >= surface_floor;
        if readable && distinct {
            return Accent { fill, label };
        }
        // Move away from the backdrop: darker on a light canvas, lighter on a
        // dark one. 6% per step is fine enough to stop as soon as it passes.
        fill = mix(fill, if dark { 0xffffff } else { 0x000000 }, 0.06);
    }
    let label = label_for(fill);
    Accent { fill, label }
}

/// The accent currently configured in Windows, or `None` when the system does
/// not expose one (a non-Windows build).
#[cfg(windows)]
pub(super) fn system() -> Option<u32> {
    use windows_sys::Win32::Graphics::Gdi::GetSysColor;

    // SAFETY: `GetSysColor` reads one system colour into a `COLORREF` (0x00BBGGRR)
    // and has no pointer arguments, so there is nothing to invalidate.
    let colorref = unsafe { GetSysColor(COLOR_HIGHLIGHT) };
    // COLORREF stores blue in the high byte and red in the low byte.
    let (r, g, b) = (
        colorref & 0xff,
        (colorref >> 8) & 0xff,
        (colorref >> 16) & 0xff,
    );
    // An all-zero result means "not set" rather than black.
    (r | g | b != 0).then_some((r << 16) | (g << 8) | b)
}

#[cfg(not(windows))]
pub(super) fn system() -> Option<u32> {
    None
}

#[cfg(test)]
mod tests {
    use super::{label_for, legible, mix, INK, WHITE};
    use crate::ui::palette::contrast_ratio;

    /// The Windows 11 default accent, which is what the fallback palette uses.
    const BLUE: u32 = 0x0067c0;

    #[test]
    fn a_default_accent_keeps_itself_and_gets_white_text() {
        let accent = legible(BLUE, false, 0xfcfcfc);
        assert_eq!(accent.fill, BLUE);
        assert_eq!(accent.label, WHITE);
    }

    #[test]
    fn a_pale_accent_is_darkened_and_gets_dark_text() {
        // Pure yellow cannot carry white text; it must either be darkened or
        // switch to ink, and either way the pair has to pass.
        let accent = legible(0xffe000, false, 0xfcfcfc);
        assert!(contrast_ratio(accent.label, accent.fill) >= 4.5);
        assert_ne!(accent.label, WHITE, "a bright fill needs dark text");
    }

    #[test]
    fn pure_white_and_pure_black_accents_still_produce_readable_pairs() {
        for (accent, dark) in [(WHITE, false), (0x000000, true), (WHITE, true)] {
            let result = legible(accent, dark, if dark { 0x282828 } else { 0xfcfcfc });
            assert!(
                contrast_ratio(result.label, result.fill) >= 4.5,
                "{accent:06x} dark={dark}"
            );
        }
    }

    #[test]
    fn the_fill_stays_distinguishable_from_the_surface_it_sits_on() {
        for (accent, dark, backdrop) in [
            (0xf2f2f2, false, 0xfcfcfc),
            (0x202020, true, 0x282828),
            (BLUE, true, 0x282828),
        ] {
            let result = legible(accent, dark, backdrop);
            assert!(
                contrast_ratio(result.fill, backdrop) >= 3.0,
                "{accent:06x} on {backdrop:06x}"
            );
        }
    }

    #[test]
    fn mixing_moves_only_toward_the_target() {
        assert_eq!(mix(BLUE, 0x000000, 0.0), BLUE);
        assert_eq!(mix(BLUE, 0x000000, 1.0), 0x000000);
        assert_eq!(mix(0x000000, 0xffffff, 0.5), 0x808080);
    }

    #[test]
    fn the_label_is_always_the_better_of_ink_and_white() {
        for fill in [0xffffff, 0x000000, BLUE, 0xffe000, 0x808080] {
            let chosen = label_for(fill);
            let rejected = if chosen == WHITE { INK } else { WHITE };
            assert!(contrast_ratio(chosen, fill) >= contrast_ratio(rejected, fill));
        }
    }

    /// The system value has to be a real colour, never a placeholder: this is
    /// what replaces the fixed blue on a configured machine.
    #[cfg(windows)]
    #[test]
    fn the_system_accent_is_a_colour() {
        let accent = super::system().expect("Windows always reports COLOR_HIGHLIGHT");
        assert_ne!(
            accent & 0xffffff,
            0,
            "an all-black accent means read failed"
        );
    }
}
