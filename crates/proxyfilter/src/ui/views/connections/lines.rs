//! The list as lines: plain connections, or programs with theirs below them.
use super::speeds::Speed;
use super::view::{Focus, View};
use super::{display, visible, ConnSort};
use crate::ui::ProxyFilterApp;
use gpui_kit::App;
use proxyfilter_core::{ConnectionRecord, ConnectionState, RuleAction, RuleSource};
use std::collections::HashMap;

/// One program and its listed connections, in list order.
pub(super) struct Program<'a> {
    pub key: String,
    pub rows: Vec<&'a ConnectionRecord>,
    pub open: bool,
    pub speed: Speed,
    pub down: u64,
    pub up: u64,
    pub active: usize,
    /// Some connection here is sent somewhere by a rule of the user's.
    pub routed: bool,
}

/// Whether a rule sent this connection anywhere other than straight out: to
/// a proxy or an adapter, or a rule the user wrote blocked it.
pub(super) fn by_rule(row: &ConnectionRecord) -> bool {
    let label = row.action_label.as_str();
    match row.rule_source {
        RuleSource::User => !label.is_empty() && label != RuleAction::Direct.summary(),
        RuleSource::Default => {
            !label.is_empty()
                && label != RuleAction::Direct.summary()
                && label != RuleAction::Block.summary()
        }
        _ => false,
    }
}

impl<'a> Program<'a> {
    pub(super) fn first(&self) -> &'a ConnectionRecord {
        self.rows[0]
    }
}

pub(super) enum Line<'a> {
    Program(Program<'a>),
    Conn {
        row: &'a ConnectionRecord,
        /// Listed under its program.
        child: bool,
    },
}

impl Line<'_> {
    pub(super) fn focus(&self) -> Focus {
        match self {
            Self::Program(program) => Focus::Program(program.key.clone()),
            Self::Conn { row, .. } => Focus::Conn(row.id),
        }
    }
}

/// Programs are told apart by file, and by name where the file is unknown.
pub(super) fn program_key(row: &ConnectionRecord) -> String {
    if row.process_path.is_empty() {
        display::process_name(row).to_lowercase()
    } else {
        row.process_path.to_lowercase()
    }
}

pub(super) fn programs<'a>(
    rows: Vec<&'a ConnectionRecord>,
    sort: ConnSort,
    desc: bool,
    view: &View,
    unfold: bool,
) -> Vec<Program<'a>> {
    let mut place: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<Program> = Vec::new();
    for row in rows {
        let key = program_key(row);
        let at = *place.entry(key.clone()).or_insert_with(|| {
            out.push(Program {
                open: unfold || view.open.contains(&key),
                key,
                rows: Vec::new(),
                speed: Speed::default(),
                down: 0,
                up: 0,
                active: 0,
                routed: false,
            });
            out.len() - 1
        });
        let program = &mut out[at];
        program.speed = program.speed.plus(view.speed(row.id));
        program.down = program.down.saturating_add(row.down_bytes);
        program.up = program.up.saturating_add(row.up_bytes);
        program.active += usize::from(row.state == ConnectionState::Active);
        program.routed |= by_rule(row);
        program.rows.push(row);
    }
    // Unsorted, programs still talking come first, then those routed by a rule,
    // then by traffic. Amounts compare as the program's total; anything else
    // keeps the place of the program's first connection. A held order
    // overrides all of these.
    if sort == ConnSort::Default && !view.order_held() {
        out.sort_by_key(|p| {
            (
                p.active == 0,
                !p.routed,
                std::cmp::Reverse(p.down.saturating_add(p.up)),
            )
        });
        if !desc {
            out.reverse();
        }
    }
    let total: Option<fn(&Program) -> u64> = match sort {
        _ if view.order_held() => None,
        ConnSort::DownBytes => Some(|p| p.down),
        ConnSort::UpBytes => Some(|p| p.up),
        ConnSort::DownRate => Some(|p| p.speed.down),
        ConnSort::UpRate => Some(|p| p.speed.up),
        _ => None,
    };
    if let Some(total) = total {
        out.sort_by(|a, b| {
            let order = total(a).cmp(&total(b));
            if desc {
                order.reverse()
            } else {
                order
            }
        });
    }
    view.keep_programs(&mut out, |program| &program.key);
    out
}

/// The programs of the list as they stand on screen, top to bottom.
pub(super) fn program_order(app: &ProxyFilterApp, cx: &App) -> Vec<String> {
    lines(app, cx)
        .iter()
        .filter_map(|line| match line {
            Line::Program(program) => Some(program.key.clone()),
            Line::Conn { row, child: false } => Some(program_key(row)),
            Line::Conn { child: true, .. } => None,
        })
        .collect()
}

/// A program with a single connection needs no line of its own.
fn into_lines(programs: Vec<Program>) -> Vec<Line> {
    let mut out = Vec::new();
    for program in programs {
        if program.rows.len() == 1 {
            out.push(Line::Conn {
                row: program.first(),
                child: false,
            });
            continue;
        }
        let rows = if program.open {
            program.rows.clone()
        } else {
            Vec::new()
        };
        out.push(Line::Program(program));
        out.extend(rows.into_iter().map(|row| Line::Conn { row, child: true }));
    }
    out
}

/// Every line on screen, in order. A search opens all programs, so what it
/// found is in sight.
pub(super) fn lines<'a>(app: &'a ProxyFilterApp, cx: &App) -> Vec<Line<'a>> {
    let rows = visible(app, cx);
    if !app.conn_view.grouped {
        return rows
            .into_iter()
            .map(|row| Line::Conn { row, child: false })
            .collect();
    }
    let searching = !app.conn_search.text(cx).is_empty();
    into_lines(programs(
        rows,
        app.conn_sort,
        app.conn_sort_desc,
        &app.conn_view,
        searching,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::prefs::UiPrefs;

    fn row(id: u64, path: &str, down: u64) -> ConnectionRecord {
        let mut row = super::super::tests::row(id);
        row.pid = 7;
        row.process_name = path.rsplit('/').next().unwrap().into();
        row.process_path = path.into();
        row.down_bytes = down;
        row
    }

    #[test]
    fn a_held_program_stays_put_when_the_connection_that_placed_it_goes() {
        let mut view = View::new(&UiPrefs::default());
        view.hold_for_test(vec![1, 2, 3], vec!["/opt/web".into(), "/opt/chat".into()]);
        // Connection 1 has closed and dropped out; web's other one is last.
        let records = [row(2, "/opt/chat", 1), row(3, "/opt/web", 1)];
        let keys: Vec<String> = programs(
            records.iter().collect(),
            ConnSort::Default,
            true,
            &view,
            false,
        )
        .into_iter()
        .map(|program| program.key)
        .collect();
        assert_eq!(keys, ["/opt/web", "/opt/chat"]);
    }

    #[test]
    fn unsorted_programs_put_live_then_ruled_then_busy_ones_first() {
        let view = View::new(&UiPrefs::default());
        let straight = |id, path, down, state| {
            let mut row = row(id, path, down);
            row.action_label = RuleAction::Direct.summary();
            row.state = state;
            row
        };
        let mut ruled_closed = row(4, "/opt/browser", 1);
        ruled_closed.action_label = RuleAction::Proxy("node".into()).summary();
        ruled_closed.state = ConnectionState::Closed;
        let mut ruled_live = row(5, "/opt/app", 1);
        ruled_live.action_label = RuleAction::Proxy("node".into()).summary();
        ruled_live.state = ConnectionState::Active;
        let records = [
            straight(1, "/opt/idle", 900, ConnectionState::Closed),
            straight(2, "/opt/small", 10, ConnectionState::Active),
            straight(3, "/opt/big", 500, ConnectionState::Active),
            ruled_closed,
            ruled_live,
        ];
        let keys: Vec<String> = programs(
            records.iter().collect(),
            ConnSort::Default,
            true,
            &view,
            false,
        )
        .into_iter()
        .map(|program| program.key)
        .collect();
        assert_eq!(
            keys,
            [
                "/opt/app",
                "/opt/big",
                "/opt/small",
                "/opt/browser",
                "/opt/idle"
            ]
        );
    }

    #[test]
    fn programs_fold_their_connections_and_compare_by_total() {
        let mut view = View::new(&UiPrefs::default());
        let records = [
            row(1, "/opt/web", 10),
            row(2, "/opt/chat", 25),
            row(3, "/OPT/WEB", 20),
        ];
        let brief = |view: &View, sort| -> Vec<String> {
            into_lines(programs(records.iter().collect(), sort, true, view, false))
                .iter()
                .map(|line| match line {
                    Line::Program(p) => format!("{} {}", p.key, p.down),
                    Line::Conn { row, child } => {
                        format!("{}{}", row.id, if *child { "+" } else { "" })
                    }
                })
                .collect()
        };
        assert_eq!(brief(&view, ConnSort::Default), ["/opt/web 30", "2"]);
        view.open.insert("/opt/web".into());
        assert_eq!(
            brief(&view, ConnSort::DownBytes),
            ["/opt/web 30", "1+", "3+", "2"]
        );
    }
}
