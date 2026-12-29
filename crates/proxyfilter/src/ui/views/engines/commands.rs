//! Listener events own no network resources. The runtime owns accepted work.
use super::state::{Action, Review, View};
use crate::i18n::{common, engines as tr};
use crate::problem::Problem;
use crate::ui::{fields::Field, Confirm, NavTab, ProxyFilterApp};
use anyhow::{ensure, Context as _};
use gpui_kit::*;

pub(super) enum Event {
    Select(Action),
    Revert,
    Check,
    Cancel,
    Confirm(Review),
}

/// Bind both a visible button and its confirmation to the rendered frame.
pub(super) fn click(
    view: View,
    event: Event,
    cx: &Context<ProxyFilterApp>,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let dispatch = dispatch(view, event, cx);
    move |_, window, cx| dispatch(window, cx)
}

/// A layer switch: turning it on runs `on`, turning it off runs `off`. The
/// switch only reports the wish; the page redraws from the committed state.
pub(super) fn toggle(
    view: View,
    on: Action,
    off: Action,
    cx: &Context<ProxyFilterApp>,
) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
    let on = dispatch(view, Event::Select(on), cx);
    let off = dispatch(view, Event::Select(off), cx);
    move |next, window, cx| {
        if *next {
            on(window, cx)
        } else {
            off(window, cx)
        }
    }
}

/// The rules toolbar uses the same review, revision guard and background work
/// as the engine page. No platform command runs on the window thread.
pub(in crate::ui) fn quick_action(
    app: &ProxyFilterApp,
    cx: &Context<ProxyFilterApp>,
) -> impl Fn(Option<proxyfilter_core::EngineMode>, &mut Window, &mut App) + Clone + 'static {
    let view = View {
        frame: app.frame(),
        mode: app.core.config.read().active_engine,
        status: app.core.engine_status(),
    };
    let weak = cx.weak_entity();
    move |mode, window, cx| {
        if let Some(action) = mode.map(Action::Switch).or_else(|| view.control()) {
            deliver(&weak, view, &Event::Select(action), window, cx);
        }
    }
}

/// Once the NDIS driver is in: switch to its mode, or start it when it is
/// already the chosen one. The person agreed to both in one dialog.
pub(in crate::ui) fn switch_after_install(
    app: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let view = View {
        frame: app.frame(),
        mode: app.core.config.read().active_engine,
        status: app.core.engine_status(),
    };
    let action = if view.mode == proxyfilter_core::EngineMode::NdisFilter {
        Action::Start
    } else {
        Action::Switch(proxyfilter_core::EngineMode::NdisFilter)
    };
    if let Err(error) = submit(app, view, action, window, cx) {
        app.problem(&error);
    }
}

/// Submit a validated main-listener address change from the Ports dialog through
/// the same frame guard and two-step rebind confirmation as the Engines page.
pub(in crate::ui) fn check_rebind(
    app: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let view = View {
        frame: app.frame(),
        mode: app.core.config.read().active_engine,
        status: app.core.engine_status(),
    };
    if !app.allows(view.frame) {
        return;
    }
    app.listener_failure = None;
    if let Err(error) = run(app, view, &Event::Check, window, cx) {
        app.gate.invalidate();
        app.dismiss_confirm();
        app.problem(&error);
    }
    cx.notify();
}

fn dispatch(
    view: View,
    event: Event,
    cx: &Context<ProxyFilterApp>,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let weak = cx.weak_entity();
    move |window, cx| deliver(&weak, view, &event, window, cx)
}

fn deliver(
    weak: &WeakEntity<ProxyFilterApp>,
    view: View,
    event: &Event,
    window: &mut Window,
    cx: &mut App,
) {
    let _ = weak.update(cx, |app, cx| {
        if !matches!(
            app.active_tab,
            NavTab::Engines | NavTab::Ports | NavTab::Rules
        ) || !app.allows(view.frame)
        {
            return;
        }
        app.listener_failure = None;
        if let Err(error) = run(app, view, event, window, cx) {
            app.gate.invalidate();
            app.confirm = None;
            app.problem(&error);
        }
        cx.notify();
    });
}

fn run(
    app: &mut ProxyFilterApp,
    view: View,
    event: &Event,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) -> anyhow::Result<()> {
    let prior = app.confirm.take();
    if matches!(event, Event::Cancel | Event::Revert) {
        app.gate.invalidate();
        if matches!(event, Event::Revert) {
            let addr = app.core.config.read().mixed_listen_addr.clone();
            app.listener = Field::new_no_space(addr, common::listener_placeholder, window, cx);
            app.message(tr::restored());
        } else {
            app.message(tr::cancelled());
        }
        return Ok(());
    }
    ensure!(
        app.core.engine_status() == view.status,
        Problem::new(tr::status_changed, "PF4001")
    );
    let action = match event {
        Event::Check => {
            let edit = app
                .listener
                .checked_edit(window, cx)
                .context(Problem::new(tr::finish_input, "PF4002"))?;
            let (revision, mut candidate) = app.core.config_snapshot();
            ensure!(
                revision == view.frame.revision,
                Problem::new(tr::config_changed, "PF4003")
            );
            let next = edit.raw.trim();
            if next == candidate.mixed_listen_addr {
                app.gate.invalidate();
                app.message(tr::no_change());
                return Ok(());
            }
            candidate.mixed_listen_addr = next.to_owned();
            candidate.validate()?;
            app.message(tr::valid());
            Action::Rebind(edit)
        }
        Event::Select(action) => action.clone(),
        Event::Confirm(review) => {
            let edit = matches!(review.action, Action::Rebind(_))
                .then(|| app.listener.checked_edit(window, cx))
                .flatten();
            ensure!(
                matches!(prior, Some(Confirm::Engine(ref old)) if old == review)
                    && review.matches(view, edit.as_ref()),
                Problem::new(tr::review_expired, "PF4004")
            );
            review.action.clone()
        }
        Event::Cancel | Event::Revert => unreachable!(),
    };
    if matches!(event, Event::Select(_)) {
        let maybe_elevate = match &action {
            Action::Switch(target) => {
                Some((*target, crate::elevation::ElevationTarget::Engine(*target)))
            }
            Action::Start => Some((
                view.mode,
                crate::elevation::ElevationTarget::StartActiveEngine,
            )),
            _ => None,
        };
        // The rules toolbar reaches here too, where no switch is greyed out.
        if let Action::Switch(target) = &action {
            let blocked = app
                .descriptors
                .iter()
                .find(|d| d.mode == *target && d.stage.runnable())
                .and_then(|d| super::availability::blocker(d, &app.host_env));
            ensure!(
                blocked.is_none(),
                Problem::new(tr::mode_not_ready, "PF4017")
            );
        }
        if let Some((check_mode, elevate_target)) = maybe_elevate {
            let readiness = proxyfilter_engine::assess_engine(check_mode, &app.host_env);
            if readiness.level == proxyfilter_engine::ReadinessLevel::NeedsElevation {
                app.open_elevation_modal(elevate_target, cx);
                return Ok(());
            }
        }
    }
    // Installing a driver takes a while and drops the network for a moment,
    // so it is asked for and followed on its own before the mode is switched.
    let ndis = match action {
        Action::Switch(target) => target == proxyfilter_core::EngineMode::NdisFilter,
        Action::Start => view.mode == proxyfilter_core::EngineMode::NdisFilter,
        _ => false,
    };
    if ndis && proxyfilter_engine::ndis_driver_missing() {
        app.gate.invalidate();
        app.confirm = Some(Confirm::InstallNdis);
        return Ok(());
    }
    if !matches!(event, Event::Confirm(_)) && action.requires_confirmation() {
        // Allocate a fresh epoch even if the same confirmation is opened twice.
        app.gate.invalidate();
        let source = View {
            frame: app.gate.frame(view.frame.revision),
            ..view
        };
        app.confirm = Some(Confirm::Engine(Review { source, action }));
        return Ok(());
    }
    let mode = match action {
        Action::Mixed => proxyfilter_core::EngineMode::MixedInbound,
        Action::Switch(target) => target,
        Action::Start | Action::Stop => {
            ensure!(
                view.control().as_ref() == Some(&action),
                Problem::new(tr::invalid_action, "PF4005")
            );
            view.mode
        }
        Action::Rebind(_) => view.mode,
    };
    ensure!(
        app.descriptors
            .iter()
            .any(|d| d.mode == mode && d.stage.runnable()),
        Problem::new(tr::unavailable, "PF4006")
    );
    submit(app, view, action, window, cx)
}

fn submit(
    app: &mut ProxyFilterApp,
    view: View,
    action: Action,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) -> anyhow::Result<()> {
    let core = &app.core;
    let command = action.command(view.frame.revision, || core.config_snapshot())?;
    let Some((id, task)) = app.gate.submit(
        view.frame,
        core.command_state(),
        core.config_revision(),
        command,
        |command, revision| core.try_submit(command, revision),
    )?
    else {
        return Ok(());
    };
    let window_handle = window.window_handle();
    // Always complete `gate.finish` on the entity so destroying the window on
    // Wayland tray hide cannot leave the UI permanently stuck on a busy spinner.
    cx.spawn(async move |weak, cx| {
        let outcome = task.await;
        let mut check_rebind_draft = false;
        let _ = weak.update(cx, |app, cx| {
            let delivery = app.gate.finish(
                id,
                app.core.command_state(),
                app.core.config_revision(),
                outcome,
            );
            if let Some(delivery) = delivery {
                if delivery.changed {
                    app.tester.result = None;
                }
                match delivery.result {
                    Ok(()) if delivery.same_visit => {
                        app.driver_refused = false;
                        if matches!(action, Action::Rebind(_)) {
                            check_rebind_draft = true;
                        } else {
                            app.message(action.success());
                        }
                    }
                    Err(error) if delivery.same_visit => {
                        app.note_driver_refusal(&error);
                        app.problem(&error);
                    }
                    Err(error) => {
                        app.note_driver_refusal(&error);
                        // Keep the new page's banner intact. Re-translate on return.
                        let problem = Problem::from_error(&error);
                        app.core.journal().report(problem);
                        app.listener_failure = Some(problem);
                    }
                    Ok(()) => {}
                }
            }
            cx.notify();
        });
        if check_rebind_draft {
            let updated = window_handle.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |app, cx| {
                    if !action.unchanged(app.listener.checked_edit(window, cx).as_ref()) {
                        app.message(tr::newer_draft());
                    } else {
                        app.message(action.success());
                    }
                    cx.notify();
                });
            });
            if updated.is_err() {
                let _ = weak.update(cx, |app, cx| {
                    app.message(action.success());
                    cx.notify();
                });
            }
        }
    })
    .detach();
    Ok(())
}
