//! Give memory back while nobody is looking, without stopping the work that
//! has to go on in the tray.

use std::time::Duration;

use gpui_kit::*;

use super::{MainWindowState, ProxyFilterApp};

/// How often a tray-hidden or minimized app hands freed memory back again.
/// Live traffic keeps allocating, so one pass at hide time is not enough.
const IDLE_TRIM_SECS: u32 = 60;

impl ProxyFilterApp {
    /// Once a second for as long as the app runs, with or without a window.
    /// Wi-Fi reconnection and the tray status must not depend on the window,
    /// which is destroyed while the app sits in the tray.
    pub(super) fn spawn_background_ticks(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |weak, cx| {
            let mut away = 0u32;
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let mut should_trim = false;
                let tick = weak.update(cx, |app, cx| {
                    #[cfg(target_os = "linux")]
                    app.sync_portal_accent(cx);
                    #[cfg(not(target_arch = "wasm32"))]
                    if app.core.is_remote() && app.hidden_in_tray {
                        app.core
                            .record_ui_heartbeat(0, true, app.has_dirty_drafts(cx));
                    }
                    app.tick_wifi(cx);
                    app.sync_tray_status();
                    let idle = app.trim_memory && (app.hidden_in_tray || app.minimized);
                    away = if idle { away + 1 } else { 0 };
                    if away >= IDLE_TRIM_SECS {
                        away = 0;
                        should_trim = true;
                    }
                });
                if tick.is_err() {
                    break;
                }
                if should_trim {
                    cx.background_executor()
                        .spawn(async move { crate::system::trim_working_set() })
                        .await;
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
        state.on_window_destroy(placement);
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
                let environment = cx.graphical_environment()?;
                let no_windows = cx.windows().is_empty();
                let started = cx
                    .default_global::<MainWindowState>()
                    .lifecycle
                    .start_release(app.hidden_in_tray, no_windows, environment.clone());
                if !started {
                    return None;
                }
                Some((
                    environment,
                    cx.request_windowing(WindowingRequest::Headless),
                ))
            });
            if let Ok(Some((environment, release))) = release {
                // On failure the device just stays attached; reopening
                // checks which state the platform is in.
                let _ = release.await;
                cx.update(|cx| {
                    let headless_now = cx.graphical_environment().is_none();
                    let (queued, entity) = {
                        let state = cx.default_global::<MainWindowState>();
                        let queued = state
                            .lifecycle
                            .finish_release(headless_now, Some(environment));
                        state.sync_hidden_flag();
                        (queued, state.entity.clone())
                    };
                    if let (Some(token), Some(entity)) = (queued, entity) {
                        super::reopen_main_window(entity, token, cx);
                    }
                });
            }
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            let should_trim = weak
                .update(cx, |app, _| app.hidden_in_tray)
                .unwrap_or(false);
            if should_trim {
                cx.background_executor()
                    .spawn(async move { crate::system::trim_working_set() })
                    .await;
            }
        })
        .detach();
    }
}

/// Pure state transitions for tray window destruction, headless release, and reopen.
#[derive(Default, Debug)]
pub(super) struct TrayWindowLifecycle<E> {
    pub(super) hidden_window: bool,
    pub(super) released: Option<E>,
    pub(super) opening: bool,
    releasing: bool,
    pending_reopen: Option<Option<String>>,
}

impl<E: Clone> TrayWindowLifecycle<E> {
    pub(super) fn on_destroy(&mut self) {
        self.hidden_window = true;
    }

    pub(super) fn start_release(
        &mut self,
        hidden_in_tray: bool,
        no_windows: bool,
        _env: E,
    ) -> bool {
        if !(hidden_in_tray && no_windows && !self.opening && !self.releasing) {
            return false;
        }
        self.releasing = true;
        true
    }

    pub(super) fn finish_release(
        &mut self,
        headless_now: bool,
        env: Option<E>,
    ) -> Option<Option<String>> {
        self.releasing = false;
        if headless_now {
            if let Some(env) = env {
                self.released = Some(env);
            }
        }
        self.pending_reopen.take()
    }

    pub(super) fn begin_reopen(
        &mut self,
        token: Option<String>,
        has_live_env: bool,
    ) -> Option<Option<E>> {
        if self.releasing {
            self.pending_reopen = Some(token);
            return None;
        }
        if std::mem::replace(&mut self.opening, true) {
            return None;
        }
        let reattach = if has_live_env {
            self.released = None;
            None
        } else {
            self.released.take()
        };
        Some(reattach)
    }

    pub(super) fn on_reattach_failed(&mut self, env: E) {
        self.released = Some(env);
        self.opening = false;
        self.hidden_window = true;
    }

    pub(super) fn finish_window_open(&mut self, ok: bool, still_hidden_in_tray: bool) {
        self.opening = false;
        self.hidden_window = if ok { still_hidden_in_tray } else { true };
    }
}

#[cfg(test)]
mod tests {
    use super::TrayWindowLifecycle;

    #[test]
    fn repro_tray_reopen_during_headless_release_preserves_env_and_keeps_hidden_until_open() {
        let mut s = TrayWindowLifecycle::<&'static str>::default();
        s.on_destroy();
        assert!(s.hidden_window);

        // Headless release begins while `has_live_env` is still true.
        assert!(s.start_release(true, true, "wayland-display"));

        // User clicks tray icon BEFORE `request_windowing(Headless).await` completes:
        // `has_live_env` is still true during the in-flight release!
        let step = s.begin_reopen(Some("tok-1".into()), true);
        // Must NOT open immediately while release is in flight, and must NOT drop `"wayland-display"`!
        assert!(
            step.is_none(),
            "reopen during in-flight headless release must wait for release completion"
        );

        // Headless release finishes (`headless_now = true`): queued reopen token returns and env is saved!
        let queued = s.finish_release(true, Some("wayland-display"));
        assert_eq!(queued, Some(Some("tok-1".into())));
        assert_eq!(s.released, Some("wayland-display"));

        // Now reopen runs against the headless app (`has_live_env = false`), reattaching `"wayland-display"`.
        assert_eq!(
            s.begin_reopen(queued.flatten(), false),
            Some(Some("wayland-display"))
        );
        // And `hidden_window` must remain true until `finish_window_open(true, ...)` succeeds,
        // so `on_window_closed` cannot call `cx.quit()` if `open_window` fails mid-flight!
        assert!(s.hidden_window);
        s.finish_window_open(false, true);
        assert!(s.hidden_window);
    }
}
