//! Give memory back while nobody is looking, without stopping the work that
//! has to go on in the tray.

use std::time::Duration;

use gpui_kit::*;

use super::{MainWindowState, ProxyFilterApp};

/// How often a tray-hidden or minimized app hands freed memory back again.
/// Live traffic keeps allocating, so one pass at hide time is not enough.
const IDLE_TRIM_SECS: u32 = 60;

/// Explicit transition state coordinating Headless release and Windowed reopen
/// so a tray click mid-release never drops `GraphicalEnvironment`.
#[derive(Debug, PartialEq, Eq)]
enum WindowingPhase<T = Option<String>> {
    Idle,
    Releasing { reopen_requested: Option<T> },
    Opening,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ReopenAction<E, T = Option<String>> {
    Busy,
    Queued,
    ReattachAndOpen { env: E, token: T },
    OpenNow { token: T },
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ReleaseOutcome<E, T = Option<String>> {
    Done,
    ReattachAndOpen { env: E, token: T },
    OpenNow { token: T },
}

/// Pure state machine owned by `MainWindowState` to serialize tray hide/reopen
/// transitions across async `request_windowing` and `open_then` steps.
pub(super) struct TrayWindowing<E, T = Option<String>> {
    pub(super) hidden_window: bool,
    released: Option<E>,
    phase: WindowingPhase<T>,
}

impl<E, T> Default for TrayWindowing<E, T> {
    fn default() -> Self {
        Self {
            hidden_window: false,
            released: None,
            phase: WindowingPhase::Idle,
        }
    }
}

impl<E, T> TrayWindowing<E, T> {
    pub(super) fn mark_hidden(&mut self) {
        self.hidden_window = true;
    }

    /// Keep the event loop alive with zero windows while hidden in the tray or
    /// transitioning out of it.
    pub(super) fn keep_alive_without_window(&self) -> bool {
        self.hidden_window || !matches!(self.phase, WindowingPhase::Idle)
    }

    /// Enter `Releasing` only from an idle hidden state with no saved handle yet.
    pub(super) fn begin_release(&mut self) -> bool {
        if !self.hidden_window
            || !matches!(self.phase, WindowingPhase::Idle)
            || self.released.is_some()
        {
            return false;
        }
        self.phase = WindowingPhase::Releasing {
            reopen_requested: None,
        };
        true
    }

    /// Complete `WindowingRequest::Headless`. Stores `env` only once the
    /// platform actually transitioned to headless, then immediately honors any
    /// reopen request that arrived mid-release.
    pub(super) fn finish_release(
        &mut self,
        env: E,
        result: Result<(), ()>,
        graphics_missing: bool,
        exiting: bool,
    ) -> ReleaseOutcome<E, T> {
        let reopen_requested = match std::mem::replace(&mut self.phase, WindowingPhase::Idle) {
            WindowingPhase::Releasing { reopen_requested } => reopen_requested,
            other => {
                self.phase = other;
                return ReleaseOutcome::Done;
            }
        };
        if result.is_ok() || graphics_missing {
            self.released = Some(env);
        }
        if exiting {
            return ReleaseOutcome::Done;
        }
        let Some(token) = reopen_requested else {
            return ReleaseOutcome::Done;
        };
        self.phase = WindowingPhase::Opening;
        if let Some(env) = self.released.take() {
            ReleaseOutcome::ReattachAndOpen { env, token }
        } else {
            ReleaseOutcome::OpenNow { token }
        }
    }

    /// Handle a tray-show request. Mid-release clicks queue behind the active
    /// `Headless` transition instead of discarding the display connection.
    pub(super) fn request_reopen(
        &mut self,
        token: T,
        graphics_missing: bool,
    ) -> ReopenAction<E, T> {
        match &mut self.phase {
            WindowingPhase::Opening => ReopenAction::Busy,
            WindowingPhase::Releasing { reopen_requested } => {
                *reopen_requested = Some(token);
                ReopenAction::Queued
            }
            WindowingPhase::Idle => {
                self.phase = WindowingPhase::Opening;
                let released = self.released.take();
                if let Some(env) = released.filter(|_| graphics_missing) {
                    ReopenAction::ReattachAndOpen { env, token }
                } else {
                    ReopenAction::OpenNow { token }
                }
            }
        }
    }

    /// Reattach failed: keep the released environment so the next tray click
    /// can retry.
    pub(super) fn finish_reattach_err(&mut self, env: E) {
        self.released = Some(env);
        self.phase = WindowingPhase::Idle;
        self.hidden_window = true;
    }

    /// Finish `open_then`: only clear `hidden_window` once window creation
    /// succeeded and the window is still open.
    pub(super) fn finish_open(&mut self, ok: bool, window_still_open: bool) {
        self.phase = WindowingPhase::Idle;
        self.hidden_window = !(ok && window_still_open);
    }
}

impl ProxyFilterApp {
    /// Once a second for as long as the app runs, with or without a window.
    /// Wi-Fi reconnection and the tray status must not depend on the window,
    /// which is destroyed while the app sits in the tray.
    pub(super) fn spawn_background_ticks(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |weak, cx| {
            let mut away = 0u32;
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let tick = weak.update(cx, |app, cx| {
                    #[cfg(target_os = "linux")]
                    app.sync_portal_accent(cx);
                    app.tick_wifi(cx);
                    app.sync_tray_status();
                    let idle = app.trim_memory && (app.hidden_in_tray || app.minimized);
                    away = if idle { away + 1 } else { 0 };
                    if away >= IDLE_TRIM_SECS {
                        away = 0;
                        crate::system::trim_working_set();
                    }
                });
                if tick.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Destroy the window behind the tray icon. The entity stays, so drafts,
    /// selection and scroll positions come back with the next window.
    ///
    /// With memory release on, the graphics device goes too: that is where
    /// most of the committed memory of an idle window lives.
    pub(super) fn destroy_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_ui_prefs();
        let placement = (window.window_bounds(), window.display(cx).map(|d| d.id()));
        let state = cx.default_global::<MainWindowState>();
        state.windowing.mark_hidden();
        state.placement = Some(placement);
        window.remove_window();
        if !self.trim_memory {
            return;
        }
        super::app_icons::release_images();
        cx.spawn(async move |weak, cx| {
            // The window is torn down after the current update returns.
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let release = weak.update(cx, |app, cx| {
                let closed = app.hidden_in_tray && !app.exiting && cx.windows().is_empty();
                if !closed {
                    return None;
                }
                let environment = cx.graphical_environment()?;
                if !cx
                    .default_global::<MainWindowState>()
                    .windowing
                    .begin_release()
                {
                    return None;
                }
                Some((
                    environment,
                    cx.request_windowing(WindowingRequest::Headless),
                ))
            });
            if let Ok(Some((environment, release))) = release {
                let released = release.await.map_err(|_| ());
                let reopened = cx.update(|cx| {
                    let entity = weak.upgrade();
                    let exiting = entity.as_ref().is_none_or(|e| e.read(cx).exiting);
                    let graphics_missing = cx.graphical_environment().is_none();
                    let outcome = cx
                        .default_global::<MainWindowState>()
                        .windowing
                        .finish_release(environment, released, graphics_missing, exiting);
                    match (outcome, entity) {
                        (ReleaseOutcome::ReattachAndOpen { env, token }, Some(entity)) => {
                            super::reattach_and_open(entity, env, token, cx);
                            true
                        }
                        (ReleaseOutcome::OpenNow { token }, Some(entity)) => {
                            super::open_hidden_window(entity, token, cx);
                            true
                        }
                        _ => false,
                    }
                });
                if reopened {
                    return;
                }
            }
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            let _ = weak.update(cx, |app, _| {
                if app.hidden_in_tray {
                    crate::system::trim_working_set();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{ReleaseOutcome, ReopenAction, TrayWindowing};

    #[test]
    fn normal_hide_release_reattach_and_open_clears_hidden_only_after_success() {
        let mut state = TrayWindowing::<&'static str, Option<&'static str>>::default();
        assert!(!state.keep_alive_without_window());

        state.mark_hidden();
        assert!(state.keep_alive_without_window());
        assert!(state.begin_release());
        assert!(!state.begin_release());

        let outcome = state.finish_release("env-1", Ok(()), true, false);
        assert_eq!(outcome, ReleaseOutcome::Done);
        assert!(state.keep_alive_without_window());

        let action = state.request_reopen(Some("tok"), true);
        assert_eq!(
            action,
            ReopenAction::ReattachAndOpen {
                env: "env-1",
                token: Some("tok"),
            }
        );
        // Still kept alive while opening so a failed open cannot trigger cx.quit().
        assert!(state.keep_alive_without_window());
        assert_eq!(state.request_reopen(None, true), ReopenAction::Busy);

        state.finish_open(true, true);
        assert!(!state.hidden_window);
        assert!(!state.keep_alive_without_window());
    }

    #[test]
    fn reopen_during_release_queues_and_restores_instead_of_dropping_environment() {
        let mut state = TrayWindowing::<&'static str, Option<&'static str>>::default();
        state.mark_hidden();
        assert!(state.begin_release());

        // Tray clicks arrive while graphics are still attached mid-release.
        assert_eq!(
            state.request_reopen(Some("first"), false),
            ReopenAction::Queued
        );
        assert_eq!(
            state.request_reopen(Some("second"), false),
            ReopenAction::Queued
        );

        // Once Headless release completes, the saved environment is immediately
        // handed back to reattach instead of stranding the app in Headless.
        let outcome = state.finish_release("env-1", Ok(()), true, false);
        assert_eq!(
            outcome,
            ReleaseOutcome::ReattachAndOpen {
                env: "env-1",
                token: Some("second"),
            }
        );
        assert!(state.keep_alive_without_window());

        // If reattach fails, the environment is preserved for the next tray click.
        state.finish_reattach_err("env-1");
        assert!(state.hidden_window);
        assert_eq!(
            state.request_reopen(Some("retry"), true),
            ReopenAction::ReattachAndOpen {
                env: "env-1",
                token: Some("retry"),
            }
        );
    }

    #[test]
    fn failed_release_does_not_store_env_and_still_honors_queued_reopen() {
        let mut state = TrayWindowing::<&'static str, Option<&'static str>>::default();
        state.mark_hidden();
        assert!(state.begin_release());
        assert_eq!(
            state.request_reopen(Some("tok"), false),
            ReopenAction::Queued
        );

        let outcome = state.finish_release("env-1", Err(()), false, false);
        assert_eq!(outcome, ReleaseOutcome::OpenNow { token: Some("tok") });

        // Failed open keeps hidden_window true so the user can retry from tray.
        state.finish_open(false, false);
        assert!(state.hidden_window);
        assert!(state.keep_alive_without_window());
        assert_eq!(
            state.request_reopen(Some("again"), false),
            ReopenAction::OpenNow {
                token: Some("again"),
            }
        );
    }

    #[test]
    fn exiting_suppresses_queued_reopen_after_release() {
        let mut state = TrayWindowing::<&'static str, Option<&'static str>>::default();
        state.mark_hidden();
        assert!(state.begin_release());
        assert_eq!(
            state.request_reopen(Some("tok"), false),
            ReopenAction::Queued
        );
        assert_eq!(
            state.finish_release("env-1", Ok(()), true, true),
            ReleaseOutcome::Done
        );
    }
}
