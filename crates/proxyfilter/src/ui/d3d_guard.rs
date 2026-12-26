//! Native fallback dialog when DirectX 11 / DXGI fails to initialize.
//!
//! Release builds on Windows enable `windows_subsystem = "windows"`, so a
//! `panic!` inside GPUI's Windows platform (`failed to initialize graphics`) or an `Err`
//! from `open_window()` (`DirectXRenderer::new()`) would otherwise exit with
//! no visible message. This guard catches graphics-init panics and `PF1107`
//! window-creation failures and shows a single actionable `MessageBoxW`.

use crate::problem::Problem;
use anyhow::Result;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};

static DIALOG_SHOWN: AtomicBool = AtomicBool::new(false);

/// Match panic messages raised by GPUI's Windows platform / D3D11 / DXGI setup.
pub(crate) fn is_graphics_init_error(message: &str) -> bool {
    const PATTERNS: &[&[&str]] = &[
        // GPUI's own wrapper; the cause behind it need not name Direct3D.
        &["failed", "to", "initialize", "graphics"],
        &["failed", "to", "initialize", "directx"],
        &["creating", "directx"],
        &["directx"],
        &["direct3d"],
        &["d3d11"],
        &["dxgi"],
        &["structuredbuffer"],
    ];
    let lower = message.to_ascii_lowercase();
    PATTERNS
        .iter()
        .any(|parts| lower.contains(&parts.join(" ")))
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        String::new()
    }
}

/// Show the localized graphics initialization error dialog at most once.
pub(crate) fn show_graphics_error_dialog() {
    if DIALOG_SHOWN.swap(true, Ordering::AcqRel) {
        return;
    }
    let title = crate::i18n::cli::graphics_error_title();
    let body = crate::i18n::cli::graphics_error_body();
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            MessageBoxW, MB_ICONERROR, MB_OK, MB_SETFOREGROUND,
        };
        let wide_title = crate::wide(title);
        let wide_body = crate::wide(&body);
        // SAFETY: Both buffers are NUL-terminated UTF-16 slices live for the call.
        unsafe {
            let _ = MessageBoxW(
                std::ptr::null_mut(),
                wide_body.as_ptr(),
                wide_title.as_ptr(),
                MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
            );
        }
    }
    #[cfg(not(windows))]
    {
        eprintln!("{title}\n{body}");
    }
}

/// Run the desktop event loop, converting DirectX/DXGI initialization panics
/// into a visible Win32 error dialog + `PF1107` while resuming all other panics.
pub(crate) fn run_with_graphics_guard<F: FnOnce()>(f: F) -> Result<()> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(()) => Ok(()),
        Err(payload) => {
            let msg = panic_message(&*payload);
            if is_graphics_init_error(&msg) {
                show_graphics_error_dialog();
                Err(anyhow::Error::new(Problem::new(
                    crate::i18n::cli::window_error,
                    "PF1107",
                )))
            } else {
                resume_unwind(payload);
            }
        }
    }
}

/// When `open_window()` returns `PF1107` (for example `DirectXRenderer::new()`
/// failed), show the native dialog on Windows GUI builds where stderr is hidden.
pub(crate) fn notify_window_error(error: &anyhow::Error) {
    if crate::core::os_is("windows") && Problem::from_error(error).code() == "PF1107" {
        show_graphics_error_dialog();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{self, Locale};

    #[test]
    fn detects_directx_and_dxgi_init_panics() {
        assert!(is_graphics_init_error(
            "failed to initialize DirectX: Getting DXGI adapter"
        ));
        assert!(is_graphics_init_error(
            "Creating DirectX renderer failed: D3D11"
        ));
        assert!(is_graphics_init_error(
            "Required feature StructuredBuffer is not supported by GPU/driver"
        ));
        assert!(is_graphics_init_error(
            "failed to initialize graphics: Creating devices: no suitable adapter"
        ));
        assert!(!is_graphics_init_error("index out of bounds"));
        assert!(!is_graphics_init_error("broken config file"));
    }

    #[test]
    fn graphics_error_copy_is_localized_in_every_locale() {
        for locale in Locale::ALL {
            i18n::with_locale(locale, || {
                let title = i18n::cli::graphics_error_title();
                let body = i18n::cli::graphics_error_body();
                assert!(title.contains("PF1107"), "{locale:?}: {title}");
                assert!(body.contains("DirectX 11"), "{locale:?}: {body}");
                assert!(body.contains("--headless"), "{locale:?}: {body}");
                assert!(body.contains("--service"), "{locale:?}: {body}");
            });
        }
    }

    #[test]
    fn run_with_graphics_guard_passes_ok_and_resumes_unrelated_panic() {
        assert!(run_with_graphics_guard(|| ()).is_ok());
        let caught = std::panic::catch_unwind(|| {
            let _ = run_with_graphics_guard(|| panic!("unrelated logic bug"));
        });
        assert!(caught.is_err());
        let msg = panic_message(&*caught.unwrap_err());
        assert_eq!(msg, "unrelated logic bug");
    }

    #[test]
    fn notify_window_error_ignores_non_pf1107_errors() {
        let before = DIALOG_SHOWN.load(Ordering::Acquire);
        let other = anyhow::Error::new(Problem::new(crate::i18n::cli::window_error, "PF9999"));
        notify_window_error(&other);
        assert_eq!(DIALOG_SHOWN.load(Ordering::Acquire), before);
    }
}
