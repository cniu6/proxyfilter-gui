//! Pure state machine tracking GUI child liveness, hang transitions, exit
//! intents, and trayless crash-loop bounds without spawning processes.
use super::protocol::{GuiExitIntent, GuiHeartbeat};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub(crate) const STARTUP_GRACE: Duration = Duration::from_secs(8);
pub(crate) const HEARTBEAT_STALE: Duration = Duration::from_secs(8);
pub(crate) const WIN32_HUNG_GRACE: Duration = Duration::from_secs(5);
pub(crate) const SHOW_ACK_TIMEOUT: Duration = Duration::from_millis(1500);
pub(crate) const QUIT_GRACE: Duration = Duration::from_millis(1500);
const CRASH_LOOP_WINDOW: Duration = Duration::from_secs(60);
const MAX_TRAYLESS_RESTARTS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChildExitAction {
    /// Clean close-to-tray exit; Host + tray keep running quietly.
    StayInTray,
    /// User asked to exit the whole program or hand off to an elevated copy.
    ShutdownHost,
    /// Unexpected exit with a visual tray: record fault, notify user, stay alive.
    NotifyCrashAndStay,
    /// Unexpected exit with no visual tray: respawn up to the crash-loop limit.
    Relaunch,
}

#[derive(Debug, Default)]
pub(crate) struct SupervisorState {
    spawned_at: Option<Instant>,
    last_heartbeat_at: Option<Instant>,
    last_ui_tick: u64,
    last_ui_progress_at: Option<Instant>,
    hwnd_hung_since: Option<Instant>,
    hung_reported: bool,
    exit_intent: Option<GuiExitIntent>,
    crash_times: VecDeque<Instant>,
    last_hwnd: isize,
    last_hidden: bool,
}

impl SupervisorState {
    pub(crate) fn on_spawned(&mut self, now: Instant) {
        self.spawned_at = Some(now);
        self.last_heartbeat_at = None;
        self.last_ui_tick = 0;
        self.last_ui_progress_at = Some(now);
        self.hwnd_hung_since = None;
        self.hung_reported = false;
        self.exit_intent = None;
        self.last_hwnd = 0;
        self.last_hidden = false;
    }

    pub(crate) fn set_exit_intent(&mut self, intent: GuiExitIntent) {
        self.exit_intent = Some(intent);
    }

    pub(crate) fn on_heartbeat(&mut self, now: Instant, hb: GuiHeartbeat, hwnd_hung: bool) {
        self.last_heartbeat_at = Some(now);
        self.last_hwnd = hb.hwnd;
        self.last_hidden = hb.hidden_in_tray;
        if hb.ui_tick_seq != self.last_ui_tick {
            self.last_ui_tick = hb.ui_tick_seq;
            self.last_ui_progress_at = Some(now);
            self.hung_reported = false;
        }
        if hwnd_hung {
            self.hwnd_hung_since.get_or_insert(now);
        } else {
            self.hwnd_hung_since = None;
        }
    }

    pub(crate) fn last_hwnd(&self) -> isize {
        self.last_hwnd
    }

    pub(crate) fn is_hidden(&self) -> bool {
        self.last_hidden
    }

    /// True while a freshly spawned GUI child is still within its startup grace
    /// window and has not yet emitted its first foreground tick.
    pub(crate) fn is_starting(&self, now: Instant) -> bool {
        self.last_ui_tick == 0
            && self
                .spawned_at
                .is_some_and(|spawned| now.saturating_duration_since(spawned) < STARTUP_GRACE)
    }

    /// True if the GUI is currently unresponsive by either stalled foreground
    /// tick progress or sustained Win32 `IsHungAppWindow`.
    pub(crate) fn is_hung(&self, now: Instant) -> bool {
        let Some(spawned) = self.spawned_at else {
            return false;
        };
        if now.saturating_duration_since(spawned) < STARTUP_GRACE {
            return false;
        }
        let win32_hung = self
            .hwnd_hung_since
            .is_some_and(|since| now.saturating_duration_since(since) >= WIN32_HUNG_GRACE);
        if win32_hung {
            return true;
        }
        let progress_at = self.last_ui_progress_at.unwrap_or(spawned);
        now.saturating_duration_since(progress_at) >= HEARTBEAT_STALE
    }

    /// Returns `true` exactly once when entering a hang episode.
    pub(crate) fn check_hang_transition(&mut self, now: Instant) -> bool {
        if self.is_hung(now) && !self.hung_reported {
            self.hung_reported = true;
            true
        } else {
            false
        }
    }

    pub(crate) fn on_child_exited(
        &mut self,
        now: Instant,
        has_visual_tray: bool,
    ) -> ChildExitAction {
        let intent = self.exit_intent.take();
        self.spawned_at = None;
        self.last_heartbeat_at = None;
        self.hwnd_hung_since = None;
        self.hung_reported = false;
        self.last_hwnd = 0;
        self.last_hidden = false;
        match intent {
            Some(GuiExitIntent::HideToTray) => ChildExitAction::StayInTray,
            Some(GuiExitIntent::ExitApp | GuiExitIntent::ElevationHandoff) => {
                ChildExitAction::ShutdownHost
            }
            Some(GuiExitIntent::GraphicsInitFailed) => {
                if has_visual_tray {
                    ChildExitAction::NotifyCrashAndStay
                } else {
                    ChildExitAction::ShutdownHost
                }
            }
            None => {
                if has_visual_tray {
                    ChildExitAction::NotifyCrashAndStay
                } else {
                    while let Some(&front) = self.crash_times.front() {
                        if now.saturating_duration_since(front) >= CRASH_LOOP_WINDOW {
                            self.crash_times.pop_front();
                        } else {
                            break;
                        }
                    }
                    if self.crash_times.len() < MAX_TRAYLESS_RESTARTS {
                        self.crash_times.push_back(now);
                        ChildExitAction::Relaunch
                    } else {
                        ChildExitAction::ShutdownHost
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unexpected_crash_notifies_and_keeps_host_with_tray_or_caps_without_tray() {
        let t0 = Instant::now();
        let mut s = SupervisorState::default();
        s.on_spawned(t0);
        assert_eq!(
            s.on_child_exited(t0 + Duration::from_secs(5), true),
            ChildExitAction::NotifyCrashAndStay
        );

        // Without a visual tray: up to 3 automatic relaunches within 60s, then shutdown.
        for i in 0..MAX_TRAYLESS_RESTARTS {
            s.on_spawned(t0 + Duration::from_secs(i as u64));
            assert_eq!(
                s.on_child_exited(t0 + Duration::from_secs(i as u64 + 1), false),
                ChildExitAction::Relaunch
            );
        }
        s.on_spawned(t0 + Duration::from_secs(10));
        assert_eq!(
            s.on_child_exited(t0 + Duration::from_secs(11), false),
            ChildExitAction::ShutdownHost
        );
    }

    #[test]
    fn clean_intents_route_to_expected_host_action() {
        let t0 = Instant::now();
        let mut s = SupervisorState::default();
        s.on_spawned(t0);
        s.set_exit_intent(GuiExitIntent::HideToTray);
        assert_eq!(s.on_child_exited(t0, true), ChildExitAction::StayInTray);

        for intent in [GuiExitIntent::ExitApp, GuiExitIntent::ElevationHandoff] {
            s.on_spawned(t0);
            s.set_exit_intent(intent);
            assert_eq!(s.on_child_exited(t0, true), ChildExitAction::ShutdownHost);
        }
    }

    #[test]
    fn hang_detector_fires_once_and_clears_when_ui_tick_resumes() {
        let t0 = Instant::now();
        let mut s = SupervisorState::default();
        s.on_spawned(t0);
        // Inside startup grace: never hung.
        assert!(!s.check_hang_transition(t0 + Duration::from_secs(3)));
        // Past stale threshold without any UI tick increment: fires exactly once.
        assert!(s.check_hang_transition(t0 + Duration::from_secs(9)));
        assert!(!s.check_hang_transition(t0 + Duration::from_secs(15)));
        // Foreground tick advances -> clears hang state.
        s.on_heartbeat(
            t0 + Duration::from_secs(16),
            GuiHeartbeat {
                ui_tick_seq: 1,
                hwnd: 123,
                hidden_in_tray: false,
                has_dirty_drafts: false,
            },
            false,
        );
        assert!(!s.is_hung(t0 + Duration::from_secs(17)));
        assert!(!s.check_hang_transition(t0 + Duration::from_secs(17)));
        // Win32 IsHungAppWindow sustained for 5s also triggers transition.
        s.on_heartbeat(
            t0 + Duration::from_secs(18),
            GuiHeartbeat {
                ui_tick_seq: 2,
                hwnd: 123,
                hidden_in_tray: false,
                has_dirty_drafts: false,
            },
            true,
        );
        assert!(!s.check_hang_transition(t0 + Duration::from_secs(21)));
        assert!(s.check_hang_transition(t0 + Duration::from_secs(24)));
    }
}
