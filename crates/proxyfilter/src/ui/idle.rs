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
        state.hidden_window = true;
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
                let closed = app.hidden_in_tray
                    && cx.windows().is_empty()
                    && !cx.default_global::<MainWindowState>().opening;
                if !closed {
                    return None;
                }
                let environment = cx.graphical_environment()?;
                cx.default_global::<MainWindowState>().released = Some(environment);
                Some(cx.request_windowing(WindowingRequest::Headless))
            });
            if let Ok(Some(release)) = release {
                // On failure the device just stays attached; reopening
                // checks which state the platform is in.
                let _ = release.await;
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
