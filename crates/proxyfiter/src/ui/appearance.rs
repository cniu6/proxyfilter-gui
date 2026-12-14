//! Appearance resolution plus the native Windows frame that matches it.
//! `ThemeChoice::System` is app-owned because the kit only knows light/dark.
use super::palette;
use super::prefs::ThemeChoice;
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::{App, Window, WindowAppearance};

fn dark_appearance(appearance: WindowAppearance) -> bool {
    matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

/// Resolve the effective mode without mutating the global theme.
pub(super) fn is_dark(choice: ThemeChoice, window: Option<&Window>, cx: &App) -> bool {
    match choice {
        ThemeChoice::Light => false,
        ThemeChoice::Dark => true,
        ThemeChoice::System => dark_appearance(
            window
                .map(Window::appearance)
                .unwrap_or_else(|| cx.window_appearance()),
        ),
    }
}

/// Switch the global theme and re-apply the project palette. Returns the
/// effective dark state so the native title bar can follow in the same frame.
pub(crate) fn apply(choice: ThemeChoice, window: Option<&mut Window>, cx: &mut App) -> bool {
    let dark = match choice {
        ThemeChoice::Light => {
            Theme::change(ThemeMode::Light, window, cx);
            false
        }
        ThemeChoice::Dark => {
            Theme::change(ThemeMode::Dark, window, cx);
            true
        }
        ThemeChoice::System => {
            let appearance = window
                .as_ref()
                .map(|window| window.appearance())
                .unwrap_or_else(|| cx.window_appearance());
            Theme::change(appearance, window, cx);
            dark_appearance(appearance)
        }
    };
    palette::apply(cx);
    dark
}

/// Follow the OS appearance while the preference is `System`.
pub(super) fn follow_system(window: &mut Window, cx: &mut App) -> bool {
    apply(ThemeChoice::System, Some(window), cx)
}

/// Match the native caption to the app theme and ask DWM for rounded corners.
/// Older Windows builds simply ignore the attributes.
#[cfg(windows)]
pub(crate) fn frame(window: &Window, dark: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
        DWMWCP_ROUND,
    };

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let hwnd = win32.hwnd.get() as *mut core::ffi::c_void;
    let dark: i32 = i32::from(dark);
    let corners = DWMWCP_ROUND;
    // SAFETY: the handle belongs to this window and both attributes copy a
    // four-byte integer, which is the documented size for these attributes.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&dark as *const i32).cast(),
            4,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&corners as *const i32).cast(),
            4,
        );
    }
}

#[cfg(not(windows))]
pub(crate) fn frame(_: &Window, _: bool) {}
