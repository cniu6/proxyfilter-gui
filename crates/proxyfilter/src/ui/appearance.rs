//! Appearance resolution, frosted system backdrops, DWM frame attributes
//! and root-surface transparency for Mica / Acrylic glass on Windows 11.
use super::palette;
use super::prefs::{BackdropChoice, ThemeChoice};
use super::typography;
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::{
    px, relative, transparent_black, App, Context, Div, IntoElement, Render, Stateful,
    StyleRefinement, Styled, Window, WindowAppearance, WindowBackgroundAppearance,
};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU8, Ordering};
#[cfg(windows)]
use std::sync::OnceLock;

/// Shared flags checked by `palette` and `ProductSurface::style` so translucent
/// glass cards and transparent `Root` stay synchronized with the active window.
static BACKDROP_ACTIVE: AtomicBool = AtomicBool::new(false);
static ACRYLIC_ACTIVE: AtomicBool = AtomicBool::new(false);
/// Persisted interface scale factor (percent) read by `ProductSurface::prepare`.
static UI_SCALE_PCT: AtomicU16 = AtomicU16::new(100);
/// Tracks the last platform appearance override pushed to GPUI so repeated
/// `follow_system` updates never re-trigger AppKit appearance KVO loops.
static PLATFORM_APPEARANCE: AtomicU8 = AtomicU8::new(0);

pub(super) fn backdrop_active() -> bool {
    BACKDROP_ACTIVE.load(Ordering::Relaxed)
}

pub(super) fn acrylic_active() -> bool {
    ACRYLIC_ACTIVE.load(Ordering::Relaxed)
}

#[cfg(windows)]
pub(crate) fn os_build() -> Option<u32> {
    use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(info: *mut OSVERSIONINFOW) -> i32;
    }
    static BUILD: OnceLock<Option<u32>> = OnceLock::new();
    *BUILD.get_or_init(|| {
        let mut info = OSVERSIONINFOW {
            dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
            ..Default::default()
        };
        // SAFETY: `dwOSVersionInfoSize` matches `OSVERSIONINFOW` and `RtlGetVersion` returns NTSTATUS >= 0 on success.
        let status = unsafe { RtlGetVersion(&mut info) };
        (status >= 0).then_some(info.dwBuildNumber)
    })
}

#[cfg(not(windows))]
pub(crate) fn os_build() -> Option<u32> {
    None
}

/// Windows 11 22H2 (build 22621+) introduces `DWMWA_SYSTEMBACKDROP_TYPE`
/// (Mica, Mica Alt and Desktop Acrylic). Build 22000 leaves transparent swapchains unfilled.
pub(crate) fn supports_system_backdrop() -> bool {
    os_build().is_some_and(|build| build >= 22621)
}

/// Windows 10 1809–2004/22H2 (17763..22000) and Windows 11 22H2+ (22621+)
/// support blur/acrylic; build 22000 leaves transparent swapchains unfilled.
/// macOS supports native `NSVisualEffectView` window blur via GPUI.
pub(crate) fn supports_acrylic_blur() -> bool {
    crate::core::os_is("macos")
        || os_build().is_some_and(|build| (17763..22000).contains(&build) || build >= 22621)
}

/// Resolve `Auto` cleanly according to OS capabilities and runtime environment
/// (RDP, software renderer, missing compositor, or OS Reduce Transparency).
pub(crate) fn resolve_backdrop(choice: BackdropChoice) -> BackdropChoice {
    resolve_backdrop_for(
        choice,
        supports_system_backdrop(),
        supports_acrylic_blur(),
        super::render_env::low_overhead(),
        super::render_env::current().reduce_transparency,
    )
}

fn resolve_backdrop_for(
    choice: BackdropChoice,
    system_backdrop: bool,
    acrylic_blur: bool,
    low_overhead: bool,
    reduce_transparency: bool,
) -> BackdropChoice {
    match choice {
        BackdropChoice::Auto => {
            if !low_overhead && system_backdrop {
                BackdropChoice::Mica
            } else {
                BackdropChoice::Solid
            }
        }
        BackdropChoice::Mica | BackdropChoice::MicaAlt => {
            if system_backdrop {
                choice
            } else {
                BackdropChoice::Solid
            }
        }
        BackdropChoice::Acrylic => {
            if crate::core::os_is("macos") && reduce_transparency {
                BackdropChoice::Solid
            } else if system_backdrop || acrylic_blur {
                BackdropChoice::Acrylic
            } else {
                BackdropChoice::Solid
            }
        }
        BackdropChoice::Solid => BackdropChoice::Solid,
    }
}

/// Whether this platform exposes any non-solid system window material choice.
pub(crate) fn materials_configurable() -> bool {
    supports_system_backdrop() || supports_acrylic_blur()
}

/// Platform-appropriate description for the window material row.
pub(crate) fn backdrop_summary() -> &'static str {
    use crate::i18n::settings as tr;
    if crate::core::os_is("macos") {
        tr::backdrop_summary_macos()
    } else {
        tr::backdrop_summary()
    }
}

/// Capability-filtered backdrop material options shared by Welcome and Settings.
pub(crate) fn backdrop_options(include_mica_alt: bool) -> Vec<(BackdropChoice, &'static str)> {
    use crate::i18n::{settings as tr, shell};
    let mut out = vec![(BackdropChoice::Auto, tr::backdrop_auto())];
    if supports_system_backdrop() {
        out.push((BackdropChoice::Mica, tr::backdrop_mica()));
        if include_mica_alt {
            out.push((BackdropChoice::MicaAlt, tr::backdrop_mica_alt()));
        }
        out.push((BackdropChoice::Acrylic, tr::backdrop_acrylic()));
    } else if supports_acrylic_blur() {
        if crate::core::os_is("macos") {
            out[0].1 = shell::theme_auto();
            out.push((BackdropChoice::Acrylic, tr::backdrop_blur()));
        } else {
            out[0].1 = shell::theme_auto();
            out.push((BackdropChoice::Acrylic, tr::backdrop_acrylic()));
        }
    } else {
        // Without DWM/AppKit materials "Auto" is just the opaque default; naming Mica
        // would describe a Windows-only effect.
        out[0].1 = shell::theme_auto();
    }
    out.push((BackdropChoice::Solid, tr::backdrop_solid()));
    out
}

/// Map the requested material to GPUI's `WindowBackgroundAppearance` and record
/// which surfaces have to be translucent.
pub(crate) fn window_background(choice: BackdropChoice) -> WindowBackgroundAppearance {
    let resolved = resolve_backdrop(choice);
    BACKDROP_ACTIVE.store(resolved != BackdropChoice::Solid, Ordering::Relaxed);
    ACRYLIC_ACTIVE.store(resolved == BackdropChoice::Acrylic, Ordering::Relaxed);
    window_background_for(resolved, supports_system_backdrop())
}

/// With DWM system backdrops (Windows 11 22H2+) Acrylic must not become `Blurred`:
/// GPUI maps that to the Windows 10 accent policy, which fights
/// `DWMWA_SYSTEMBACKDROP_TYPE` and flashes black. The renderer only tells `Opaque`
/// from the rest, so `MicaBackdrop` stands in and `apply_backdrop` sets the material.
fn window_background_for(
    resolved: BackdropChoice,
    system_backdrop: bool,
) -> WindowBackgroundAppearance {
    match resolved {
        BackdropChoice::Mica => WindowBackgroundAppearance::MicaBackdrop,
        BackdropChoice::MicaAlt => WindowBackgroundAppearance::MicaAltBackdrop,
        BackdropChoice::Acrylic if system_backdrop => WindowBackgroundAppearance::MicaBackdrop,
        BackdropChoice::Acrylic => WindowBackgroundAppearance::Blurred,
        BackdropChoice::Auto | BackdropChoice::Solid => WindowBackgroundAppearance::Opaque,
    }
}

/// Whether GPUI has to be told about a material change. With DWM system backdrops
/// only opaque <-> translucent matters to it (clear color and text smoothing);
/// everywhere else GPUI applies the material itself.
fn gpui_background_changes(system_backdrop: bool, was_active: bool, now_active: bool) -> bool {
    !system_backdrop || was_active != now_active
}

/// Apply backdrop live to an existing window.
pub(crate) fn apply_backdrop(window: &Window, choice: BackdropChoice, cx: &mut App) {
    // GPUI already applied the previous value: at window creation or in the last call here.
    let was_active = backdrop_active();
    let background = window_background(choice);
    if gpui_background_changes(supports_system_backdrop(), was_active, backdrop_active()) {
        window.set_background_appearance(background);
    }
    #[cfg(windows)]
    if supports_system_backdrop() {
        set_system_backdrop(window, resolve_backdrop(choice));
    }
    palette::apply(cx);
}

/// Pick the DWM material on Windows 11 22H2+
/// (None = 1, Mica = 2, Acrylic = 3, Mica Alt = 4).
#[cfg(windows)]
fn set_system_backdrop(window: &Window, resolved: BackdropChoice) {
    use windows_sys::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMSBT_TABBEDWINDOW,
        DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE,
    };
    let Some(hwnd) = win32_hwnd(window) else {
        return;
    };
    let value = match resolved {
        BackdropChoice::Mica => DWMSBT_MAINWINDOW,
        BackdropChoice::MicaAlt => DWMSBT_TABBEDWINDOW,
        BackdropChoice::Acrylic => DWMSBT_TRANSIENTWINDOW,
        BackdropChoice::Auto | BackdropChoice::Solid => DWMSBT_NONE,
    };
    // SAFETY: `hwnd` belongs to this window and `value` is a 4-byte `DWM_SYSTEMBACKDROP_TYPE`.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE as u32,
            (&value as *const i32).cast(),
            4,
        );
    }
}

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

/// Synchronize the native platform appearance override when switching between
/// System, Light and Dark so macOS native frames, menus and blur match the app.
fn sync_platform_appearance(choice: ThemeChoice, cx: &App) {
    let (slot, target) = match choice {
        ThemeChoice::System => (1u8, None),
        ThemeChoice::Light => (2u8, Some(WindowAppearance::Light)),
        ThemeChoice::Dark => (3u8, Some(WindowAppearance::Dark)),
    };
    if PLATFORM_APPEARANCE.swap(slot, Ordering::Relaxed) != slot {
        cx.set_window_appearance(target);
    }
}

/// Switch the global theme and re-apply the project palette.
pub(crate) fn apply(choice: ThemeChoice, window: Option<&mut Window>, cx: &mut App) -> bool {
    sync_platform_appearance(choice, cx);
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

/// Apply interface zoom (`ui_scale` percent) via GPUI root `rem_size`.
pub(crate) fn apply_scale(scale: u16, window: &mut Window, _cx: &mut App) {
    UI_SCALE_PCT.store(scale, Ordering::Relaxed);
    window.set_rem_size(px(16. * f32::from(scale) / 100.));
}

/// Pin or unpin the window above standard windows.
#[cfg(windows)]
pub(crate) fn always_on_top(window: &Window, on: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    };
    let Some(hwnd) = win32_hwnd(window) else {
        return;
    };
    let after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
    // SAFETY: `SetWindowPos` moves z-order only (`SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE`).
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            after,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// macOS floats the window above normal level while pinned.
#[cfg(target_os = "macos")]
pub(crate) fn always_on_top(window: &Window, on: bool) {
    use objc2_app_kit::{NSFloatingWindowLevel, NSNormalWindowLevel};
    if let Some(ns) = crate::system::ns_window_of(window) {
        ns.setLevel(if on {
            NSFloatingWindowLevel
        } else {
            NSNormalWindowLevel
        });
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn always_on_top(window: &Window, on: bool) {
    if let Some(hwnd) = crate::system::hwnd_of(window) {
        crate::system::set_window_above(hwnd, on);
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub(crate) fn always_on_top(_: &Window, _: bool) {}

/// Match the native DWM titlebar caption polarity and ask for Windows 11 rounded corners.
#[cfg(windows)]
pub(crate) fn frame(window: &Window, dark: bool) {
    use windows_sys::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
        DWMWCP_ROUND,
    };
    let Some(hwnd) = win32_hwnd(window) else {
        return;
    };
    let build = os_build().unwrap_or(0);
    let dark: i32 = i32::from(dark);
    let corners = DWMWCP_ROUND;
    // SAFETY: `hwnd` belongs to this window and both attributes expect 4-byte integers.
    unsafe {
        // DWMWA_USE_IMMERSIVE_DARK_MODE (20) is supported on build 18985+.
        if build >= 18985 {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                (&dark as *const i32).cast(),
                4,
            );
        }
        // Rounded window corners exist on Windows 11 (build 22000+).
        if build >= 22000 {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                (&corners as *const i32).cast(),
                4,
            );
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn frame(_: &Window, _: bool) {}

/// Bind the embedded multi-size product `.ico` resource to the HWND for
/// crisp taskbar, Alt+Tab, and Snap Layout icons.
#[cfg(windows)]
pub(crate) fn apply_window_icon(window: &Window) {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, LoadImageW, SendMessageW, ICON_BIG, ICON_SMALL, IMAGE_ICON,
        LR_DEFAULTCOLOR, LR_SHARED, SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON, WM_SETICON,
    };
    let Some(hwnd) = win32_hwnd(window) else {
        return;
    };
    // SAFETY: Resource ID `1` is linked via `build.rs` when `rc.exe` embeds `icon.ico`.
    unsafe {
        let module = GetModuleHandleW(std::ptr::null());
        let big_w = GetSystemMetrics(SM_CXICON).max(32);
        let big_h = GetSystemMetrics(SM_CYICON).max(32);
        let sm_w = GetSystemMetrics(SM_CXSMICON).max(16);
        let sm_h = GetSystemMetrics(SM_CYSMICON).max(16);
        // Win32 MAKEINTRESOURCEW(1) expects integer atom 1 cast to PCWSTR.
        #[allow(clippy::manual_dangling_ptr)]
        let icon_res = 1usize as *const u16;
        let flags = LR_DEFAULTCOLOR | LR_SHARED;
        let big = LoadImageW(module, icon_res, IMAGE_ICON, big_w, big_h, flags);
        if !big.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, big as isize);
        }
        let small = LoadImageW(module, icon_res, IMAGE_ICON, sm_w, sm_h, flags);
        if !small.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, small as isize);
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn apply_window_icon(_: &Window) {}

#[cfg(windows)]
pub(super) fn win32_hwnd(window: &Window) -> Option<*mut core::ffi::c_void> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(win32) => Some(win32.hwnd.get() as *mut core::ffi::c_void),
        _ => None,
    }
}

/// The sidebar stays on the left in every language. The component library would
/// otherwise mirror its own controls on a Hebrew or Arabic system while the
/// application's rows stay as written.
pub(crate) fn keep_left_to_right(cx: &mut App) {
    gpui_kit::base::LayoutDirection::Ltr.set_global(cx);
}

/// Register the root surface plugin before opening any window so GPUI's `Root`
/// shares our font stack and drops its opaque background whenever Mica/Acrylic is active.
pub(crate) fn install_surface(cx: &mut App) {
    gpui_kit::base::Root::register_plugin(cx, |_, _| ProductSurface);
}

struct ProductSurface;

impl Render for ProductSurface {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui_kit::div()
    }
}

impl gpui_kit::base::RootPlugin for ProductSurface {
    fn prepare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        palette::keep_scrollbars(cx);
        let scale = f32::from(UI_SCALE_PCT.load(Ordering::Relaxed));
        window.set_rem_size(px(16. * scale / 100.));
    }

    fn style(&self, surface: &mut Stateful<Div>, _: &mut Window, _: &mut App) {
        let font = typography::font();
        surface.text_style().font_fallbacks = font.fallbacks;
        surface.text_style().font_features = Some(font.features);
        surface.text_style().line_height = Some(relative(1.4));
        if backdrop_active() {
            use gpui_kit::Refineable;
            surface
                .style()
                .refine(&StyleRefinement::default().bg(transparent_black()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_backdrop_respects_os_capabilities_and_low_overhead() {
        // Normal Win11 22H2+ keeps Mica for Auto.
        assert_eq!(
            resolve_backdrop_for(BackdropChoice::Auto, true, true, false, false),
            BackdropChoice::Mica
        );
        // Low-overhead environments (RDP / software GPU / no compositor / reduce transparency)
        // fall back Auto -> Solid without removing explicit user choices on Windows.
        assert_eq!(
            resolve_backdrop_for(BackdropChoice::Auto, true, true, true, false),
            BackdropChoice::Solid
        );
        assert_eq!(
            resolve_backdrop_for(BackdropChoice::Mica, true, true, true, false),
            BackdropChoice::Mica
        );
        // Win10 / Win11 21H2 (22000) / Linux without system backdrop resolves Auto -> Solid.
        assert_eq!(
            resolve_backdrop_for(BackdropChoice::Auto, false, true, false, false),
            BackdropChoice::Solid
        );
        assert_eq!(
            resolve_backdrop_for(BackdropChoice::Mica, false, false, false, false),
            BackdropChoice::Solid
        );
        assert_eq!(
            resolve_backdrop_for(BackdropChoice::Acrylic, false, false, false, false),
            BackdropChoice::Solid
        );
        #[cfg(target_os = "macos")]
        assert_eq!(
            resolve_backdrop_for(BackdropChoice::Acrylic, false, true, true, true),
            BackdropChoice::Solid
        );
    }

    #[test]
    fn system_backdrops_never_use_the_legacy_blur() {
        use BackdropChoice::{Acrylic, Mica, MicaAlt, Solid};
        for choice in [Mica, MicaAlt, Acrylic] {
            let background = window_background_for(choice, true);
            assert_ne!(background, WindowBackgroundAppearance::Blurred);
            assert_ne!(background, WindowBackgroundAppearance::Opaque);
        }
        assert_eq!(
            window_background_for(Solid, true),
            WindowBackgroundAppearance::Opaque
        );
        // Windows 10 and macOS have no other way to get the blur.
        assert_eq!(
            window_background_for(Acrylic, false),
            WindowBackgroundAppearance::Blurred
        );
    }

    #[test]
    fn gpui_only_hears_about_opacity_changes_with_system_backdrops() {
        assert!(!gpui_background_changes(true, true, true));
        assert!(gpui_background_changes(true, false, true));
        assert!(gpui_background_changes(true, true, false));
        assert!(gpui_background_changes(false, true, true));
    }
}
