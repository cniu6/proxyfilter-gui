//! AppKit window plumbing: NSWindow lookup, app activation and
//! hide/show without minimizing for tray residence.

/// Live `NSWindow` behind a GPUI window, resolved through its content view.
pub(crate) fn ns_window_of(
    window: &gpui_kit::Window,
) -> Option<objc2::rc::Retained<objc2_app_kit::NSWindow>> {
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(kit) = handle.as_raw() else {
        return None;
    };
    // SAFETY: GPUI keeps the NSView alive for the window's lifetime and all
    // callers run on the AppKit main thread; the borrow is synchronous only.
    let view: &NSView = unsafe { &*(kit.ns_view.as_ptr().cast::<NSView>()) };
    view.window()
}

/// Bring the application to the foreground once at launch: a CLI-spawned
/// process opens its window unfocused (grey traffic lights, buried under
/// the active app) unless the application itself is activated.
pub(crate) fn activate_app() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    if let Some(mtm) = MainThreadMarker::new() {
        #[allow(deprecated)]
        NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    }
}

pub(crate) fn hwnd_of(window: &gpui_kit::Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(kit) = handle.as_raw() else {
        return None;
    };
    Some(kit.ns_view.as_ptr() as isize)
}

/// Hide without minimizing: the window leaves the screen and the Dock keeps
/// no tile for it, matching Windows "retreat to tray".
pub(crate) fn hide_hwnd(hwnd: isize) {
    use objc2_app_kit::NSView;
    // SAFETY: `hwnd` carries the live NSView obtained synchronously above.
    let view: &NSView = unsafe { &*(hwnd as *const NSView) };
    if let Some(window) = view.window() {
        window.orderOut(None);
    }
}

pub(crate) fn show_hwnd(hwnd: isize) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSView};
    // makeKeyAndOrderFront cannot raise us above another active app; the
    // application itself must be activated first.
    if let Some(mtm) = MainThreadMarker::new() {
        // activate() leaves the window behind other active apps; the
        // deprecated forceful variant is the only one that lands in front.
        #[allow(deprecated)]
        NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    }
    // SAFETY: `hwnd` carries the live NSView obtained synchronously above.
    let view: &NSView = unsafe { &*(hwnd as *const NSView) };
    if let Some(window) = view.window() {
        // orderFront alone cannot bring back a Dock-minimized window.
        if window.isMiniaturized() {
            window.deminiaturize(None);
        }
        // macOS "click wallpaper to reveal desktop" shoves the frame off
        // the screen; without a Dock tile there is no user path back, so
        // clamp the frame back into the visible area before showing.
        let screen = window.screen().or_else(|| {
            objc2::MainThreadMarker::new().and_then(objc2_app_kit::NSScreen::mainScreen)
        });
        if let Some(screen) = screen {
            let frame = window.frame();
            let visible = screen.visibleFrame();
            let ix = (frame.origin.x + frame.size.width).min(visible.origin.x + visible.size.width)
                - frame.origin.x.max(visible.origin.x);
            let iy = (frame.origin.y + frame.size.height)
                .min(visible.origin.y + visible.size.height)
                - frame.origin.y.max(visible.origin.y);
            if ix < 160.0 || iy < 120.0 {
                let mut fixed = frame;
                fixed.size.width = fixed.size.width.min(visible.size.width);
                fixed.size.height = fixed.size.height.min(visible.size.height);
                fixed.origin.x = frame.origin.x.clamp(
                    visible.origin.x,
                    visible.origin.x + visible.size.width - fixed.size.width,
                );
                fixed.origin.y = frame.origin.y.clamp(
                    visible.origin.y,
                    visible.origin.y + visible.size.height - fixed.size.height,
                );
                window.setFrame_display(fixed, true);
            }
        }
        window.orderFront(None);
    }
}

pub(crate) fn is_window_hidden_or_minimized(window: &gpui_kit::Window) -> bool {
    ns_window_of(window)
        .map(|ns| !ns.isVisible() || ns.isMiniaturized())
        .unwrap_or(false)
}
