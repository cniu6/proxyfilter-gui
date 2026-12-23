//! Find the program behind a window the user points at.
//!
//! The rule editor's program picker uses the gesture task managers know:
//! press a button, drag onto a window, release. While the button is held the
//! window under the pointer gets a frame, so it is clear what will be picked.
//! Nothing is clicked, focused or changed in the other program.
//!
//! Windows, macOS and X11 can say which process owns the window under the
//! pointer. Wayland deliberately cannot: a client neither learns where the
//! pointer is outside its own surface nor which windows others have open.
//! [`availability`] reports that instead of offering a button that never works.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod win32;
#[cfg(target_os = "linux")]
mod x11;

#[cfg(target_os = "macos")]
use macos as imp;
#[cfg(windows)]
use win32 as imp;
#[cfg(target_os = "linux")]
use x11 as imp;

/// A rectangle in the coordinates the system reports windows in: physical
/// pixels on Windows and X11, points from the top left corner on macOS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Frame {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// The window under the pointer and the process that owns it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PickedWindow {
    pub pid: u32,
    /// Empty when the window has no title or the system withholds it.
    pub title: String,
    pub frame: Frame,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Under {
    /// One of this application's own windows.
    Own,
    /// The desktop, or a window whose owner cannot be identified.
    Nothing,
    Window(PickedWindow),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Availability {
    Ready,
    /// A native Wayland session hides other programs' windows.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Wayland,
}

/// Whether windows can be pointed at from where this window lives.
pub(crate) fn availability(window: &gpui_kit::Window) -> Availability {
    #[cfg(target_os = "linux")]
    if super::is_wayland_window(window) {
        return Availability::Wayland;
    }
    let _ = window;
    Availability::Ready
}

/// Thickness of the frame drawn around the target window.
const MARK: i32 = 4;

/// The four strips that frame `frame`. They sit inside its edges so a
/// maximised window still shows all four.
fn strips(frame: Frame) -> [Frame; 4] {
    let Frame {
        x,
        y,
        width,
        height,
    } = frame;
    let line = MARK.min(width / 2).min(height / 2).max(1);
    let side = (height - 2 * line).max(1);
    [
        Frame {
            x,
            y,
            width,
            height: line,
        },
        Frame {
            x,
            y: y + height - line,
            width,
            height: line,
        },
        Frame {
            x,
            y: y + line,
            width: line,
            height: side,
        },
        Frame {
            x: x + width - line,
            y: y + line,
            width: line,
            height: side,
        },
    ]
}

/// One drag from press to release. Dropping it removes the frame and brings
/// the application window back.
pub(crate) struct Finder {
    imp: imp::Finder,
    start: Option<(i32, i32)>,
    moving: bool,
    marked: Option<Frame>,
}

/// Pointer travel before a press counts as a drag rather than a click.
const DRAG_SLOP: i32 = 8;

impl Finder {
    /// `accent` is the frame's colour as `0xRRGGBB`.
    pub(crate) fn begin(window: &gpui_kit::Window, accent: u32) -> Option<Self> {
        let imp = imp::Finder::begin(super::hwnd_of(window)?, accent)?;
        let start = imp.pointer();
        Some(Self {
            imp,
            start,
            moving: false,
            marked: None,
        })
    }

    /// Whether the pointer has left the button far enough to be a drag. The
    /// first time it does, our window steps behind the others so that it does
    /// not cover what the user wants to point at.
    pub(crate) fn dragging(&mut self) -> bool {
        if !self.moving {
            if let (Some((x0, y0)), Some((x, y))) = (self.start, self.imp.pointer()) {
                if (x - x0).abs().max((y - y0).abs()) >= DRAG_SLOP {
                    self.moving = true;
                    self.imp.step_back();
                }
            }
        }
        self.moving
    }

    pub(crate) fn under_pointer(&self) -> Under {
        self.imp.under_pointer()
    }

    /// The release can be lost, for example to a lock screen. Polling the
    /// button keeps the drag from hanging around afterwards.
    pub(crate) fn button_held(&self) -> bool {
        self.imp.button_held()
    }

    /// Escape gives the drag up. Our window may have lost the keyboard when it
    /// stepped back, so the key is read directly.
    pub(crate) fn escape_pressed(&self) -> bool {
        self.imp.escape_pressed()
    }

    /// Frame a window, or remove the frame.
    pub(crate) fn mark(&mut self, frame: Option<Frame>) {
        let frame = frame.filter(|f| f.width > 0 && f.height > 0);
        if self.marked == frame {
            return;
        }
        self.marked = frame;
        self.imp.draw(frame.map(strips));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_frame_stays_inside_the_window_and_covers_every_edge() {
        let frame = Frame {
            x: -10,
            y: 20,
            width: 300,
            height: 200,
        };
        let [top, bottom, left, right] = strips(frame);
        assert_eq!((top.x, top.y, top.width, top.height), (-10, 20, 300, MARK));
        assert_eq!(bottom.y + bottom.height, 220);
        assert_eq!(left.x, -10);
        assert_eq!(right.x + right.width, 290);
        assert_eq!(left.y, top.y + top.height);
        assert_eq!(left.y + left.height, bottom.y);
    }

    #[test]
    fn a_tiny_window_still_gets_valid_strips() {
        for strip in strips(Frame {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        }) {
            assert!(strip.width >= 1 && strip.height >= 1);
        }
    }
}
