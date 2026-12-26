//! The web console's page: the desktop window's own code, compiled for a
//! browser. What the desktop reads from this computer comes over the console's
//! calls instead.
#![cfg(target_arch = "wasm32")]

#[path = "../../proxyfilter/src/i18n/mod.rs"]
mod i18n;
// `problem` has child files, which only resolve from inside its own folder.
#[path = "../../proxyfilter/src"]
mod shared {
    pub(crate) mod problem;
}
pub(crate) use shared::problem;
#[path = "../../proxyfilter/src/format.rs"]
mod format;
#[path = "../../proxyfilter/src/ui/mod.rs"]
mod ui;

mod core;
#[path = "../../proxyfilter/src/elevation.rs"]
mod elevation;
mod kit_icons;
mod remote;
mod service;
mod system;
mod tray;
mod web;

pub(crate) const VERSION: &str = env!("PF_DISPLAY_VERSION");

/// The canvas fills the browser window, so there is nothing to place.
pub(crate) fn main_window_options(
    prefs: &ui::prefs::UiPrefs,
    _: &gpui_kit::App,
) -> gpui_kit::WindowOptions {
    gpui_kit::WindowOptions {
        window_background: ui::appearance::window_background(prefs.backdrop),
        ..gpui_kit::component::TitleBar::window_options()
    }
}
