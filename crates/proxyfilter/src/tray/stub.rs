//! Desktops without a tray implementation (Linux and others): the interface
//! reports honestly that minimizing to tray is unsupported instead of
//! pretending a tray exists.
use super::{TrayEvent, TrayLabels, TrayStatus};
use std::path::Path;
use std::sync::mpsc;

pub(crate) struct TrayHandle;

impl TrayHandle {
    pub(crate) fn spawn(_: TrayLabels, _: String, _: mpsc::Sender<TrayEvent>) -> Option<Self> {
        None
    }
    pub(crate) fn visual(&self) -> bool {
        false
    }

    #[allow(dead_code)]
    pub(crate) fn wait_initial_visual(&self, _timeout: std::time::Duration) -> bool {
        self.visual()
    }

    pub(crate) fn update_labels(&self, _: TrayLabels) {}
    pub(crate) fn update_status(&self, _: TrayStatus) {}
    pub(crate) fn set_tip(&self, _: Option<&str>) {}
    pub(crate) fn notify_balloon(&self, _: &str, _: &str) {}
    pub(crate) fn repaint(&self) {}
}

pub(crate) fn wake_existing(_: &Path) -> bool {
    false
}
