//! Whole-interface zoom, the way a browser zooms a page.
//!
//! GPUI lays everything out in logical pixels and turns them into device
//! pixels with the window's scale factor. The platform is wrapped here so that
//! a window reports `scale factor * zoom` and a viewport of `size / zoom`, and
//! positions coming from and going to the system are converted the same way.
//! Text, icons, tables, menus and dialogs then follow without knowing.
//!
//! One gap: the system's input method asks a focused text field for its caret
//! through a handle GPUI does not let us wrap. GPUI also pushes the caret each
//! time it moves, which is converted, so a candidate window that is placed by
//! asking (macOS, Linux, and Windows before the first key) sits off the caret
//! while the zoom is not 100%.

mod forward;
mod platform;
mod units;
mod window;

use gpui_kit::{App, Window};
use std::sync::atomic::{AtomicU16, Ordering};

pub(crate) use platform::platform;

pub(crate) const MIN: u16 = 10;
pub(crate) const MAX: u16 = 200;
pub(crate) const STEP: u16 = 10;
pub(crate) const DEFAULT: u16 = 90;

/// The percentage every window of this process is drawn at.
static PERCENT: AtomicU16 = AtomicU16::new(DEFAULT);

/// The nearest step inside the range.
pub(crate) fn snap(percent: u16) -> u16 {
    (percent.clamp(MIN, MAX) + STEP / 2) / STEP * STEP
}

/// A saved percentage. Earlier builds offered 85, 115 and 125, which move to
/// the nearest step; anything unreadable or out of range falls back to 90%.
pub(crate) fn parse(value: &str) -> u16 {
    value
        .parse::<u16>()
        .ok()
        .filter(|percent| (MIN..=MAX).contains(percent))
        .map_or(DEFAULT, snap)
}

/// App pixels to system pixels: 1.5 at 150%.
pub(crate) fn factor() -> f32 {
    f32::from(PERCENT.load(Ordering::Relaxed)) / 100.
}

/// Set the zoom that windows opened from now on start with.
pub(crate) fn set(percent: u16) {
    PERCENT.store(snap(percent), Ordering::Relaxed);
}

/// Zoom this window, now and in the windows opened later.
pub(crate) fn apply(percent: u16, window: &mut Window, cx: &mut App) {
    set(percent);
    // The window reads its size and scale again. Deferred, because the views
    // watching for that are usually the ones asking for the zoom.
    window.defer(cx, |window, cx| window.bounds_changed(cx));
}

/// The desktop application on this system's zoomable platform.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn application() -> gpui_kit::Application {
    gpui_kit::Application::with_platform(platform(gpui_kit::platform::current_platform(false)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_percentages_land_on_a_step() {
        assert_eq!(parse("10"), 10);
        assert_eq!(parse("200"), 200);
        assert_eq!(parse("85"), 90);
        assert_eq!(parse("115"), 120);
        assert_eq!(parse("130"), 130);
        for bad in ["", "0", "9", "201", "999", "-10", "big"] {
            assert_eq!(parse(bad), DEFAULT, "{bad}");
        }
    }
}
