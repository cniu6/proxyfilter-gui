//! A browser tab has no system tray.

use std::path::Path;
use std::sync::mpsc::Sender;

pub(crate) fn instance_tag(_: &Path) -> String {
    String::new()
}

/// Shown as on the computer that runs the program, so Settings reads the same.
pub(crate) fn tray_supported() -> bool {
    crate::core::host().tray
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TrayEvent {
    Show(Option<String>),
    Hide,
    #[allow(dead_code)]
    RestartGui,
    Exit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum TrayStatus {
    Running,
    #[default]
    Idle,
    Degraded,
}

#[derive(Debug, Clone)]
pub(crate) struct TrayLabels {
    pub tip: &'static str,
    pub open: &'static str,
    pub hide: &'static str,
    #[allow(dead_code)]
    pub restart_gui: &'static str,
    pub exit: &'static str,
}

pub(crate) struct TrayHandle;

impl TrayHandle {
    pub(crate) fn spawn(_: TrayLabels, _: String, _: Sender<TrayEvent>) -> Option<Self> {
        None
    }
    pub(crate) fn visual(&self) -> bool {
        false
    }
    pub(crate) fn update_labels(&self, _: TrayLabels) {}
    pub(crate) fn update_status(&self, _: TrayStatus) {}
    pub(crate) fn repaint(&self) {}
}

pub(crate) fn register_show_signal(_: Sender<TrayEvent>) {}
