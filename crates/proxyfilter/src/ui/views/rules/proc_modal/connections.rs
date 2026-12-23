//! Tab 在线连接: find a program through what it is talking to.
use super::rows::{self, Cell};
use super::select::Program;
use super::ProcModalState;
use crate::i18n::rules::{pickers as ptr, programs as tr};
use crate::ui::views::connections::table::endpoint_cell;
use crate::ui::widgets::dense_table::{self as dt, Col};
use crate::ui::ProxyFilterApp;
use gpui_kit::*;
use proxyfilter_engine::{ConnectionTable, ProcessNode, SocketState};
use std::collections::HashMap;

/// One kernel socket together with the file of the program that owns it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ConnRow {
    pub program: Program,
    pub pid: u32,
    pub target: String,
    pub protocol: &'static str,
    pub state: Option<SocketState>,
    /// It has a peer, rather than only waiting for one.
    pub connected: bool,
}

/// Socket rows name only the executable; the process list adds its folder.
/// Connected sockets come first, then by program and destination.
pub(super) fn rows_from(table: &ConnectionTable, nodes: &[ProcessNode]) -> Vec<ConnRow> {
    let paths: HashMap<u32, &str> = nodes.iter().map(|n| (n.pid, n.path.as_str())).collect();
    let mut rows: Vec<ConnRow> = table
        .items
        .iter()
        .map(|item| ConnRow {
            program: Program::new(
                item.process.clone(),
                paths.get(&item.pid).copied().unwrap_or_default(),
            ),
            pid: item.pid,
            target: item.remote.unwrap_or(item.local).to_string(),
            protocol: item.protocol.label(),
            state: item.state,
            connected: item.remote.is_some()
                && item.state.is_none_or(|state| {
                    matches!(state, SocketState::Established | SocketState::Connecting)
                }),
        })
        .collect();
    rows.sort_by_cached_key(|row| {
        (
            !row.connected,
            row.program.name.is_empty(),
            row.program.key(),
            row.target.clone(),
        )
    });
    rows
}

fn matches(row: &ConnRow, needle: &str) -> bool {
    needle.is_empty()
        || row.program.name.to_lowercase().contains(needle)
        || row.program.path.to_lowercase().contains(needle)
        || row.target.contains(needle)
        || row.pid.to_string().contains(needle)
        || row.protocol.to_lowercase().contains(needle)
}

fn filtered<'a>(modal: &'a ProcModalState, query: &str) -> Vec<&'a ConnRow> {
    let needle = query.trim().to_lowercase();
    modal
        .connections
        .iter()
        .filter(|row| (!modal.open_only || row.connected) && matches(row, &needle))
        .collect()
}

pub(super) fn visible(modal: &ProcModalState, query: &str) -> Vec<Program> {
    filtered(modal, query)
        .into_iter()
        .map(|row| row.program.clone())
        .collect()
}

pub(super) fn connected_count(modal: &ProcModalState) -> usize {
    modal.connections.iter().filter(|row| row.connected).count()
}

const COLS: [Col; 6] = [
    Col::grow_by(170., 1.),
    Col::grow_by(170., 1.),
    Col::fixed(62.),
    Col::fixed(76.),
    Col::grow_by(150., 1.4),
    Col::fixed(74.).end(),
];

fn state_label(state: Option<SocketState>) -> &'static str {
    match state {
        Some(SocketState::Listen) => ptr::listening(),
        Some(SocketState::Established) => ptr::established(),
        Some(SocketState::Connecting) => ptr::connecting(),
        Some(SocketState::Closing) => ptr::closing(),
        Some(SocketState::Other) => ptr::other(),
        None => "—",
    }
}

pub(super) fn table(
    modal: &ProcModalState,
    query: &str,
    cx: &Context<ProxyFilterApp>,
) -> AnyElement {
    let count = filtered(modal, query).len();
    if count == 0 {
        return rows::nothing(modal, modal.connections.is_empty(), cx);
    }
    let labels = [
        tr::col_program(),
        tr::col_target(),
        tr::col_protocol(),
        tr::col_state(),
        tr::col_path(),
        "PID",
    ];
    rows::table(
        &COLS,
        labels.map(dt::label).into(),
        count,
        &modal.scroll,
        cx,
        |modal, query, range, cx| {
            let list = filtered(modal, query);
            range
                .filter_map(|ix| Some((ix, *list.get(ix)?)))
                .map(|(ix, row)| {
                    let cells: Vec<Cell> = vec![
                        rows::name_cell(&row.program, None, cx),
                        endpoint_cell(&row.target).into_any_element(),
                        div().child(row.protocol).into_any_element(),
                        dt::muted(state_label(row.state), cx).into_any_element(),
                        rows::path_cell(&row.program.path, cx),
                        dt::muted(rows::pid_text(&[row.pid]), cx).into_any_element(),
                    ];
                    rows::row(modal, ix, &row.program, Some(row.pid), &COLS, cells, cx)
                })
                .collect()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxyfilter_core::TransportProtocol;
    use proxyfilter_engine::SystemConnection;

    #[::core::prelude::v1::test]
    fn sockets_gain_the_program_folder_and_connected_ones_come_first() {
        let socket = |process: &str, pid, remote: Option<&str>, state| SystemConnection {
            protocol: TransportProtocol::Tcp,
            local: "127.0.0.1:5000".parse().unwrap(),
            remote: remote.map(|r| r.parse().unwrap()),
            state,
            pid,
            process: process.into(),
        };
        let table = ConnectionTable {
            items: vec![
                socket("a", 1, None, Some(SocketState::Listen)),
                socket("", 0, Some("192.0.2.9:443"), Some(SocketState::Established)),
                socket(
                    "b",
                    2,
                    Some("192.0.2.1:443"),
                    Some(SocketState::Established),
                ),
                socket("b", 2, Some("192.0.2.1:80"), Some(SocketState::Closing)),
            ],
            ..Default::default()
        };
        let nodes = [ProcessNode {
            pid: 2,
            parent: 1,
            name: "b".into(),
            path: "/opt/b/b".into(),
        }];
        let rows = rows_from(&table, &nodes);
        let brief: Vec<_> = rows
            .iter()
            .map(|r| (r.program.name.as_str(), r.connected))
            .collect();
        assert_eq!(brief, [("b", true), ("", true), ("a", false), ("b", false)]);
        assert_eq!(rows[0].program.path, "/opt/b/b");
        assert_eq!(rows[0].target, "192.0.2.1:443");
        assert!(matches(&rows[0], "opt/b"));
        assert!(!rows[1].program.usable());
    }
}
