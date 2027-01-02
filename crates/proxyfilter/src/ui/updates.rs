//! Window-local update state. Closing a prompt never authorizes a later action.
mod dialog;
mod notes;
mod view;
pub(super) use view::panel;

use super::{NavTab, ProxyFilterApp, SettingsTab};
use crate::core::update::{Cancel, Check, Download, Fault, Kind, Release, Transfer, UpdateRoute};
use gpui_kit::component::WindowExt;
use gpui_kit::*;
use proxyfilter_engine::EngineStatus;
use std::{sync::Arc, time::Duration};

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Checking,
    Unpublished,
    Current(String),
    Available,
    Downloading(Arc<Transfer>),
    Ready(Download),
    Installing,
    Replaced,
    Failed(Fault),
}

#[derive(Default)]
pub(super) struct Updates {
    phase: Phase,
    release: Option<Release>,
    route: Option<UpdateRoute>,
    proxy_visible: bool,
    request: u64,
    cancel: Option<Cancel>,
    /// The package was already here from an earlier download.
    kept: bool,
}

impl Updates {
    fn cancel_download(&mut self) {
        if let Some(job) = self.cancel.take() {
            self.request = self.request.wrapping_add(1);
            job.abort();
            self.phase = Phase::Available;
        }
    }

    /// A download that failed for a reason another try can get past.
    fn can_retry(&self) -> bool {
        matches!(
            self.phase,
            Phase::Failed(Fault::Network | Fault::Proxy | Fault::InvalidAsset)
        ) && self.release.as_ref().is_some_and(|r| r.asset.is_some())
    }

    fn can_check(&self) -> bool {
        !matches!(
            self.phase,
            Phase::Checking | Phase::Installing | Phase::Downloading(_) | Phase::Replaced
        )
    }
}

impl Drop for Updates {
    fn drop(&mut self) {
        self.cancel_download();
    }
}

impl ProxyFilterApp {
    fn viewing_updates(&self) -> bool {
        self.active_tab == NavTab::Settings
            && self.settings_tab == SettingsTab::About
            && self.onboarded
            && !self.hidden_in_tray
            && !self.exiting
            && self.busy().is_none()
            && self.confirm.is_none()
            && self.profile_modal.is_none()
            && self.batch_io.is_none()
            && self.proc_modal.is_none()
            && self.encryption_modal.is_none()
            && self.notices.is_none()
            && self.tun_modal.is_none()
            && !self.desk.shortcuts_open
    }

    /// The first visible visit checks once. No startup, timer or headless network probes.
    pub(super) fn check_on_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.updates.phase, Phase::Idle) && self.viewing_updates() {
            self.check_updates(window, cx);
        }
    }

    fn record_update_failed(&mut self, fault: Fault) {
        let journal = self.core.journal();
        journal.report_as(fault.problem(), &fault.message());
        self.updates.phase = Phase::Failed(fault);
        self.updates.route = None;
        if matches!(fault, Fault::Network | Fault::Proxy) {
            self.updates.proxy_visible = true;
        }
    }

    /// Download the same release again after a failure.
    fn retry_download(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.viewing_updates() && self.updates.can_retry() {
            self.updates.phase = Phase::Available;
            self.download_update(window, cx);
        }
    }

    /// Abort the current download and restore the available offer.
    pub(super) fn cancel_update_download(&mut self, cx: &mut Context<Self>) {
        self.updates.cancel_download();
        cx.notify();
    }

    fn update_proxy_url(&self, cx: &App) -> String {
        if self.updates.proxy_visible {
            self.update_proxy.text(cx)
        } else {
            String::new()
        }
    }

    fn check_updates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.viewing_updates() || !self.updates.can_check() {
            return;
        }
        self.updates.request = self.updates.request.wrapping_add(1);
        self.updates.phase = Phase::Checking;
        self.updates.release = None;
        self.updates.route = None;
        self.updates.kept = false;
        let request = self.updates.request;
        let window_handle = window.window_handle();
        let task = self.core.check_release(self.update_proxy_url(cx));
        cx.spawn(async move |weak, cx| {
            let result = task.await.unwrap_or(Err(Fault::Network));
            // A package from an earlier download is not fetched again.
            let asset = match &result {
                Ok((Check::Available(release), _)) => release.asset.clone(),
                _ => None,
            };
            let kept = match asset {
                Some(asset) => {
                    let job = weak.update(cx, |app, _| {
                        if app.exiting || app.updates.request != request {
                            return None;
                        }
                        Some(app.core.kept_release(asset))
                    });
                    match job {
                        Ok(Some(job)) => job.await.ok().flatten(),
                        _ => None,
                    }
                }
                None => None,
            };
            let mut open_review = false;
            let _ = weak.update(cx, |app, cx| {
                if app.exiting || app.updates.request != request {
                    return;
                }
                match result {
                    Ok((Check::Unpublished, route)) => {
                        app.updates.route = Some(route);
                        app.updates.phase = Phase::Unpublished;
                    }
                    Ok((Check::Current(version), route)) => {
                        app.updates.route = Some(route);
                        app.updates.phase = Phase::Current(version);
                    }
                    Ok((Check::Available(release), route)) => {
                        app.updates.route = Some(route);
                        app.updates.release = Some(release);
                        app.updates.kept = kept.is_some();
                        app.updates.phase = kept.map_or(Phase::Available, Phase::Ready);
                        open_review = true;
                    }
                    Err(fault) => {
                        app.record_update_failed(fault);
                    }
                }
                cx.notify();
            });
            if open_review {
                let _ = window_handle.update(cx, |_, window, cx| {
                    let _ = weak.update(cx, |app, cx| {
                        if open_review && !app.exiting {
                            app.review_update(window, cx);
                        }
                    });
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn download_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.viewing_updates() || !matches!(self.updates.phase, Phase::Available) {
            return;
        }
        let Some(asset) = self.updates.release.as_ref().and_then(|r| r.asset.clone()) else {
            return;
        };
        let transfer = Arc::new(Transfer::default());
        let preferred = self.updates.route.clone();
        let task = self.core.download_release(
            self.update_proxy_url(cx),
            asset,
            preferred,
            transfer.clone(),
        );
        self.updates.phase = Phase::Downloading(transfer);
        self.updates.cancel = Some(task.abort_handle());
        self.show_downloading(window, cx);
        let window_handle = window.window_handle();
        let request = self.updates.request;
        cx.spawn(async move |weak, cx| {
            while !task.is_finished() {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                let active = weak.update(cx, |app, cx| {
                    if request != app.updates.request || app.exiting {
                        return false;
                    }
                    if app.viewing_updates() {
                        cx.notify();
                    }
                    true
                });
                if !matches!(active, Ok(true)) {
                    task.abort();
                    return;
                }
            }
            let result = task.await.unwrap_or(Err(Fault::Network));
            let mut open_review = false;
            let mut close_dialog = false;
            let _ = weak.update(cx, |app, cx| {
                if request != app.updates.request || app.exiting {
                    return;
                }
                app.updates.cancel = None;
                match result {
                    Ok((download, route)) => {
                        app.updates.route = Some(route);
                        app.updates.phase = Phase::Ready(download);
                        close_dialog = true;
                        open_review = true;
                    }
                    Err(fault) => {
                        app.record_update_failed(fault);
                        close_dialog = true;
                    }
                }
                cx.notify();
            });
            if open_review || close_dialog {
                let _ = window_handle.update(cx, |_, window, cx| {
                    let _ = weak.update(cx, |app, cx| {
                        // The progress dialog is still active; dismiss it first
                        // so the review dialog opens instead of stacking on top.
                        if close_dialog && request == app.updates.request && !app.exiting {
                            window.close_dialog(cx);
                        }
                        if open_review && request == app.updates.request && !app.exiting {
                            app.review_update(window, cx);
                        }
                    });
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn install_blocked(&self, cx: &App) -> bool {
        self.busy().is_some()
            || self.service_pending
            || self.ports.editing()
            || self.system_port_pending
            || self.drivers_downloading
            || self.ndis_installing
            || self.deps_installing
            || self.rule.as_ref().is_some_and(|d| d.is_dirty(cx))
            || self.node.as_ref().is_some_and(|d| d.is_dirty(cx))
            || self.group.as_ref().is_some_and(|d| d.is_dirty(cx))
            || self.chain.as_ref().is_some_and(|d| d.is_dirty(cx))
            || self.profile_modal.as_ref().is_some_and(|m| m.dirty)
            || self.listener.text(cx) != self.core.config.read().mixed_listen_addr
    }

    fn apply_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.viewing_updates()
            || self.install_blocked(cx)
            || !matches!(self.updates.phase, Phase::Ready(_))
        {
            return;
        }
        let Some(kind) = self
            .updates
            .release
            .as_ref()
            .and_then(|r| r.asset.as_ref())
            .map(|a| a.kind)
        else {
            return;
        };
        let Phase::Ready(download) = std::mem::replace(&mut self.updates.phase, Phase::Installing)
        else {
            return;
        };
        let window_handle = window.window_handle();
        let request = self.updates.request;
        // The browser page cannot start a replaced portable server again.
        let relaunch = kind == Kind::Installer || !cfg!(target_arch = "wasm32");
        let running = matches!(self.core.engine_status(), EngineStatus::Running);
        let task = self
            .core
            .install_release(download, relaunch.then_some(running));
        cx.spawn(async move |weak, cx| {
            let result = task.await.unwrap_or(Err(Fault::Install));
            let mut should_exit = false;
            let _ = weak.update(cx, |app, cx| {
                if app.exiting || app.updates.request != request {
                    return;
                }
                match result {
                    // The installer, or the program just started, takes over.
                    Ok(()) => {
                        app.updates.phase = Phase::Replaced;
                        should_exit = relaunch;
                    }
                    Err(fault) => {
                        app.record_update_failed(fault);
                    }
                }
                cx.notify();
            });
            if should_exit {
                let _ = window_handle.update(cx, |_, window, cx| {
                    let _ = weak.update(cx, |app, cx| {
                        if !app.exiting && app.updates.request == request {
                            app.exit_application(window, cx);
                        }
                    });
                });
            }
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cancellation_invalidates_late_delivery_and_keeps_the_offer() {
        let job = tokio::spawn(std::future::pending::<()>());
        let mut state = Updates::default();
        state.phase = Phase::Downloading(Arc::default());
        state.cancel = Some(job.abort_handle());
        assert!(!state.can_check());
        let previous = state.request;
        state.cancel_download();
        assert_ne!(state.request, previous);
        assert!(matches!(state.phase, Phase::Available));
        assert!(state.can_check());
        assert!(job.await.unwrap_err().is_cancelled());
    }
}
