//! macOS: the window server's on-screen list, front to back. Owner and bounds
//! need no permission; the title does (Screen Recording), so it is only shown
//! when the system already provides it and never asked for.
use super::{Frame, PickedWindow, Under};
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSEvent, NSScreen, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use std::ffi::{c_char, c_void};

type CfRef = *const c_void;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Point {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect {
    origin: Point,
    width: f64,
    height: f64,
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    static kCGWindowOwnerPID: CfRef;
    static kCGWindowLayer: CfRef;
    static kCGWindowBounds: CfRef;
    static kCGWindowName: CfRef;
    static kCGWindowAlpha: CfRef;
    fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> CfRef;
    fn CGRectMakeWithDictionaryRepresentation(dictionary: CfRef, rect: *mut Rect) -> bool;
    fn CGEventCreate(source: CfRef) -> CfRef;
    fn CGEventGetLocation(event: CfRef) -> Point;
    fn CGEventSourceKeyState(state: i32, key: u16) -> bool;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(object: CfRef);
    fn CFArrayGetCount(array: CfRef) -> isize;
    fn CFArrayGetValueAtIndex(array: CfRef, index: isize) -> CfRef;
    fn CFDictionaryGetValue(dictionary: CfRef, key: CfRef) -> CfRef;
    fn CFNumberGetValue(number: CfRef, kind: isize, out: *mut c_void) -> bool;
    fn CFStringGetCString(string: CfRef, buffer: *mut c_char, size: isize, encoding: u32) -> bool;
}

const COMBINED_SESSION_STATE: i32 = 0;
const KEY_ESCAPE: u16 = 53;
const ON_SCREEN_ONLY: u32 = 1;
const EXCLUDE_DESKTOP: u32 = 1 << 4;
const CF_NUMBER_F64: isize = 6;
const CF_UTF8: u32 = 0x0800_0100;
/// The Dock's layer. It and everything above (menu bar, status items,
/// overlays) are system chrome that covers the whole screen.
const DOCK_LAYER: f64 = 20.;
/// `NSStatusWindowLevel`: above ordinary windows, below nothing we pick.
const MARK_LEVEL: isize = 25;

/// Releases one owned Core Foundation object.
struct Owned(CfRef);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: constructed only from non-null objects this code owns.
        unsafe { CFRelease(self.0) };
    }
}

fn owned(object: CfRef) -> Option<Owned> {
    (!object.is_null()).then_some(Owned(object))
}

fn number(dictionary: CfRef, key: CfRef) -> Option<f64> {
    let mut out = 0f64;
    // SAFETY: the value is a CFNumber owned by the live dictionary; `out` is
    // the 64-bit float the type constant asks for.
    unsafe {
        let value = CFDictionaryGetValue(dictionary, key);
        (!value.is_null()
            && CFNumberGetValue(value, CF_NUMBER_F64, std::ptr::addr_of_mut!(out).cast()))
        .then_some(out)
    }
}

fn string(dictionary: CfRef, key: CfRef) -> String {
    let mut buffer = [0u8; 1024];
    // SAFETY: the buffer is valid for its length and NUL-terminated on success.
    unsafe {
        let value = CFDictionaryGetValue(dictionary, key);
        if value.is_null()
            || !CFStringGetCString(
                value,
                buffer.as_mut_ptr().cast(),
                buffer.len() as isize,
                CF_UTF8,
            )
        {
            return String::new();
        }
    }
    let end = buffer.iter().position(|b| *b == 0).unwrap_or(0);
    String::from_utf8_lossy(&buffer[..end]).into_owned()
}

fn bounds(dictionary: CfRef) -> Option<Rect> {
    let mut rect = Rect::default();
    // SAFETY: the value is the bounds dictionary owned by the live entry.
    unsafe {
        let value = CFDictionaryGetValue(dictionary, kCGWindowBounds);
        (!value.is_null() && CGRectMakeWithDictionaryRepresentation(value, &mut rect))
            .then_some(rect)
    }
}

pub(super) struct Finder {
    main: MainThreadMarker,
    app: isize,
    color: Retained<NSColor>,
    strips: Vec<Retained<NSWindow>>,
    lowered: bool,
}

impl Finder {
    pub(super) fn begin(app: isize, accent: u32) -> Option<Self> {
        let main = MainThreadMarker::new()?;
        let channel = |shift: u32| f64::from((accent >> shift) & 0xff) / 255.;
        let color =
            NSColor::colorWithSRGBRed_green_blue_alpha(channel(16), channel(8), channel(0), 1.);
        Some(Self {
            main,
            app,
            color,
            strips: Vec::new(),
            lowered: false,
        })
    }

    fn location() -> Option<Point> {
        // SAFETY: a null source is documented; the event is owned here.
        let event = owned(unsafe { CGEventCreate(std::ptr::null()) })?;
        // SAFETY: the event is alive for this call.
        Some(unsafe { CGEventGetLocation(event.0) })
    }

    pub(super) fn pointer(&self) -> Option<(i32, i32)> {
        Self::location().map(|at| (at.x as i32, at.y as i32))
    }

    pub(super) fn button_held(&self) -> bool {
        NSEvent::pressedMouseButtons() & 1 != 0
    }

    pub(super) fn escape_pressed(&self) -> bool {
        // SAFETY: only reads the session's key state.
        unsafe { CGEventSourceKeyState(COMBINED_SESSION_STATE, KEY_ESCAPE) }
    }

    fn app_window(&self) -> Option<Retained<NSWindow>> {
        // SAFETY: `app` is GPUI's live NSView and this is the main thread.
        let view: &NSView = unsafe { &*(self.app as *const NSView) };
        view.window()
    }

    pub(super) fn step_back(&mut self) {
        if let Some(window) = self.app_window() {
            window.orderBack(None);
            self.lowered = true;
        }
    }

    pub(super) fn under_pointer(&self) -> Under {
        let Some(at) = Self::location() else {
            return Under::Nothing;
        };
        // SAFETY: a plain query whose result this code owns.
        let Some(list) =
            owned(unsafe { CGWindowListCopyWindowInfo(ON_SCREEN_ONLY | EXCLUDE_DESKTOP, 0) })
        else {
            return Under::Nothing;
        };
        // SAFETY: `list` is a CFArray of CFDictionaries and stays alive; the
        // keys are constant strings of the framework.
        unsafe {
            for index in 0..CFArrayGetCount(list.0) {
                let entry = CFArrayGetValueAtIndex(list.0, index);
                let layer = number(entry, kCGWindowLayer).unwrap_or(0.);
                if !(0. ..DOCK_LAYER).contains(&layer)
                    || number(entry, kCGWindowAlpha).is_some_and(|alpha| alpha <= 0.)
                {
                    continue;
                }
                let Some(rect) = bounds(entry) else { continue };
                let inside = at.x >= rect.origin.x
                    && at.y >= rect.origin.y
                    && at.x < rect.origin.x + rect.width
                    && at.y < rect.origin.y + rect.height;
                if !inside {
                    continue;
                }
                let pid = number(entry, kCGWindowOwnerPID).unwrap_or(0.) as u32;
                if pid == std::process::id() {
                    return Under::Own;
                }
                if pid == 0 {
                    return Under::Nothing;
                }
                return Under::Window(PickedWindow {
                    pid,
                    title: string(entry, kCGWindowName),
                    frame: Frame {
                        x: rect.origin.x as i32,
                        y: rect.origin.y as i32,
                        width: rect.width as i32,
                        height: rect.height as i32,
                    },
                });
            }
        }
        Under::Nothing
    }

    fn strip(&self) -> Retained<NSWindow> {
        let rect = NSRect::new(NSPoint::new(0., 0.), NSSize::new(1., 1.));
        // SAFETY: a borderless window created on the main thread; it is not
        // released on close, so the `Retained` stays the only owner.
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(self.main),
                rect,
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        // SAFETY: only changes the ownership rule described above.
        unsafe { window.setReleasedWhenClosed(false) };
        window.setIgnoresMouseEvents(true);
        window.setHasShadow(false);
        window.setLevel(MARK_LEVEL);
        window.setBackgroundColor(Some(&self.color));
        window
    }

    pub(super) fn draw(&mut self, strips: Option<[Frame; 4]>) {
        let Some(frames) = strips else {
            for window in &self.strips {
                window.orderOut(None);
            }
            return;
        };
        // AppKit measures upwards from the bottom of the primary screen.
        let Some(height) = NSScreen::screens(self.main)
            .firstObject()
            .map(|screen| screen.frame().size.height)
        else {
            return;
        };
        while self.strips.len() < frames.len() {
            let window = self.strip();
            self.strips.push(window);
        }
        for (window, frame) in self.strips.iter().zip(frames) {
            let rect = NSRect::new(
                NSPoint::new(
                    frame.x.into(),
                    height - f64::from(frame.y) - f64::from(frame.height),
                ),
                NSSize::new(frame.width.into(), frame.height.into()),
            );
            window.setFrame_display(rect, true);
            window.orderFrontRegardless();
        }
    }
}

impl Drop for Finder {
    fn drop(&mut self) {
        for window in &self.strips {
            window.orderOut(None);
        }
        if self.lowered {
            crate::system::show_hwnd(self.app);
            if let Some(window) = self.app_window() {
                window.makeKeyAndOrderFront(None);
            }
        }
    }
}
