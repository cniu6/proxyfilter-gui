//! Desktop lifecycle: Windows tray icon integration, minimize-to-tray memory
//! reclaim, live appearance/backdrop switches, always-on-top pin and SCM actions.
#[cfg(windows)]
use super::views::settings::ServiceOp;
use super::{appearance, prefs::BackdropChoice, ProxyFilterApp};
use crate::i18n::{settings as settings_tr, shell as shell_tr};
#[cfg(windows)]
use crate::problem::Problem;
#[cfg(windows)]
use crate::service::ServiceError;
use crate::tray::{TrayEvent, TrayHandle, TrayLabels, TrayStatus};
use gpui_kit::*;
use proxyfilter_engine::EngineStatus;
use std::time::Duration;

impl ProxyFilterApp {
    pub(super) fn tray_labels() -> TrayLabels {
        TrayLabels {
            tip: "ProxyFilterGUI",
            open: shell_tr::tray_open(),
            hide: shell_tr::tray_hide(),
            exit: shell_tr::tray_exit(),
        }
    }

    pub(super) fn spawn_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !crate::tray::tray_supported() {
            return;
        }
        let tag = crate::tray::instance_tag(&self.core.data_dir);
        let (event_tx, rx) = std::sync::mpsc::channel();
        let Some(handle) = TrayHandle::spawn(Self::tray_labels(), tag, event_tx.clone()) else {
            return;
        };
        // Dock-icon and relaunch reopen pings surface the window through the
        // same drain loop as tray clicks.
        crate::tray::register_show_signal(event_tx);
        self.tray = Some(handle);

        // Drain the mpsc channel gently without waking GPUI while idle in tray.
        cx.spawn_in(window, async move |weak, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let mut events = Vec::new();
            let mut disconnected = false;
            loop {
                match rx.try_recv() {
                    Ok(ev) => events.push(ev),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
            if !events.is_empty()
                && weak
                    .update_in(cx, |app, window, cx| {
                        for ev in events {
                            app.handle_tray_event(ev, window, cx);
                        }
                    })
                    .is_err()
            {
                break;
            }
            if disconnected {
                break;
            }
        })
        .detach();
    }

    pub(super) fn handle_tray_event(
        &mut self,
        event: TrayEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TrayEvent::Show => self.restore_from_tray(window, cx),
            TrayEvent::Hide => self.enter_tray(window, cx),
            TrayEvent::Exit => self.exit_application(window, cx),
        }
    }

    pub(super) fn sync_tray_labels(&self) {
        if let Some(tray) = &self.tray {
            tray.update_labels(Self::tray_labels());
        }
    }

    pub(super) fn sync_tray_status(&mut self) {
        let next = match self.core.engine_status() {
            EngineStatus::Running => TrayStatus::Running,
            EngineStatus::Degraded => TrayStatus::Degraded,
            EngineStatus::StubReady | EngineStatus::Stopped => TrayStatus::Idle,
        };
        if self.last_tray_status != Some(next) {
            self.last_tray_status = Some(next);
            if let Some(tray) = &self.tray {
                tray.update_status(next);
            }
        }
    }

    pub(super) fn enter_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tray.is_none() {
            window.minimize_window();
            return;
        }
        self.hidden_in_tray = true;
        self.interfaces = None;
        self.rule_screen.clear_pickers();
        if let Some(hwnd) = crate::system::hwnd_of(window) {
            crate::system::hide_hwnd(hwnd);
        }
        if self.trim_memory {
            crate::system::trim_working_set();
            self.schedule_trim(Duration::from_millis(500), cx);
        }
        cx.notify();
    }

    pub(crate) fn restore_from_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hidden_in_tray = false;
        if let Some(hwnd) = crate::system::hwnd_of(window) {
            crate::system::show_hwnd(hwnd);
        }
        let dark = appearance::is_dark(self.theme, Some(window), cx);
        appearance::frame(window, dark);
        appearance::apply_backdrop(window, self.backdrop, cx);
        appearance::always_on_top(window, self.always_on_top);
        window.activate_window();
        if self.busy().is_none() {
            self.snapshot = self.core.telemetry.snapshot(64);
        }
        cx.notify();
    }

    pub(in crate::ui) fn exit_application(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.exiting = true;
        self.save_ui_prefs();
        self.tray = None;
        window.remove_window();
        cx.quit();
    }

    pub(in crate::ui) fn hide_to_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.enter_tray(window, cx);
    }

    pub(in crate::ui) fn set_backdrop(
        &mut self,
        choice: BackdropChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.backdrop == choice {
            return;
        }
        self.backdrop = choice;
        self.save_ui_prefs();
        appearance::apply_backdrop(window, choice, cx);
        let dark = appearance::is_dark(self.theme, Some(window), cx);
        appearance::frame(window, dark);
        self.message(settings_tr::saved());
        cx.refresh_windows();
        cx.notify();
    }

    pub(in crate::ui) fn set_animations(&mut self, enabled: bool) {
        if self.animations == enabled {
            return;
        }
        self.animations = enabled;
        super::sync_animations(enabled);
        self.save_ui_prefs();
    }

    pub(in crate::ui) fn set_close_to_tray(&mut self, enabled: bool) {
        if self.close_to_tray == enabled {
            return;
        }
        self.close_to_tray = enabled;
        self.save_ui_prefs();
    }

    pub(in crate::ui) fn set_ui_scale(
        &mut self,
        scale: u16,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ui_scale == scale {
            return;
        }
        self.ui_scale = scale;
        self.save_ui_prefs();
        appearance::apply_scale(scale, window, cx);
        self.message(settings_tr::saved());
        cx.notify();
    }

    pub(in crate::ui) fn toggle_always_on_top(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.always_on_top = !self.always_on_top;
        self.save_ui_prefs();
        appearance::always_on_top(window, self.always_on_top);
        cx.notify();
    }

    pub(in crate::ui) fn refresh_service_state(&mut self) {
        self.elevated = crate::system::is_elevated();
        self.service_state = crate::service::query_status();
    }

    #[cfg(windows)]
    pub(in crate::ui) fn service_action(
        &mut self,
        op: ServiceOp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.service_pending {
            return;
        }
        self.service_pending = true;
        let data_dir = self.core.data_dir.clone();
        let task = cx.background_executor().spawn(async move {
            let result = match op {
                ServiceOp::Install => crate::service::install(&data_dir),
                ServiceOp::Start => crate::service::start(),
                ServiceOp::Stop => crate::service::stop(),
                ServiceOp::Uninstall => crate::service::uninstall(),
            };
            let state = crate::service::query_status();
            (result, state)
        });
        cx.spawn_in(window, async move |weak, cx| {
            let (result, state) = task.await;
            let _ = weak.update_in(cx, |app, _window, cx| {
                app.service_pending = false;
                app.service_state = state;
                app.elevated = crate::system::is_elevated();
                match result {
                    Ok(()) => app.message(settings_tr::saved()),
                    Err(ServiceError::AccessDenied) => {
                        app.problem(
                            &Problem::new(settings_tr::service_admin_required, "PF5303").into(),
                        );
                    }
                    Err(ServiceError::Io(err)) => {
                        let problem = Problem::from_error(&anyhow::Error::new(err))
                            .or(Problem::new(settings_tr::service_failed, "PF5304"));
                        app.problem(&problem.into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
