//! A page cannot see other programs' windows, so pointing at one is not
//! offered in the browser.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Frame {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PickedWindow {
    pub pid: u32,
    pub title: String,
    pub frame: Frame,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Under {
    Own,
    Nothing,
    Window(PickedWindow),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Availability {
    Ready,
    Wayland,
}

pub(crate) fn availability(_: &gpui_kit::Window) -> Availability {
    Availability::Wayland
}

pub(crate) struct Finder;

impl Finder {
    pub(crate) fn begin(_: &gpui_kit::Window, _: u32) -> Option<Self> {
        None
    }
    pub(crate) fn dragging(&mut self) -> bool {
        false
    }
    pub(crate) fn under_pointer(&self) -> Under {
        Under::Nothing
    }
    pub(crate) fn button_held(&self) -> bool {
        false
    }
    pub(crate) fn escape_pressed(&self) -> bool {
        false
    }
    pub(crate) fn mark(&mut self, _: Option<Frame>) {}
}
