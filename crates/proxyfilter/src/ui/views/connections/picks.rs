//! Picking lines with the keyboard and the menus: the focused line shows its
//! details, ticked connections are what copying and rule making act on.
use super::batch_bar::visible_ids;
use super::lines::{lines, program_key, Line};
use super::view::Focus;
use super::{batch, display, tr, visible};
use crate::i18n::desk;
use crate::ui::views::rules::proc_modal::{ProcModalTarget, Program, Source};
use crate::ui::ProxyFilterApp;
use gpui_kit::*;
use proxyfilter_core::ConnectionRecord;

/// How far a key moves the focused line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum Step {
    By(isize),
    Screen(isize),
    First,
    Last,
}

/// Lines one Page Up or Page Down passes.
const SCREEN: isize = 12;

/// Index to land on among `count` lines, starting from `at`.
fn target(step: Step, at: Option<usize>, count: usize) -> usize {
    let last = count.saturating_sub(1);
    let by = |n: isize| match at {
        Some(at) => at.saturating_add_signed(n).min(last),
        None => 0,
    };
    match step {
        Step::By(n) => by(n),
        Step::Screen(n) => by(n * SCREEN),
        Step::First => 0,
        Step::Last => last,
    }
}

pub(in crate::ui) fn step(
    app: &mut ProxyFilterApp,
    step: Step,
    extend: bool,
    cx: &mut Context<ProxyFilterApp>,
) {
    if app.conn_view.log || app.conn_view.history {
        return;
    }
    let places: Vec<Focus> = lines(app, cx).iter().map(Line::focus).collect();
    if places.is_empty() {
        return;
    }
    let at = app
        .conn_view
        .focus
        .as_ref()
        .and_then(|focus| places.iter().position(|place| place == focus));
    let to = target(step, at, places.len());
    let from = at.unwrap_or(to);
    if extend {
        let (low, high) = (from.min(to), from.max(to));
        for place in &places[low..=high] {
            if let Focus::Conn(id) = place {
                app.conn_batch.tick(*id);
            }
        }
        app.sync_conn_hold();
    }
    app.conn_view.focus = Some(places[to].clone());
    app.conn_view.menu_focus = false;
    app.conn_scroll.scroll_to_item(to, ScrollStrategy::Nearest);
    cx.notify();
}

pub(in crate::ui) fn tick_all(app: &mut ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> bool {
    let ids = visible_ids(app, cx);
    app.conn_batch.select_visible(&ids);
    app.sync_conn_hold();
    cx.notify();
    true
}

/// The connections an action means: every ticked one, or the focused line.
/// With `here` the ticks only count when the focused line is among them, as a
/// menu opened on another line is about that line.
fn picked<'a>(app: &'a ProxyFilterApp, here: bool, cx: &App) -> Vec<&'a ConnectionRecord> {
    let rows = visible(app, cx);
    let on_ticks =
        matches!(app.conn_view.focus, Some(Focus::Conn(id)) if app.conn_batch.is_selected(id));
    if !app.conn_batch.is_empty() && (on_ticks || !here) {
        return rows
            .into_iter()
            .filter(|row| app.conn_batch.is_selected(row.id))
            .collect();
    }
    match &app.conn_view.focus {
        Some(Focus::Conn(id)) => rows.into_iter().filter(|row| row.id == *id).collect(),
        Some(Focus::Program(key)) => rows
            .into_iter()
            .filter(|row| program_key(row) == *key)
            .collect(),
        None => Vec::new(),
    }
}

pub(in crate::ui) fn copy_picks(
    app: &mut ProxyFilterApp,
    cx: &mut Context<ProxyFilterApp>,
) -> bool {
    let rows = picked(app, false, cx);
    if rows.is_empty() {
        return false;
    }
    let (text, count) = (batch::summary(&rows), rows.len());
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    app.message(tr::batch_copied(count));
    cx.notify();
    true
}

/// Escape: ticks first, then the focused line. False when nothing was picked.
pub(in crate::ui) fn clear_picks(
    app: &mut ProxyFilterApp,
    cx: &mut Context<ProxyFilterApp>,
) -> bool {
    if !app.conn_batch.is_empty() {
        app.conn_batch.clear();
        app.sync_conn_hold();
    } else if app.conn_view.focus.take().is_none() {
        return false;
    }
    cx.notify();
    true
}

/// Space: tick or untick the focused connection, or all of a program's.
pub(in crate::ui) fn tick_pick(app: &mut ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> bool {
    match app.conn_view.focus.clone() {
        Some(Focus::Conn(id)) => app.conn_batch.toggle(id, false, &[]),
        Some(Focus::Program(key)) => {
            tick_program(app, &key, cx);
            return true;
        }
        None => return false,
    }
    app.sync_conn_hold();
    cx.notify();
    true
}

/// Tick every listed connection of one program, or untick them all when they
/// already are.
pub(super) fn tick_program(app: &mut ProxyFilterApp, key: &str, cx: &mut Context<ProxyFilterApp>) {
    let ids: Vec<u64> = visible(app, cx)
        .into_iter()
        .filter(|row| program_key(row) == key)
        .map(|row| row.id)
        .collect();
    if ids.iter().all(|id| app.conn_batch.is_selected(*id)) {
        app.conn_batch.clear_visible(&ids);
    } else {
        app.conn_batch.select_visible(&ids);
    }
    app.sync_conn_hold();
    cx.notify();
}

/// Enter: open the details, or fold a program.
pub(in crate::ui) fn open_pick(app: &mut ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> bool {
    match app.conn_view.focus.clone() {
        Some(Focus::Conn(_)) => {
            let shown = !app.desk.details;
            app.set_details(shown);
        }
        Some(Focus::Program(key)) => fold(app, &key),
        None => return false,
    }
    cx.notify();
    true
}

pub(super) fn fold(app: &mut ProxyFilterApp, key: &str) {
    if !app.conn_view.open.remove(key) {
        app.conn_view.open.insert(key.to_owned());
    }
}

/// Right opens the focused program; Left closes it, also from inside it.
pub(in crate::ui) fn unfold(
    app: &mut ProxyFilterApp,
    open: bool,
    cx: &mut Context<ProxyFilterApp>,
) -> bool {
    if !app.conn_view.grouped || app.conn_view.log || app.conn_view.history {
        return false;
    }
    let key = match app.conn_view.focus.clone() {
        Some(Focus::Program(key)) => key,
        Some(Focus::Conn(id)) if !open => {
            let Some(key) = visible(app, cx)
                .into_iter()
                .find(|row| row.id == id)
                .map(program_key)
                .filter(|key| app.conn_view.open.contains(key))
            else {
                return false;
            };
            key
        }
        _ => return false,
    };
    if open {
        app.conn_view.open.insert(key);
    } else {
        app.conn_view.open.remove(&key);
        app.conn_view.focus = Some(Focus::Program(key));
    }
    cx.notify();
    true
}

/// Whether no program is left to open.
pub(in crate::ui) fn all_open(app: &ProxyFilterApp, cx: &App) -> bool {
    let mut any = false;
    for line in lines(app, cx) {
        if let Line::Program(program) = line {
            if !program.open {
                return false;
            }
            any = true;
        }
    }
    any
}

pub(in crate::ui) fn fold_all(app: &mut ProxyFilterApp, close: bool, cx: &App) {
    if close {
        app.conn_view.open.clear();
    } else {
        let keys: Vec<String> = visible(app, cx).into_iter().map(program_key).collect();
        app.conn_view.open.extend(keys);
    }
}

/// Hand the programs of the picked connections to the program picker, where
/// more can be added before the rule is made.
pub(super) fn make_rule(
    app: &mut ProxyFilterApp,
    here: bool,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let programs: Vec<Program> = picked(app, here, cx)
        .into_iter()
        .map(|row| Program::new(row.process_name.clone(), row.process_path.clone()))
        .filter(Program::usable)
        .collect();
    if programs.is_empty() {
        app.warn(crate::i18n::rules::programs::no_program_ticked());
        cx.notify();
        return;
    }
    app.open_program_picker(
        ProcModalTarget::QuickCreate,
        Source::Running,
        programs,
        window,
        cx,
    );
}

/// Everything the details panel says about the picked connections, as text.
pub(super) fn copy_details(app: &mut ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) {
    let rows = picked(app, true, cx);
    let text = rows
        .iter()
        .map(|row| {
            display::details(row)
                .into_iter()
                .map(|(name, value)| format!("{name}: {value}"))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    let count = rows.len();
    if count == 0 {
        return;
    }
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    app.message(desk::copied_details(count));
    cx.notify();
}

/// Disconnect every active picked connection (all ticked rows when `here` is
/// false or the focused line is among the ticks; otherwise the focused row or
/// program's active connections).
pub(super) fn disconnect_picks(
    app: &mut ProxyFilterApp,
    here: bool,
    cx: &mut Context<ProxyFilterApp>,
) {
    let ids: Vec<u64> = picked(app, here, cx)
        .into_iter()
        .filter(|row| row.state == proxyfilter_core::ConnectionState::Active)
        .map(|row| row.id)
        .collect();
    disconnect_ids(app, &ids, cx);
}

pub(super) fn disconnect_one(app: &mut ProxyFilterApp, id: u64, cx: &mut Context<ProxyFilterApp>) {
    disconnect_ids(app, &[id], cx);
}

pub(super) fn disconnect_program(
    app: &mut ProxyFilterApp,
    key: &str,
    cx: &mut Context<ProxyFilterApp>,
) {
    let ids: Vec<u64> = visible(app, cx)
        .into_iter()
        .filter(|row| {
            row.state == proxyfilter_core::ConnectionState::Active && program_key(row) == key
        })
        .map(|row| row.id)
        .collect();
    disconnect_ids(app, &ids, cx);
}

fn disconnect_ids(app: &mut ProxyFilterApp, ids: &[u64], cx: &mut Context<ProxyFilterApp>) {
    let closed = app.core.telemetry.close_connections(ids);
    if closed == 0 {
        app.warn(desk::no_active_conn());
    } else {
        app.message(desk::disconnected_n(closed));
    }
    cx.notify();
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn control_blocker_text(
    block: proxyfilter_engine::process_control::ControlBlock,
) -> &'static str {
    use proxyfilter_engine::process_control::ControlBlock;
    match block {
        ControlBlock::UnknownPid => desk::process_unknown_pid(),
        ControlBlock::SelfProcess | ControlBlock::ProtectedSystem => desk::process_protected(),
        ControlBlock::MissingExecutable => desk::process_missing_exe(),
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn request_process_action(
    app: &mut ProxyFilterApp,
    pid: u32,
    name: String,
    path: String,
    restart: bool,
    cx: &mut Context<ProxyFilterApp>,
) {
    let blocker = if restart {
        proxyfilter_engine::process_control::restart_blocker(pid, &name, &path)
    } else {
        proxyfilter_engine::process_control::stop_blocker(pid, &name)
    };
    if let Some(block) = blocker {
        app.warn(control_blocker_text(block));
        cx.notify();
        return;
    }
    let shown_name = if name.is_empty() {
        format!("PID {pid}")
    } else {
        name
    };
    app.confirm = Some(if restart {
        crate::ui::Confirm::RestartProcess {
            pid,
            name: shown_name,
            path,
        }
    } else {
        crate::ui::Confirm::StopProcess {
            pid,
            name: shown_name,
            path,
        }
    });
    cx.notify();
}

pub(in crate::ui) fn perform_process_action(
    app: &mut ProxyFilterApp,
    pid: u32,
    name: String,
    path: String,
    restart: bool,
    cx: &mut Context<ProxyFilterApp>,
) {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (app, pid, name, path, restart, cx);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = app.core.telemetry.close_process_connections(pid);
        let target_name = name.clone();
        let target_path = path.clone();
        let task = cx.background_executor().spawn(async move {
            if restart {
                proxyfilter_engine::process_control::restart_process(
                    pid,
                    &target_name,
                    &target_path,
                )
            } else {
                proxyfilter_engine::process_control::stop_process(pid, &target_name, &target_path)
            }
        });
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            let _ = this.update(cx, |app, cx| {
                match outcome {
                    Ok(()) if restart => app.message(desk::process_restarted(&name)),
                    Ok(()) => app.message(desk::process_stopped(&name, pid)),
                    Err(err) => app.warn(desk::process_action_failed(err)),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn steps_start_at_the_top_and_stop_at_both_ends() {
        assert_eq!(target(Step::By(1), None, 5), 0);
        assert_eq!(target(Step::By(1), Some(4), 5), 4);
        assert_eq!(target(Step::By(-1), Some(0), 5), 0);
        assert_eq!(target(Step::Screen(1), Some(3), 40), 15);
        assert_eq!(target(Step::Screen(-1), Some(3), 40), 0);
        assert_eq!(target(Step::Last, Some(1), 40), 39);
        assert_eq!(target(Step::First, Some(30), 40), 0);
    }
}
