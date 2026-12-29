//! Tab 本程序最近连接: live and recently closed connections from this session's
//! snapshot, with status pills, action/rule labels, and host/program picking.
use super::rows::{self, column, Cell, Layout, Sheet};
use super::select::Program;
use super::{ConnPick, ProcModalState};
use crate::i18n::connections as conn_tr;
use crate::i18n::rules::programs as tr;
use crate::ui::views::connections::display;
use crate::ui::views::connections::table::endpoint_cell;
use crate::ui::widgets::columns;
use crate::ui::widgets::dense_table::{self as dt, Col};
use crate::ui::widgets::pill::{tag_pill, TagTone};
use crate::ui::ProxyFilterApp;
use gpui_kit::*;
use proxyfilter_core::{ConnectionRecord, ConnectionState};
use std::borrow::Cow;

#[derive(Debug, Clone)]
pub(super) struct RecentItem {
    pub pick: ConnPick,
    pub pid: u32,
    pub endpoint: String,
    pub protocol: &'static str,
    pub state: ConnectionState,
    pub action_rule: String,
}

pub(super) fn rows_from(
    records: &[ConnectionRecord],
    names: &display::ProxyNames,
) -> Vec<RecentItem> {
    records
        .iter()
        .map(|row| {
            let endpoint = display::endpoint(&row.dst_host, row.dst_port);
            let host = if row.dst_host.is_empty() {
                row.dst_ip.map(|ip| ip.to_string())
            } else {
                Some(row.dst_host.clone())
            };
            let port = (row.dst_port != 0).then_some(row.dst_port);
            let program = Program::new(row.process_name.clone(), row.process_path.clone());
            let action = display::action_named(row, names);
            let rule = display::rule(row);
            RecentItem {
                pick: ConnPick {
                    key: format!("recent:{}", row.id),
                    label: endpoint.clone(),
                    host,
                    port,
                    program,
                },
                pid: row.pid,
                endpoint,
                protocol: row.protocol.label(),
                state: row.state,
                action_rule: format!("{action} · {rule}"),
            }
        })
        .collect()
}

fn matches(row: &RecentItem, needle: &str) -> bool {
    needle.is_empty()
        || row.pick.program.named(needle)
        || row.pick.program.path.to_lowercase().contains(needle)
        || row.endpoint.to_lowercase().contains(needle)
        || row.pid.to_string().contains(needle)
        || row.protocol.to_lowercase().contains(needle)
        || row.action_rule.to_lowercase().contains(needle)
}

pub(super) fn filtered<'a>(modal: &'a ProcModalState, query: &str) -> Vec<&'a RecentItem> {
    let needle = query.trim().to_lowercase();
    modal
        .recent
        .iter()
        .filter(|row| matches(row, &needle))
        .collect()
}

pub(super) fn visible_picks(modal: &ProcModalState, query: &str) -> Vec<ConnPick> {
    filtered(modal, query)
        .into_iter()
        .map(|row| row.pick.clone())
        .collect()
}

pub(super) fn visible(modal: &ProcModalState, query: &str) -> Vec<Program> {
    filtered(modal, query)
        .into_iter()
        .map(|row| row.pick.program.clone())
        .collect()
}

pub(super) fn count(modal: &ProcModalState) -> usize {
    modal.recent.len()
}

const LAYOUT: Layout = Layout {
    key: "pick_modal_recent",
    columns: &[
        column("program", Col::grow_by(170., 1.), 0),
        column("target", Col::grow_by(170., 1.1), 0),
        column("proto", Col::fixed(62.), 4),
        column("state", Col::fixed(88.), 3),
        column("rule", Col::grow_by(170., 1.3), 1),
        column("pid", Col::fixed(74.).end(), 5),
    ],
};

fn state_pill(state: ConnectionState, cx: &App) -> AnyElement {
    let tone = match state {
        ConnectionState::Active => TagTone::Success,
        ConnectionState::Closed => TagTone::Neutral,
        ConnectionState::Blocked => TagTone::Warning,
        ConnectionState::Error => TagTone::Danger,
    };
    tag_pill(display::state_label(state), tone, cx).into_any_element()
}

fn natural(sheet: &mut Sheet, list: &[&RecentItem], cx: &App) {
    let natural = &mut sheet.natural;
    columns::content(
        natural,
        cx,
        "program",
        list.iter()
            .map(|r| Cow::Owned(rows::name_text(&r.pick.program))),
        rows::NAME_CHROME,
    );
    columns::content(
        natural,
        cx,
        "target",
        list.iter().map(|r| Cow::Borrowed(r.endpoint.as_str())),
        0.,
    );
    columns::content(
        natural,
        cx,
        "rule",
        list.iter().map(|r| Cow::Borrowed(r.action_rule.as_str())),
        0.,
    );
}

pub(super) fn table(
    app: &ProxyFilterApp,
    modal: &ProcModalState,
    query: &str,
    room: f32,
    cx: &Context<ProxyFilterApp>,
) -> AnyElement {
    let list = filtered(modal, query);
    let count = list.len();
    if count == 0 {
        return rows::nothing(modal, modal.recent.is_empty(), cx);
    }
    let labels = [
        tr::col_program(),
        tr::col_target(),
        tr::col_protocol(),
        tr::col_state(),
        conn_tr::action_rule(),
        "PID",
    ];
    let mut sheet = Sheet::new(LAYOUT, room, &labels, cx);
    natural(&mut sheet, &list, cx);
    rows::table(
        app,
        sheet,
        count,
        &modal.scroll,
        cx,
        |modal, query, range, shown, cx| {
            let list = filtered(modal, query);
            range
                .filter_map(|ix| Some((ix, *list.get(ix)?)))
                .map(|(ix, row)| {
                    let cells: Vec<Cell> = vec![
                        rows::name_cell(&row.pick.program, 1, None, cx),
                        endpoint_cell(&row.endpoint).into_any_element(),
                        div().child(row.protocol).into_any_element(),
                        state_pill(row.state, cx),
                        dt::muted(row.action_rule.clone(), cx).into_any_element(),
                        dt::muted(rows::pid_text(&[row.pid]), cx).into_any_element(),
                    ];
                    rows::conn_row(
                        modal,
                        ix,
                        &row.pick,
                        Some(row.pid),
                        LAYOUT,
                        shown,
                        cells,
                        cx,
                    )
                })
                .collect()
        },
    )
}
