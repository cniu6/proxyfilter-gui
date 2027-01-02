//! Taking lines of the live log out of the program: to the clipboard or to a
//! text file, oldest first, with passwords masked.
use super::{category_label, level_name, RENDER_LIMIT};
use crate::i18n::{desk, logs as tr};
use crate::ui::ProxyFilterApp;
use chrono::Local;
use gpui_kit::*;
use proxyfilter_core::mem_log::analysis::ExtraFilters;
use proxyfilter_core::{redact_secrets, MemoryLogEntry};

/// Which lines an action means.
#[derive(Clone, Copy)]
pub(super) enum Which {
    Picked,
    /// Every line the search and the filter let through, listed or not.
    All,
    One(u64),
}

/// The line the list is held at, `None` while it follows the log.
pub(super) fn held(app: &ProxyFilterApp) -> Option<u64> {
    let logs = app.core.telemetry.mem_logs();
    let (_, clears, _) = logs.version();
    let upto = app.log_pick.upto(clears)?;
    // Cleared from another window: nothing is left to hold on to.
    let left = logs.snapshot_upto("", None, 1, Some(upto));
    (!left.entries.is_empty()).then_some(upto)
}

/// The active secondary filters layered on top of search and category.
pub(super) fn extra_filters(app: &ProxyFilterApp) -> ExtraFilters<'_> {
    ExtraFilters {
        level: app.mem_log_level,
        group_key: app.mem_log_group_key.as_deref(),
        app: app.mem_log_app_filter.as_deref(),
    }
}

/// The numbers of the matching lines, newest first, up to `upto`.
fn numbers(app: &ProxyFilterApp, limit: usize, upto: Option<u64>, cx: &App) -> Vec<u64> {
    let query = app.mem_log_search.text(cx);
    let filters = extra_filters(app);
    let fetch = if filters.is_empty() {
        limit
    } else {
        usize::MAX
    };
    app.core
        .telemetry
        .mem_logs()
        .snapshot_upto(&query, app.mem_log_category, fetch, upto)
        .entries
        .into_iter()
        .filter(|entry| filters.matches(entry))
        .take(limit)
        .map(|entry| entry.seq)
        .collect()
}

/// The lines `which` means, oldest first.
fn entries(app: &ProxyFilterApp, which: Which, cx: &App) -> Vec<MemoryLogEntry> {
    let upto = held(app);
    let query = app.mem_log_search.text(cx);
    let filters = extra_filters(app);
    let mut entries = app
        .core
        .telemetry
        .mem_logs()
        .snapshot_upto(&query, app.mem_log_category, usize::MAX, upto)
        .entries;
    if !filters.is_empty() {
        entries.retain(|e| filters.matches(e));
    }
    match which {
        Which::Picked => entries.retain(|e| upto.is_some() && app.log_pick.holds(e.seq)),
        Which::One(seq) => entries.retain(|e| e.seq == seq),
        Which::All => {}
    }
    entries.reverse();
    entries
}

fn line(entry: &MemoryLogEntry) -> String {
    let time = chrono::DateTime::from_timestamp_millis(entry.timestamp_ms as i64)
        .map(|dt| {
            dt.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M:%S%.3f")
                .to_string()
        })
        .unwrap_or_default();
    let target = if entry.target.is_empty() {
        "-"
    } else {
        &entry.target
    };
    format!(
        "{time} {} [{}] {target}: {}",
        level_name(entry.level),
        category_label(entry.category),
        entry.message
    )
}

fn text(app: &ProxyFilterApp, entries: &[MemoryLogEntry], newline: &str) -> String {
    let mut out = String::new();
    for entry in entries {
        out.push_str(&line(entry));
        out.push_str(newline);
    }
    redact_secrets(&out, &app.core.config.read())
}

pub(super) fn copy(app: &mut ProxyFilterApp, which: Which, cx: &mut Context<ProxyFilterApp>) {
    let entries = entries(app, which, cx);
    if entries.is_empty() {
        app.message(tr::nothing());
    } else {
        let text = text(app, &entries, "\n");
        cx.write_to_clipboard(ClipboardItem::new_string(text.trim_end().to_owned()));
        app.success(tr::copied(entries.len()));
    }
    cx.notify();
}

/// Save every matching line where the user picks.
pub(super) fn export(
    app: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let entries = entries(app, Which::All, cx);
    if entries.is_empty() {
        app.message(tr::nothing());
        cx.notify();
        return;
    }
    let count = entries.len();
    // The byte order mark tells older editors on Windows that this is UTF-8.
    let text = format!("\u{feff}{}", text(app, &entries, "\r\n"));
    let name = format!(
        "proxyfilter-log-{}.txt",
        Local::now().format("%Y%m%d-%H%M%S")
    );
    let home = std::env::home_dir().unwrap_or_default();
    let picked = crate::ui::views::profiles::file_dialog::prompt_new_path(&home, &name, cx);
    cx.spawn_in(window, async move |weak, cx| {
        let path = match picked.await {
            Some(Some(path)) => path,
            Some(None) => return,
            // No file dialog, as on Linux without a desktop portal.
            _ => {
                let _ = weak.update(cx, |app, cx| {
                    app.warn(desk::no_dialog());
                    cx.notify();
                });
                return;
            }
        };
        let saved = cx
            .background_executor()
            .spawn(async move { crate::core::save_file(&path, text.as_bytes()) })
            .await;
        let _ = weak.update(cx, |app, cx| {
            match saved {
                Ok(()) => app.success(tr::exported(count)),
                Err(_) => app.warn(desk::export_failed()),
            }
            cx.notify();
        });
    })
    .detach();
}

/// A click on a line. `newest` is the newest line the clicked list showed.
pub(super) fn click(
    app: &mut ProxyFilterApp,
    seq: u64,
    newest: u64,
    keys: Modifiers,
    cx: &mut Context<ProxyFilterApp>,
) {
    let (_, clears, _) = app.core.telemetry.mem_logs().version();
    let upto = held(app).unwrap_or(newest);
    if held(app).is_none() {
        app.log_pick.clear();
    }
    let listed = numbers(app, RENDER_LIMIT, Some(upto), cx);
    app.log_pick
        .click(seq, &listed, clears, keys.secondary(cx), keys.shift);
    cx.notify();
}

/// Ctrl+A and Ctrl+C on the live log. False leaves the key to others.
pub(in crate::ui) fn shortcut(
    app: &mut ProxyFilterApp,
    key: &str,
    cx: &mut Context<ProxyFilterApp>,
) -> bool {
    match key {
        "a" => {
            let (_, clears, _) = app.core.telemetry.mem_logs().version();
            let listed = numbers(app, usize::MAX, held(app), cx);
            app.log_pick.all(&listed, clears);
            cx.notify();
            !listed.is_empty()
        }
        "c" if held(app).is_some() => {
            copy(app, Which::Picked, cx);
            true
        }
        _ => false,
    }
}

/// Escape drops the picks. False when there were none.
pub(in crate::ui) fn escape(app: &mut ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> bool {
    if held(app).is_none() {
        return false;
    }
    app.log_pick.clear();
    cx.notify();
    true
}
