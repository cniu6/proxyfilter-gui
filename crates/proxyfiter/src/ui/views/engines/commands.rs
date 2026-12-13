//! Listener events own no network resources. The runtime owns accepted work.
use super::state::{Action, Review, View};
use crate::ui::{fields::Field, Confirm, NavTab, ProxyFiterApp};
use anyhow::{ensure, Context as _};
use gpui_kit::*;
use proxyfiter_core::ImplementationStage;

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
    cx: &Context<ProxyFiterApp>,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let weak = cx.weak_entity();
    move |_, window, cx| {
        let _ = weak.update(cx, |app, cx| {
            if app.active_tab != NavTab::Engines || !app.allows(view.frame) {
                return;
            }
            app.listener_failure = None;
            if let Err(error) = run(app, view, &event, window, cx) {
                app.gate.invalidate();
                app.confirm = None;
                app.error(error);
            }
            cx.notify();
        });
    }
}

fn run(
    app: &mut ProxyFiterApp,
    view: View,
    event: &Event,
    window: &mut Window,
    cx: &mut Context<ProxyFiterApp>,
) -> anyhow::Result<()> {
    let prior = app.confirm.take();
    if matches!(event, Event::Cancel | Event::Revert) {
        app.gate.invalidate();
        if matches!(event, Event::Revert) {
            let addr = app.core.config.read().mixed_listen_addr.clone();
            app.listener = Field::new(addr, "回环地址:端口", window, cx);
            app.message("已恢复当前监听地址");
        } else {
            app.message("已取消本次操作");
        }
        return Ok(());
    }
    ensure!(
        app.core.engine_status() == view.status,
        "监听状态已变化，请重新检查"
    );
    let action = match event {
        Event::Check => {
            let edit = app
                .listener
                .checked_edit(window, cx)
                .context("请先完成输入法编辑")?;
            let (revision, mut candidate) = app.core.config_snapshot();
            ensure!(
                revision == view.frame.revision,
                "配置已变化，请重新检查地址"
            );
            let next = edit.raw.trim();
            if next == candidate.mixed_listen_addr {
                app.gate.invalidate();
                app.message("监听地址没有变化");
                return Ok(());
            }
            candidate.mixed_listen_addr = next.to_owned();
            candidate.validate()?;
            app.message("地址格式有效，应用时将检查端口是否可用。");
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
                "地址或监听状态已变化，请重新检查"
            );
            review.action.clone()
        }
        Event::Cancel | Event::Revert => unreachable!(),
    };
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
        Action::Mixed => proxyfiter_core::EngineMode::MixedInbound,
        Action::Pac => proxyfiter_core::EngineMode::SystemProxyPac,
        Action::Start | Action::Stop => {
            ensure!(
                view.control().as_ref() == Some(&action),
                "当前监听状态不允许此操作"
            );
            view.mode
        }
        Action::Rebind(_) => view.mode,
    };
    ensure!(
        app.descriptors
            .iter()
            .any(|d| d.mode == mode && d.stage == ImplementationStage::Real),
        "当前引擎不可用"
    );
    submit(app, view, action, window, cx)
}

fn submit(
    app: &mut ProxyFiterApp,
    view: View,
    action: Action,
    window: &mut Window,
    cx: &mut Context<ProxyFiterApp>,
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
    cx.spawn_in(window, async move |weak, cx| {
        let outcome = task.await;
        // Closing a window may discard this delivery, never an accepted command.
        let _ = weak.update_in(cx, |app, window, cx| {
            let delivery = app.gate.finish(
                id,
                app.core.command_state(),
                app.core.config_revision(),
                outcome,
            );
            if let Some(delivery) = delivery {
                if delivery.changed {
                    app.tester.result = None;
                    app.pending_import = None;
                }
                match delivery.result {
                    Ok(()) if delivery.same_visit => {
                        if matches!(action, Action::Rebind(_))
                            && !action.unchanged(app.listener.checked_edit(window, cx).as_ref())
                        {
                            app.message("已保存上次确认的地址，当前输入已变化，请重新检查。");
                        } else {
                            app.message(action.success());
                        }
                    }
                    Err(error) if delivery.same_visit => app.error(error),
                    Err(error) => app.listener_failure = Some(format!("上次监听操作失败：{error}")),
                    Ok(()) => {}
                }
            }
            cx.notify();
        });
    })
    .detach();
    Ok(())
}
