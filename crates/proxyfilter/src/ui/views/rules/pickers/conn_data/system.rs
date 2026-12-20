//! 「系统连接」 rows from one kernel snapshot, filtered and sliced purely.
use super::{app_term, cap_name, PickedConn, PickedKey};
use crate::i18n::rules::pickers as tr;
use proxyfilter_engine::{ConnectionTable, SocketState, SystemConnection};
use std::net::SocketAddr;

/// UI row cap for the system table; the engine snapshot is already bounded
/// by `MAX_CONNECTIONS`, this keeps one frame cheap on busy hosts.
pub(in crate::ui::views::rules) const SYS_ROW_LIMIT: usize = 4096;

/// One row with its original table index for identity.
pub(in crate::ui::views::rules) struct SysRow {
    /// Index into `ConnectionTable::items`; the batch is replaced wholesale
    /// on re-read and the selection is cleared at the same time.
    pub index: usize,
    pub process_label: String,
    pub host_label: String,
    pub port_label: String,
    pub protocol_label: &'static str,
    pub state_label: &'static str,
    pub picked: PickedConn,
}

/// Filtered total, one visible slice and the snapshot's own counters.
pub(in crate::ui::views::rules) struct SysFilter {
    /// Matches capped at `SYS_ROW_LIMIT`; drives the virtual list height and count.
    pub total: usize,
    /// True when matches exceed the UI cap.
    pub capped: bool,
    pub rows: Vec<SysRow>,
    /// Kernel-side truncation reported by the engine snapshot.
    pub truncated: bool,
    pub unknown_owners: usize,
}

fn sys_visible(item: &SystemConnection, established_only: bool, exclude_loopback: bool) -> bool {
    if established_only
        && item
            .state
            .is_some_and(|state| state != SocketState::Established)
    {
        // UDP rows carry no TCP state and always stay visible.
        return false;
    }
    !(exclude_loopback && is_loopback(item))
}

fn is_loopback(item: &SystemConnection) -> bool {
    match item.remote {
        Some(remote) => remote.ip().is_loopback(),
        None => item.local.ip().is_loopback(),
    }
}

fn endpoint_text(addr: SocketAddr) -> String {
    format!("{}:{}", addr.ip(), addr.port())
}

fn sys_matches(item: &SystemConnection, needle: &str) -> bool {
    needle.is_empty()
        || item.process.to_lowercase().contains(needle)
        || item.protocol.label().to_lowercase().contains(needle)
        || endpoint_text(item.local).contains(needle)
        || item
            .remote
            .is_some_and(|remote| endpoint_text(remote).contains(needle))
}

fn sys_state_label(state: Option<SocketState>) -> &'static str {
    match state {
        Some(SocketState::Listen) => tr::listening(),
        Some(SocketState::Established) => tr::established(),
        Some(SocketState::Connecting) => tr::connecting(),
        Some(SocketState::Closing) => tr::closing(),
        Some(SocketState::Other) => tr::other(),
        None => "—",
    }
}

fn sys_row(item: &SystemConnection, index: usize) -> SysRow {
    let app = app_term(item.pid, &item.process);
    let (host, port) = match item.remote {
        Some(remote) => (Some(remote.ip().to_string()), Some(remote.port())),
        None => (None, None),
    };
    let target = item.remote.map(|remote| remote.to_string());
    let seed_name = cap_name(match (&app, &target) {
        (Some(name), Some(target)) => tr::system_process(name, target),
        (Some(name), None) => name.clone(),
        (None, Some(target)) => target.clone(),
        (None, None) => tr::system_connections().to_owned(),
    });
    let process_label = match &app {
        Some(name) => crate::i18n::rules::pid(name, item.pid),
        None => crate::i18n::rule_editor::unknown_process().to_owned(),
    };
    let (host_label, port_label) = match item.remote {
        Some(remote) => (remote.ip().to_string(), remote.port().to_string()),
        None => ("—".to_owned(), "—".to_owned()),
    };
    SysRow {
        index,
        process_label,
        host_label,
        port_label,
        protocol_label: item.protocol.label(),
        state_label: sys_state_label(item.state),
        picked: PickedConn {
            key: PickedKey::System(index),
            app_term: app,
            host_term: host,
            port_term: port,
            protocol: item.protocol,
            seed_name,
        },
    }
}

/// Filter and page one kernel snapshot. `skip`/`take` index into the capped
/// match set so at most `SYS_ROW_LIMIT` rows are ever materialized.
pub(in crate::ui::views::rules) fn sys_view(
    table: &ConnectionTable,
    established_only: bool,
    exclude_loopback: bool,
    query: &str,
    skip: usize,
    take: usize,
) -> SysFilter {
    let needle = query.trim().to_lowercase();
    let mut matched = 0usize;
    let mut rows = Vec::new();
    for (index, item) in table.items.iter().enumerate() {
        if !sys_visible(item, established_only, exclude_loopback) || !sys_matches(item, &needle) {
            continue;
        }
        if matched < SYS_ROW_LIMIT && matched >= skip && rows.len() < take {
            rows.push(sys_row(item, index));
        }
        matched += 1;
    }
    SysFilter {
        total: matched.min(SYS_ROW_LIMIT),
        capped: matched > SYS_ROW_LIMIT,
        rows,
        truncated: table.truncated,
        unknown_owners: table.unknown_owners,
    }
}
