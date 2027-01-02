//! Desktop lifecycle: Windows tray icon integration, minimize-to-tray memory
//! reclaim, live appearance/backdrop switches, always-on-top pin and SCM actions.
use super::views::engines::console::{InstallConsole, Outcome};
use super::views::engines::{switch_after_install, Fix};
use super::{
    appearance, prefs, prefs::AccentChoice, prefs::BackdropChoice, zoom, Confirm, NavTab,
    ProxyFilterApp, ToolTab,
};
use crate::elevation::{self, ElevationModal, ElevationTarget};
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
use crate::elevation::{ChildState, ElevationPhase, UacLaunchOutcome};
use crate::i18n::{engines as eng_tr, settings as settings_tr, shell as shell_tr};
use crate::problem::Problem;
use crate::service::{BootStart, ServiceState};
use crate::tray::{TrayEvent, TrayHandle, TrayLabels, TrayStatus};
use gpui_kit::*;
use proxyfilter_engine::{EngineStatus, NdisStage};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// How often the install view takes what has been printed.
const INSTALL_POLL: Duration = Duration::from_millis(200);

fn lock(output: &Mutex<Vec<u8>>) -> MutexGuard<'_, Vec<u8>> {
    output.lock().unwrap_or_else(PoisonError::into_inner)
}

fn stage_words(stage: NdisStage) -> &'static str {
    match stage {
        NdisStage::Verifying => eng_tr::ndis_stage_verify(),
        NdisStage::Installing => eng_tr::ndis_stage_install(),
        NdisStage::Network => eng_tr::ndis_stage_network(),
        NdisStage::Starting => eng_tr::ndis_stage_start(),
    }
}

/// Keep a manual service refresh visible long enough to show the spin even
/// when the service manager query returns immediately.
const SERVICE_REFRESH_MIN_MS: Duration = Duration::from_millis(450);

impl ProxyFilterApp {
    pub(super) fn tray_labels() -> TrayLabels {
        TrayLabels {
            tip: "ProxyFilterGUI",
            open: shell_tr::tray_open(),
            hide: shell_tr::tray_hide(),
            restart_gui: "",
            exit: shell_tr::tray_exit(),
        }
    }

    /// Re-register window-scoped observers and periodic work after the
    /// preserved content entity is mounted into a replacement window.
    pub(super) fn attach_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let appearance_weak = cx.entity().downgrade();
        self._appearance_observer = Some(window.observe_window_appearance(move |window, cx| {
            let _ = appearance_weak.update(cx, |app, cx| {
                if let Some(tray) = &app.tray {
                    tray.repaint();
                }
                if app.theme != prefs::ThemeChoice::System {
                    return;
                }
                app.ripple_epoch = app.ripple_epoch.wrapping_add(1);
                app.end_ripple(window);
                let dark = appearance::follow_system(window, cx);
                appearance::frame(window, dark);
                cx.notify();
            });
        }));
        self._activation_observer =
            Some(cx.observe_window_activation(window, |app, window, cx| {
                if window.is_window_active() {
                    app.hidden_in_tray = false;
                    #[cfg(target_arch = "wasm32")]
                    app.core.request_poll();
                    app.take_snapshot();
                    cx.notify();
                } else {
                    app.schedule_trim(Duration::from_secs(4), cx);
                }
            }));
        let app_entity = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let Some(entity) = app_entity.upgrade() else {
                return true;
            };
            entity.update(cx, |app, cx| app.close_window_or_tray(window, cx))
        });
        let mut unfocused_ticks = 0u8;
        cx.spawn_in(window, async move |weak, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            if weak
                .update_in(cx, |app, window, cx| {
                    // Emit UI-thread heartbeat even while minimized or hidden in tray.
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        let hwnd = crate::system::hwnd_of(window).unwrap_or(0);
                        let dirty = app.has_dirty_drafts(cx);
                        app.core
                            .record_ui_heartbeat(hwnd, app.hidden_in_tray, dirty);
                    }
                    // Stay quiet while minimized or hidden in tray so CPU stays ~0% and memory trimmed.
                    let now_minimized = crate::system::is_window_hidden_or_minimized(window);
                    if now_minimized && !app.minimized {
                        app.clear_hover_holds();
                    }
                    app.minimized = now_minimized;
                    if app.hidden_in_tray || app.minimized {
                        return;
                    }
                    // On remote/software renderers, cut unfocused repaints from 1 Hz to 0.25 Hz;
                    // core sampling continues independently and focus restores immediate updates.
                    if super::render_env::low_overhead() && !window.is_window_active() {
                        unfocused_ticks = unfocused_ticks.wrapping_add(1);
                        if !unfocused_ticks.is_multiple_of(4) {
                            return;
                        }
                    } else {
                        unfocused_ticks = 0;
                    }
                    // Rows keep their places while the pointer rests on them.
                    app.hold_tables(window, cx);
                    // On wasm32, the unified mirror poll loop owns snapshot refreshes and redraws.
                    let due = if cfg!(target_arch = "wasm32") {
                        false
                    } else {
                        app.refresh_due(window)
                    };
                    if app.busy().is_none() {
                        if due {
                            app.take_snapshot();
                        }
                        app.profiles_cache.poll(&app.core, cx);
                        if app.active_tab == NavTab::Tools && app.tool_tab == ToolTab::Sockets {
                            app.tick_port_lookup(window, cx);
                        }
                        if due && app.active_tab == NavTab::Connections {
                            app.retain_connections(cx);
                        }
                    }
                    if app.pending_service_refresh {
                        app.pending_service_refresh = false;
                        app.refresh_service_state_async_silent(cx);
                    }
                    let crash_scan = app.pending_crash_scan;
                    if crash_scan {
                        app.pending_crash_scan = false;
                        app.refresh_crash_logs(cx);
                    }
                    if app.pending_interfaces_load {
                        app.pending_interfaces_load = false;
                        app.ensure_interfaces_loaded(cx);
                    }
                    let icon_updated = super::app_icons::take_updated();
                    if due || crash_scan || icon_updated {
                        cx.notify();
                    }
                })
                .is_err()
            {
                break;
            }
        })
        .detach();
    }

    /// Re-apply the palette when the desktop portal reports a new accent
    /// colour, so a change in system settings shows without a restart.
    #[cfg(target_os = "linux")]
    pub(super) fn sync_portal_accent(&mut self, cx: &mut Context<Self>) {
        let generation = crate::system::portal::generation();
        if generation != self.portal_generation {
            self.portal_generation = generation;
            super::palette::apply(cx);
            cx.notify();
        }
    }

    pub(super) fn spawn_tray(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(not(target_arch = "wasm32"))]
        if self.core.is_remote() {
            if let Some(rx) = self.core.take_control_rx() {
                cx.spawn(async move |weak, cx| loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(100))
                        .await;
                    let mut cmds = Vec::new();
                    let mut disconnected = false;
                    loop {
                        match rx.try_recv() {
                            Ok(cmd) => cmds.push(cmd),
                            Err(std::sync::mpsc::TryRecvError::Empty) => break,
                            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                disconnected = true;
                                break;
                            }
                        }
                    }
                    for cmd in cmds {
                        let seq = cmd.seq();
                        let fallback = cmd.clone();
                        let ok = weak
                            .update_in(cx, |app, window, cx| {
                                app.core.ack_control(seq);
                                match cmd {
                                    crate::gui_bridge::HostToGuiCmd::Show { token, .. } => {
                                        app.restore_from_tray(window, cx, token);
                                    }
                                    crate::gui_bridge::HostToGuiCmd::Hide { .. } => {
                                        app.enter_tray(window, cx);
                                    }
                                    crate::gui_bridge::HostToGuiCmd::Quit { .. } => {
                                        // Host initiated quit (e.g. tray exit/restart): save
                                        // prefs and exit without reporting ExitApp intent.
                                        app.exiting = true;
                                        cx.default_global::<super::MainWindowState>()
                                            .set_hidden_in_tray(false);
                                        app.save_ui_prefs();
                                        window.remove_window();
                                        cx.quit();
                                    }
                                }
                            })
                            .is_ok();
                        if !ok {
                            let _ = weak.update(cx, |app, cx| {
                                app.core.ack_control(seq);
                                match fallback {
                                    crate::gui_bridge::HostToGuiCmd::Show { token, .. } => {
                                        if app.hidden_in_tray && !app.exiting {
                                            let entity = cx.entity();
                                            cx.defer(move |cx| {
                                                crate::ui::reopen_main_window(entity, token, cx)
                                            });
                                        }
                                    }
                                    crate::gui_bridge::HostToGuiCmd::Hide { .. } => {}
                                    crate::gui_bridge::HostToGuiCmd::Quit { .. } => {
                                        app.exiting = true;
                                        cx.default_global::<super::MainWindowState>()
                                            .set_hidden_in_tray(false);
                                        app.save_ui_prefs();
                                        cx.quit();
                                    }
                                }
                            });
                        }
                    }
                    if disconnected {
                        break;
                    }
                })
                .detach();
            }
            return;
        }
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
        // This task intentionally outlives the Wayland window: close-to-tray
        // destroys that window, while tray clicks must still reach the entity.
        cx.spawn(async move |weak, cx| loop {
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
            for ev in events {
                let with_window = weak
                    .update_in(cx, |app, window, cx| {
                        app.handle_tray_event(ev.clone(), window, cx);
                    })
                    .is_ok();
                if !with_window
                    && weak
                        .update(cx, |app, cx| app.handle_tray_event_detached(ev, cx))
                        .is_err()
                {
                    return;
                }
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
        // One drain batch can hold events queued after Exit was chosen; the
        // window is already gone by then.
        if self.exiting {
            return;
        }
        match event {
            TrayEvent::Show(token) => self.restore_from_tray(window, cx, token),
            TrayEvent::Hide => self.enter_tray(window, cx),
            TrayEvent::RestartGui => self.restore_from_tray(window, cx, None),
            TrayEvent::Exit => self.exit_application(window, cx),
        }
    }

    fn handle_tray_event_detached(&mut self, event: TrayEvent, cx: &mut Context<Self>) {
        if self.exiting {
            return;
        }
        match event {
            TrayEvent::Show(token) => {
                if !self.hidden_in_tray {
                    return;
                }
                let entity = cx.entity();
                cx.defer(move |cx| crate::ui::reopen_main_window(entity, token, cx));
            }
            TrayEvent::Hide => {}
            TrayEvent::RestartGui => {}
            TrayEvent::Exit => {
                self.exiting = true;
                cx.default_global::<super::MainWindowState>()
                    .set_hidden_in_tray(false);
                self.save_ui_prefs();
                self.tray = None;
                cx.quit();
            }
        }
    }

    pub(super) fn sync_tray_labels(&self) {
        if let Some(tray) = &self.tray {
            tray.update_labels(Self::tray_labels());
        }
    }

    pub(super) fn sync_tray_status(&mut self) {
        let next = match self.core.display_status() {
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

    pub(super) fn has_visual_tray(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if self.core.is_remote() {
            return self.core.host_has_visual_tray();
        }
        self.tray.as_ref().is_some_and(TrayHandle::visual)
    }

    pub(super) fn enter_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_visual_tray() {
            window.minimize_window();
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.core.is_remote() && self.trim_memory && !self.has_dirty_drafts(cx) {
            self.hidden_in_tray = true;
            self.exiting = true;
            self.save_ui_prefs();
            self.core
                .report_exit_intent(crate::gui_bridge::GuiExitIntent::HideToTray);
            window.remove_window();
            cx.quit();
            return;
        }
        self.hidden_in_tray = true;
        cx.default_global::<super::MainWindowState>()
            .set_hidden_in_tray(true);
        self.clear_hover_holds();
        self.interfaces = None;
        self.rule_screen.clear_pickers();
        #[cfg(target_os = "linux")]
        let wayland = crate::system::is_wayland_window(window);
        #[cfg(not(target_os = "linux"))]
        let wayland = false;
        #[cfg(not(target_arch = "wasm32"))]
        let remote = self.core.is_remote();
        #[cfg(target_arch = "wasm32")]
        let remote = false;
        // Wayland has no unminimize, so its window is always destroyed (keeping
        // the entity and drafts alive even in remote mode). Elsewhere, local
        // mode destroys the window to give its memory back, while remote mode
        // keeps the window hidden when dirty drafts or !trim_memory prevented exit.
        if wayland || (!remote && self.trim_memory && !crate::core::os_is("macos")) {
            self.destroy_window(window, cx);
        } else if let Some(hwnd) = crate::system::hwnd_of(window) {
            #[cfg(target_os = "linux")]
            {
                window.minimize_window();
                crate::system::set_window_skip_taskbar(hwnd, true);
            }
            #[cfg(not(target_os = "linux"))]
            crate::system::hide_hwnd(hwnd);
        } else {
            window.minimize_window();
        }
        if self.trim_memory {
            cx.background_executor()
                .spawn(async move { crate::system::trim_working_set() })
                .detach();
        }
        cx.notify();
    }

    pub(crate) fn restore_from_tray(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        activation_token: Option<String>,
    ) {
        self.hidden_in_tray = false;
        cx.default_global::<super::MainWindowState>()
            .set_hidden_in_tray(false);
        let hwnd = crate::system::hwnd_of(window);
        #[cfg(target_os = "linux")]
        if let Some(hwnd) = hwnd {
            // Clear the taskbar suppression before the unmap-minimize state is
            // reevaluated; KWin can otherwise reapply the old minimized state.
            crate::system::set_window_skip_taskbar(hwnd, false);
        }
        if let Some(hwnd) = hwnd {
            crate::system::show_hwnd(hwnd);
        }
        let dark = appearance::is_dark(self.theme, Some(window), cx);
        appearance::frame(window, dark);
        appearance::apply_backdrop(window, self.backdrop, cx);
        appearance::always_on_top(window, self.always_on_top);
        crate::system::activate_window(window, activation_token.as_deref());
        #[cfg(target_os = "linux")]
        if let Some(hwnd) = hwnd {
            crate::system::set_window_skip_taskbar(hwnd, false);
        }
        self.take_snapshot();
        cx.notify();
    }

    /// Close the window unless the user asked it to retreat into a live tray.
    /// Returns whether the caller may destroy the window.
    pub(in crate::ui) fn close_window_or_tray(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.close_to_tray && !self.exiting && self.has_visual_tray() {
            self.enter_tray(window, cx);
            false
        } else {
            self.exiting = true;
            cx.default_global::<super::MainWindowState>()
                .set_hidden_in_tray(false);
            self.save_ui_prefs();
            #[cfg(not(target_arch = "wasm32"))]
            if self.core.is_remote() {
                self.core
                    .report_exit_intent(crate::gui_bridge::GuiExitIntent::ExitApp);
            }
            self.tray = None;
            cx.quit();
            true
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn prepare_remote_exit(&mut self, cx: &mut Context<Self>) {
        if self.exiting {
            return;
        }
        self.exiting = true;
        cx.default_global::<super::MainWindowState>()
            .set_hidden_in_tray(false);
        self.save_ui_prefs();
        self.core
            .report_exit_intent(crate::gui_bridge::GuiExitIntent::ExitApp);
    }

    pub(in crate::ui) fn exit_application(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.exiting = true;
        cx.default_global::<super::MainWindowState>()
            .set_hidden_in_tray(false);
        self.save_ui_prefs();
        #[cfg(not(target_arch = "wasm32"))]
        if self.core.is_remote() {
            self.core
                .report_exit_intent(crate::gui_bridge::GuiExitIntent::ExitApp);
        }
        self.tray = None;
        // In a browser, closing the page's window would leave the program
        // running.
        #[cfg(target_arch = "wasm32")]
        crate::core::quit_program();
        window.remove_window();
        cx.quit();
    }

    pub(in crate::ui) fn hide_to_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.enter_tray(window, cx);
    }

    pub(in crate::ui) fn set_accent(&mut self, choice: AccentChoice, cx: &mut Context<Self>) {
        if self.accent == choice {
            return;
        }
        self.accent = choice;
        super::accent::set_choice(choice);
        self.save_ui_prefs();
        super::palette::apply(cx);
        self.message(settings_tr::saved());
        cx.refresh_windows();
        cx.notify();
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

    /// Hand the Linux frame to the window manager, or take it back. The
    /// window switches at once; compositors that cannot draw a frame (GNOME
    /// on Wayland) keep ours, and the title row follows what was granted.
    #[cfg(target_os = "linux")]
    pub(in crate::ui) fn set_system_frame(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.system_frame == enabled {
            return;
        }
        // Takes effect when the window is next created: some window managers
        // (xfwm4, for one) don't add their frame to a window that is already open.
        self.system_frame = enabled;
        self.save_ui_prefs();
        cx.notify();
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
        zoom::apply(scale, window, cx);
        self.sync_scale_slider(window, cx);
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

    /// Re-read service state in the background, holding the refresh icon in a
    /// visible busy state for at least [`SERVICE_REFRESH_MIN_MS`]. Repeated
    /// clicks while busy are ignored.
    /// Non-blocking refresh of service and autostart flags when Settings opens.
    pub(in crate::ui) fn refresh_service_state_async_silent(&mut self, cx: &mut Context<Self>) {
        if self.service_pending {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        {
            cx.spawn(async move |weak, cx| {
                let state_fut = crate::service::query_status_async();
                let auto_fut = crate::system::autostart_enabled_async();
                let (state, autostart) = (state_fut.await, auto_fut.await);
                let _ = weak.update(cx, |app, cx| {
                    app.service_state = state;
                    app.autostart = autostart;
                    app.elevated = crate::system::is_elevated();
                    app.refresh_startup_boot_status(cx);
                    cx.notify();
                });
            })
            .detach();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let task = cx.background_executor().spawn(async move {
                (
                    crate::service::query_status(),
                    crate::system::autostart_enabled(),
                    crate::system::is_elevated(),
                )
            });
            cx.spawn(async move |weak, cx| {
                let (state, autostart, elevated) = task.await;
                let _ = weak.update(cx, |app, cx| {
                    app.service_state = state;
                    app.autostart = autostart;
                    app.elevated = elevated;
                    app.refresh_startup_boot_status(cx);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    pub(in crate::ui) fn refresh_service_state_async(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.service_pending {
            return;
        }
        self.service_pending = true;
        let started = web_time::Instant::now();
        let executor = cx.background_executor().clone();
        #[cfg(target_arch = "wasm32")]
        {
            cx.spawn(async move |weak, cx| {
                let (state, autostart) = (
                    crate::service::query_status_async().await,
                    crate::system::autostart_enabled_async().await,
                );
                let elapsed = started.elapsed();
                if elapsed < SERVICE_REFRESH_MIN_MS {
                    executor.timer(SERVICE_REFRESH_MIN_MS - elapsed).await;
                }
                let _ = weak.update(cx, |app, cx| {
                    app.service_pending = false;
                    app.service_state = state;
                    app.autostart = autostart;
                    app.elevated = crate::system::is_elevated();
                    app.refresh_startup_boot_status(cx);
                    cx.notify();
                });
            })
            .detach();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let task = executor.clone().spawn(async move {
                let elapsed = started.elapsed();
                if elapsed < SERVICE_REFRESH_MIN_MS {
                    executor.timer(SERVICE_REFRESH_MIN_MS - elapsed).await;
                }
                (crate::service::query_status(), crate::system::is_elevated())
            });
            cx.spawn(async move |weak, cx| {
                let (state, elevated) = task.await;
                let _ = weak.update(cx, |app, cx| {
                    app.service_pending = false;
                    app.service_state = state;
                    app.elevated = elevated;
                    app.refresh_startup_boot_status(cx);
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// Whether "start with the computer" is on, or waits for its command.
    pub(in crate::ui) fn boot_start_on(&self) -> bool {
        self.autostart || self.service_state != ServiceState::NotInstalled
    }

    /// Turn "start with the computer" on or off.
    pub(in crate::ui) fn set_boot_start(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.service_pending {
            return;
        }
        self.service_pending = true;
        #[cfg(target_arch = "wasm32")]
        {
            cx.spawn(async move |weak, cx| {
                let done = crate::service::set_boot_start_async(on).await;
                let state = crate::service::query_status_async().await;
                let autostart = crate::system::autostart_enabled_async().await;
                let _ = weak.update(cx, |app, cx| {
                    app.service_pending = false;
                    app.service_state = state;
                    app.autostart = autostart;
                    app.refresh_startup_boot_status(cx);
                    match done {
                        Ok(BootStart::Done) if on => app.success(settings_tr::autostart_takeover()),
                        Ok(BootStart::Done) => app.success(settings_tr::saved()),
                        Ok(BootStart::SignInOnly) => {
                            app.message(settings_tr::autostart_encrypted())
                        }
                        Ok(BootStart::NeedsAdmin) => app.problem(
                            &Problem::new(settings_tr::service_admin_required, "PF5303").into(),
                        ),
                        Err(error) => app.problem(&error.report()),
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let data_dir = self.core.data_dir.clone();
            let task = cx.background_executor().spawn(async move {
                let done = crate::service::set_boot_start(on, &data_dir);
                (
                    done,
                    crate::service::query_status(),
                    crate::system::autostart_enabled(),
                )
            });
            cx.spawn(async move |weak, cx| {
                let (done, state, autostart) = task.await;
                let _ = weak.update(cx, |app, cx| {
                    app.service_pending = false;
                    app.service_state = state;
                    app.autostart = autostart;
                    app.refresh_startup_boot_status(cx);
                    match done {
                        // This window holds the profile, so the service waits.
                        Ok(BootStart::Done) if on => app.success(settings_tr::autostart_takeover()),
                        Ok(BootStart::Done) => app.success(settings_tr::saved()),
                        Ok(BootStart::SignInOnly) => {
                            app.message(settings_tr::autostart_encrypted())
                        }
                        Ok(BootStart::NeedsAdmin) => app.problem(
                            &Problem::new(settings_tr::service_admin_required, "PF5303").into(),
                        ),
                        Err(error) => app.problem(&error.report()),
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// Open the centered pre-UAC administrator elevation & secondary verification modal.
    pub(in crate::ui) fn open_elevation_modal(
        &mut self,
        target: ElevationTarget,
        cx: &mut Context<Self>,
    ) {
        self.elevation_epoch = self.elevation_epoch.wrapping_add(1);
        self.gate.invalidate();
        self.confirm = Some(Confirm::Elevate(ElevationModal::new(
            target,
            self.elevation_epoch,
        )));
        cx.notify();
    }

    /// Run OS elevation (Windows UAC, Linux `pkexec`, macOS `osascript`) -> wait
    /// for elevated child to verify its OS admin/root token -> close this window
    /// cleanly so the verified elevated window auto-activates `target`.
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(in crate::ui) fn start_elevation_flow(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.core.is_remote() {
            self.start_elevation_flow_remote(window, cx);
            return;
        }
        let Some(Confirm::Elevate(modal)) = &mut self.confirm else {
            return;
        };
        if matches!(
            modal.phase,
            ElevationPhase::WaitingUac | ElevationPhase::Verifying | ElevationPhase::Verified
        ) {
            return;
        }
        let target = modal.target;
        self.elevation_epoch = self.elevation_epoch.wrapping_add(1);
        let gen = self.elevation_epoch;
        modal.generation = gen;
        modal.phase = ElevationPhase::WaitingUac;
        let data_dir = self.core.data_dir.clone();
        cx.notify();

        let nonce = elevation::fresh_nonce();
        if let Err(err) = elevation::init_verify_file(&data_dir, &nonce) {
            if let Some(Confirm::Elevate(m)) = &mut self.confirm {
                m.phase = ElevationPhase::Failed(err.to_string());
            }
            cx.notify();
            return;
        }

        let launch_dir = data_dir.clone();
        let launch_nonce = nonce.clone();
        let launch_task = cx.background_executor().spawn(async move {
            elevation::launch_elevated_uac(&launch_dir, &launch_nonce, target)
        });

        cx.spawn_in(window, async move |weak, cx| {
            struct VerifyFileGuard {
                dir: std::path::PathBuf,
                nonce: String,
                handed_off: bool,
            }
            impl Drop for VerifyFileGuard {
                fn drop(&mut self) {
                    if !self.handed_off {
                        elevation::cleanup_verify_file(&self.dir, &self.nonce);
                    }
                }
            }
            let mut verify_guard = VerifyFileGuard {
                dir: data_dir.clone(),
                nonce: nonce.clone(),
                handed_off: false,
            };
            let outcome = launch_task.await;
            let child = match outcome {
                UacLaunchOutcome::Spawned(child) => child,
                UacLaunchOutcome::Cancelled => {
                    let _ = weak.update(cx, |app, cx| {
                        if let Some(Confirm::Elevate(m)) = &mut app.confirm {
                            if m.generation == gen {
                                m.phase = ElevationPhase::Cancelled;
                            }
                        }
                        cx.notify();
                    });
                    return;
                }
                UacLaunchOutcome::Failed(reason) => {
                    let _ = weak.update(cx, |app, cx| {
                        if let Some(Confirm::Elevate(m)) = &mut app.confirm {
                            if m.generation == gen {
                                m.phase = ElevationPhase::Failed(reason);
                            }
                        }
                        cx.notify();
                    });
                    return;
                }
            };

            let _ = weak.update(cx, |app, cx| {
                if let Some(Confirm::Elevate(m)) = &mut app.confirm {
                    if m.generation == gen {
                        m.phase = ElevationPhase::Verifying;
                    }
                }
                cx.notify();
            });

            // Secondary verification: poll the elevated child's OS-token verification result.
            let poll_dir = data_dir.clone();
            let poll_nonce = nonce.clone();
            let verify_result = cx
                .background_executor()
                .spawn(async move {
                    // Windows blocks in ShellExecuteExW until UAC completes; pkexec and
                    // osascript return before the user finishes typing their password.
                    let wait_limit = if cfg!(windows) {
                        Duration::from_secs(12)
                    } else {
                        Duration::from_secs(60)
                    };
                    let deadline = web_time::Instant::now() + wait_limit;
                    loop {
                        if let Some(is_admin) =
                            elevation::read_verified_result(&poll_dir, &poll_nonce)
                        {
                            return if is_admin {
                                Ok(())
                            } else {
                                Err(Some(eng_tr::elevate_err_no_token as fn() -> &'static str))
                            };
                        }
                        match child.poll_state() {
                            ChildState::Running => {}
                            ChildState::Cancelled => return Err(None),
                            ChildState::Exited => {
                                return Err(Some(
                                    eng_tr::elevate_err_exited as fn() -> &'static str,
                                ))
                            }
                        }
                        if web_time::Instant::now() >= deadline {
                            return Err(Some(eng_tr::elevate_err_timeout as fn() -> &'static str));
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                })
                .await;

            match verify_result {
                Ok(()) => {
                    verify_guard.handed_off = true;
                    let _ = weak.update(cx, |app, cx| {
                        if let Some(Confirm::Elevate(m)) = &mut app.confirm {
                            if m.generation == gen {
                                m.phase = ElevationPhase::Verified;
                            }
                        }
                        cx.notify();
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(450))
                        .await;
                    let _ = weak.update(cx, |app, cx| {
                        app.confirm = None;
                        app.exiting = true;
                        cx.quit();
                    });
                }
                Err(None) => {
                    let _ = weak.update(cx, |app, cx| {
                        if let Some(Confirm::Elevate(m)) = &mut app.confirm {
                            if m.generation == gen {
                                m.phase = ElevationPhase::Cancelled;
                            }
                        }
                        cx.notify();
                    });
                }
                Err(Some(reason_fn)) => {
                    let _ = weak.update(cx, |app, cx| {
                        if let Some(Confirm::Elevate(m)) = &mut app.confirm {
                            if m.generation == gen {
                                m.phase = ElevationPhase::Failed(reason_fn().to_owned());
                            }
                        }
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    /// Trigger OS elevation on the Host behind either the isolated GUI client
    /// or the local Web console (including Windows 7 web-shell).
    pub(in crate::ui) fn start_elevation_flow_remote(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::elevation::ElevationPhase;
        let Some(Confirm::Elevate(modal)) = &mut self.confirm else {
            return;
        };
        if modal.is_busy() {
            return;
        }
        let target = modal.target;
        self.elevation_epoch = self.elevation_epoch.wrapping_add(1);
        let gen = self.elevation_epoch;
        modal.generation = gen;
        modal.phase = ElevationPhase::WaitingUac;
        let start_task = self.core.start_elevation(target.as_token());
        let core = std::sync::Arc::clone(&self.core);
        cx.notify();

        cx.spawn_in(window, async move |weak, cx| {
            let server_gen = match start_task.await {
                Ok(Ok(id)) => id,
                Ok(Err(err)) => {
                    let _ = weak.update(cx, |app, cx| {
                        if let Some(Confirm::Elevate(m)) = &mut app.confirm {
                            if m.generation == gen {
                                m.phase = ElevationPhase::Failed(err.to_string());
                            }
                        }
                        cx.notify();
                    });
                    return;
                }
                Err(_) => {
                    let _ = weak.update(cx, |app, cx| {
                        if let Some(Confirm::Elevate(m)) = &mut app.confirm {
                            if m.generation == gen {
                                m.phase =
                                    ElevationPhase::Failed(eng_tr::elevate_err_exited().to_owned());
                            }
                        }
                        cx.notify();
                    });
                    return;
                }
            };
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let snap = match core.poll_elevation().await {
                    Ok(Ok(v)) => v,
                    _ => {
                        // Once verified, the old host exits to hand off the lock.
                        return;
                    }
                };
                if snap.get("generation").and_then(|v| v.as_u64()) != Some(server_gen) {
                    continue;
                }
                let phase = snap.get("phase").and_then(|v| v.as_str()).unwrap_or("");
                let reason = snap
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned);
                let mut done = false;
                let mut verified = false;
                let _ = weak.update(cx, |app, cx| {
                    if let Some(Confirm::Elevate(m)) = &mut app.confirm {
                        if m.generation != gen {
                            done = true;
                            return;
                        }
                        match phase {
                            "waiting_uac" => m.phase = ElevationPhase::WaitingUac,
                            "verifying" => m.phase = ElevationPhase::Verifying,
                            "verified" => {
                                m.phase = ElevationPhase::Verified;
                                verified = true;
                                done = true;
                            }
                            "cancelled" => {
                                m.phase = ElevationPhase::Cancelled;
                                done = true;
                            }
                            "failed" => {
                                m.phase =
                                    ElevationPhase::Failed(reason.unwrap_or_else(|| {
                                        eng_tr::elevate_err_exited().to_owned()
                                    }));
                                done = true;
                            }
                            _ => {}
                        }
                    } else {
                        done = true;
                    }
                    cx.notify();
                });
                if verified {
                    #[cfg(not(target_arch = "wasm32"))]
                    if core.is_remote() {
                        core.report_exit_intent(crate::gui_bridge::GuiExitIntent::ElevationHandoff);
                        let _ = weak.update(cx, |app, cx| {
                            app.exiting = true;
                            cx.quit();
                        });
                    }
                }
                if done {
                    return;
                }
            }
        })
        .detach();
    }

    #[cfg(target_arch = "wasm32")]
    pub(in crate::ui) fn start_elevation_flow(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_elevation_flow_remote(window, cx);
    }

    /// Elevation is only supported on Windows, Linux and macOS desktops and the local Web console.
    #[cfg(not(any(
        windows,
        target_os = "linux",
        target_os = "macos",
        target_arch = "wasm32"
    )))]
    pub(in crate::ui) fn start_elevation_flow(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    /// Download and SHA-256-verify official Wintun + WinDivert into `<data_dir>/drivers/<arch>/`.
    pub(in crate::ui) fn download_drivers_now(&mut self, cx: &mut Context<Self>) {
        if self.drivers_downloading {
            return;
        }
        self.drivers_downloading = true;
        self.open_install_console(Fix::Drivers);
        let data_dir = self.core.data_dir.clone();
        let output = Arc::new(Mutex::new(Vec::new()));
        let written = Arc::clone(&output);
        let task = cx.background_executor().spawn(async move {
            elevation::download_verified_drivers(&data_dir, &|chunk: &[u8]| {
                lock(&written).extend_from_slice(chunk);
            })
        });
        let shown = Arc::clone(&output);
        cx.spawn(async move |weak, cx| loop {
            cx.background_executor().timer(INSTALL_POLL).await;
            let running = weak.update(cx, |app, cx| {
                if app.drivers_downloading {
                    app.show_install_output(Fix::Drivers, &String::from_utf8_lossy(&lock(&shown)));
                    cx.notify();
                }
                app.drivers_downloading
            });
            if !running.unwrap_or(false) {
                break;
            }
        })
        .detach();
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |app, cx| {
                app.drivers_downloading = false;
                app.refresh_host_env();
                app.show_install_output(Fix::Drivers, &String::from_utf8_lossy(&lock(&output)));
                match result {
                    Ok(()) => {
                        app.finish_install(Fix::Drivers, Outcome::Done);
                        app.message(eng_tr::drivers_download_ok());
                    }
                    Err(err) => {
                        app.finish_install(Fix::Drivers, Outcome::Failed(err.to_string()));
                        app.error(eng_tr::drivers_download_fail(err.to_string()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Install the NDIS driver in the install view, then switch to its mode.
    pub(in crate::ui) fn install_ndis(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ndis_installing {
            return;
        }
        self.ndis_installing = true;
        self.open_install_console(Fix::Ndis);
        let stages = Arc::new(Mutex::new(Vec::new()));
        let reached = Arc::clone(&stages);
        let task = cx.background_executor().spawn(async move {
            proxyfilter_engine::install_ndis_driver(&|stage| {
                lock(&reached).extend_from_slice(format!("{}\n", stage_words(stage)).as_bytes());
            })
        });
        let shown = Arc::clone(&stages);
        cx.spawn(async move |weak, cx| loop {
            cx.background_executor().timer(INSTALL_POLL).await;
            let running = weak.update(cx, |app, cx| {
                if app.ndis_installing {
                    app.show_install_output(Fix::Ndis, &String::from_utf8_lossy(&lock(&shown)));
                    cx.notify();
                }
                app.ndis_installing
            });
            if !running.unwrap_or(false) {
                break;
            }
        })
        .detach();
        cx.spawn_in(window, async move |weak, cx| {
            let result = task.await;
            let _ = weak.update_in(cx, |app, window, cx| {
                app.ndis_installing = false;
                app.refresh_host_env();
                app.show_install_output(Fix::Ndis, &String::from_utf8_lossy(&lock(&stages)));
                match result {
                    Ok(()) => {
                        app.finish_install(Fix::Ndis, Outcome::Done);
                        if matches!(app.confirm, Some(Confirm::InstallConsole)) {
                            app.confirm = None;
                        }
                        switch_after_install(app, window, cx);
                    }
                    Err(err) => {
                        let reason = err.to_string();
                        app.finish_install(Fix::Ndis, Outcome::Failed(reason.clone()));
                        app.error(eng_tr::ndis_failed(&reason));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Find out what keeps drivers out, then explain it in a dialog.
    pub(in crate::ui) fn open_driver_policy(&mut self, cx: &mut Context<Self>) {
        let task = cx
            .background_executor()
            .spawn(async move { proxyfilter_engine::driver_policy::driver_blocks() });
        cx.spawn(async move |weak, cx| {
            let blocks = task.await;
            let _ = weak.update(cx, |app, cx| {
                app.confirm = Some(Confirm::DriverPolicy(blocks));
                cx.notify();
            });
        })
        .detach();
    }

    /// The person asked for this in a dialog; it takes effect after a restart.
    pub(in crate::ui) fn set_memory_integrity(&mut self, on: bool, cx: &mut Context<Self>) {
        match proxyfilter_engine::driver_policy::set_memory_integrity(on) {
            Ok(()) => {
                self.refresh_host_env();
                self.confirm = Some(Confirm::RestartWindows {
                    memory_integrity_on: on,
                });
            }
            Err(err) => self.error(eng_tr::policy_failed(err.to_string())),
        }
        cx.notify();
    }

    pub(in crate::ui) fn restart_windows(&mut self, cx: &mut Context<Self>) {
        if let Err(err) = proxyfilter_engine::driver_policy::restart_windows() {
            self.error(eng_tr::policy_failed(err.to_string()));
        }
        cx.notify();
    }

    pub(in crate::ui) fn note_driver_refusal(&mut self, error: &anyhow::Error) {
        self.driver_refused = matches!(Problem::from_error(error).code(), "PF1054" | "PF1055");
    }

    /// Install the Linux tools the engines are missing, then detect again.
    pub(in crate::ui) fn install_dependencies(&mut self, script: String, cx: &mut Context<Self>) {
        if self.deps_installing {
            return;
        }
        if !proxyfilter_engine::start_install(&script, self.host_env.is_elevated) {
            self.error(eng_tr::deps_failed("-"));
            cx.notify();
            return;
        }
        self.deps_installing = true;
        self.open_install_console(Fix::Packages);
        cx.spawn(async move |weak, cx| loop {
            cx.background_executor().timer(INSTALL_POLL).await;
            let running = weak.update(cx, |app, cx| app.follow_install(cx));
            if !running.unwrap_or(false) {
                break;
            }
        })
        .detach();
        cx.notify();
    }

    /// Show what the package install printed; `false` once it has ended.
    fn follow_install(&mut self, cx: &mut Context<Self>) -> bool {
        use proxyfilter_engine::InstallError;
        let progress = proxyfilter_engine::install_progress();
        self.show_install_output(Fix::Packages, &progress.output);
        cx.notify();
        let Some(result) = progress.result else {
            return true;
        };
        self.deps_installing = false;
        self.refresh_host_env();
        match result {
            Ok(()) => {
                self.finish_install(Fix::Packages, Outcome::Done);
                self.success(eng_tr::deps_ok());
            }
            Err(InstallError::Denied) => {
                self.finish_install(Fix::Packages, Outcome::Denied);
                self.message(eng_tr::deps_denied());
            }
            Err(InstallError::Failed(code)) => {
                let code = code.map_or_else(|| "-".to_owned(), |code| code.to_string());
                self.error(eng_tr::deps_failed(&code));
                self.finish_install(Fix::Packages, Outcome::Failed(code));
            }
        }
        false
    }

    fn open_install_console(&mut self, kind: Fix) {
        self.install_console = Some(InstallConsole::new(kind));
        self.confirm = Some(Confirm::InstallConsole);
    }

    fn show_install_output(&mut self, kind: Fix, output: &str) {
        if let Some(console) = self.install_console.as_mut().filter(|c| c.kind == kind) {
            console.show(output);
        }
    }

    fn finish_install(&mut self, kind: Fix, outcome: Outcome) {
        if let Some(console) = self.install_console.as_mut().filter(|c| c.kind == kind) {
            console.outcome = outcome;
        }
    }

    /// Executed once on startup when launched via verified UAC elevation handoff.
    pub(in crate::ui) fn run_post_elevation_target(
        &mut self,
        target: ElevationTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.refresh_host_env();
        if !self.elevated {
            return;
        }
        let ndis = match target {
            ElevationTarget::Engine(mode) => mode == proxyfilter_core::EngineMode::NdisFilter,
            ElevationTarget::StartActiveEngine => {
                self.core.config.read().active_engine == proxyfilter_core::EngineMode::NdisFilter
            }
            ElevationTarget::ElevateOnly => false,
        };
        if ndis && proxyfilter_engine::ndis_driver_missing() {
            self.active_tab = NavTab::Engines;
            self.confirm = Some(Confirm::InstallNdis);
            cx.notify();
            return;
        }
        match target {
            ElevationTarget::ElevateOnly => {
                self.active_tab = NavTab::Engines;
                self.message(eng_tr::elevate_auto_activated(target.display_name()));
                cx.notify();
            }
            ElevationTarget::Engine(mode) => {
                self.active_tab = NavTab::Engines;
                let core = std::sync::Arc::clone(&self.core);
                let label = target.display_name();
                let task = cx.background_executor().spawn(async move {
                    core.switch_engine(mode)?;
                    if core.engine_status() != EngineStatus::Running {
                        core.start_engine()?;
                    }
                    Ok::<(), anyhow::Error>(())
                });
                cx.spawn_in(window, async move |weak, cx| {
                    let result = task.await;
                    let _ = weak.update(cx, |app, cx| {
                        app.refresh_host_env();
                        match result {
                            Ok(()) => app.message(eng_tr::elevate_auto_activated(label)),
                            Err(err) => app.problem(&err),
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            ElevationTarget::StartActiveEngine => {
                self.active_tab = NavTab::Engines;
                let core = std::sync::Arc::clone(&self.core);
                let label = target.display_name();
                let task = cx
                    .background_executor()
                    .spawn(async move { core.start_engine() });
                cx.spawn_in(window, async move |weak, cx| {
                    let result = task.await;
                    let _ = weak.update(cx, |app, cx| {
                        match result {
                            Ok(()) => app.message(eng_tr::elevate_auto_activated(label)),
                            Err(err) => app.problem(&err),
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }
    }
}
