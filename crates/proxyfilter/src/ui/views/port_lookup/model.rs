//! Pure row model, stable socket identity and sort rules for port lookup.
//! Selections and copied text key on structured endpoint/owner fields, never
//! on an array index: a refresh may insert or remove rows ahead of a socket.
use crate::i18n::{common, port_lookup as tr};
use proxyfilter_core::TransportProtocol;
use proxyfilter_engine::connections::{lookup, SystemConnection};
use std::net::SocketAddr;

/// Columns exposed by the dense socket table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortColumn {
    Local,
    Remote,
    Process,
    Pid,
    Protocol,
    State,
}

impl SortColumn {
    pub const ALL: [Self; 6] = [
        Self::Local,
        Self::Remote,
        Self::Process,
        Self::Pid,
        Self::Protocol,
        Self::State,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Local => tr::col_local(),
            Self::Remote => tr::col_remote(),
            Self::Process => tr::col_process(),
            Self::Pid => tr::col_pid(),
            Self::Protocol => tr::col_protocol(),
            Self::State => tr::col_state(),
        }
    }
}

/// Identity of one socket in the current snapshot. It contains only fields the
/// kernel snapshot already exposes; repeated identical sockets remain grouped
/// and are selected together, which is safer than following a shifting index.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct RowId {
    pub protocol: TransportProtocol,
    pub local: SocketAddr,
    pub remote: Option<SocketAddr>,
    pub pid: u32,
    pub process: String,
    pub state: Option<u8>,
}

impl From<&SystemConnection> for RowId {
    fn from(item: &SystemConnection) -> Self {
        Self {
            protocol: item.protocol,
            local: item.local,
            remote: item.remote,
            pid: item.pid,
            process: item.process.clone(),
            state: item.state.map(|state| state as u8),
        }
    }
}

impl RowId {
    /// Stable element key; identical sockets intentionally share one key.
    pub fn element_id(&self) -> String {
        format!(
            "port-row|{}|{}|{}|{}|{}|{:?}",
            self.protocol.label(),
            self.local,
            self.remote
                .map_or_else(|| "-".to_owned(), |a| a.to_string()),
            self.pid,
            self.process,
            self.state
        )
    }

    /// One plain-text line with only endpoint, protocol, owner and state.
    pub fn copy_text(&self) -> String {
        let process = if self.pid == 0 || self.process.trim().is_empty() {
            common::unknown_process().to_owned()
        } else {
            self.process.clone()
        };
        let remote = self
            .remote
            .map_or_else(|| "-".to_owned(), |addr| addr.to_string());
        format!(
            "{} | {} | {} | {} | {} | {}",
            self.local,
            remote,
            self.protocol.label(),
            state_code(self.state),
            process,
            self.pid
        )
    }
}

fn state_code(state: Option<u8>) -> String {
    match state {
        None => tr::state_udp().to_owned(),
        Some(0) => tr::state_listen().to_owned(),
        Some(1) => tr::state_connecting().to_owned(),
        Some(2) => tr::state_established().to_owned(),
        Some(3) => tr::state_closing().to_owned(),
        Some(_) => tr::state_other().to_owned(),
    }
}

/// One rendered row plus the identity used by selection and copy.
#[derive(Debug, Clone)]
pub struct Row {
    pub id: RowId,
    pub local: String,
    pub remote: String,
    pub process: String,
    pub unknown_owner: bool,
}

impl Row {
    pub fn new(item: &SystemConnection) -> Self {
        Self {
            id: RowId::from(item),
            local: item.local.to_string(),
            remote: item
                .remote
                .map_or_else(String::new, |addr| addr.to_string()),
            process: item.process.clone(),
            unknown_owner: !lookup::owner_known(item),
        }
    }

    pub fn process_label(&self) -> &str {
        if self.unknown_owner {
            common::unknown_process()
        } else {
            &self.process
        }
    }

    pub fn state(&self) -> Option<u8> {
        self.id.state
    }

    pub fn protocol(&self) -> TransportProtocol {
        self.id.protocol
    }

    pub fn role(&self) -> &'static str {
        role_text(self.id.protocol, self.id.state)
    }

    pub fn copy_text(&self) -> String {
        self.id.copy_text()
    }
}

/// Role and state share the same collapsed kernel enum, rendered as text only
/// at the edge. Numeric state codes never come from user input.
pub fn role_text(protocol: TransportProtocol, state: Option<u8>) -> &'static str {
    match (protocol, state) {
        (TransportProtocol::Udp, _) => tr::state_udp(),
        (_, Some(0)) => tr::state_listen(),
        (_, Some(2)) => tr::state_established(),
        (_, Some(1)) => tr::state_connecting(),
        (_, Some(3)) => tr::state_closing(),
        (_, Some(_)) => tr::state_other(),
        (_, None) => tr::state_udp(),
    }
}

pub fn state_label(state: Option<u8>) -> String {
    state_code(state)
}

fn matches_search(row: &Row, needle: &str) -> bool {
    needle.is_empty()
        || row.local.to_lowercase().contains(needle)
        || row.remote.to_lowercase().contains(needle)
        || row.process_label().to_lowercase().contains(needle)
        || row.id.pid.to_string() == needle
        || row
            .id
            .protocol
            .label()
            .to_ascii_lowercase()
            .contains(needle)
        || row.role().to_lowercase().contains(needle)
}

/// Build localized rows from one snapshot and one structured engine query,
/// then apply free-text filtering and a stable, explicit sort.
pub(in crate::ui) fn visible_filtered(
    mut rows: Vec<Row>,
    search: &str,
    sort: SortColumn,
    desc: bool,
) -> Vec<Row> {
    let needle = search.trim().to_lowercase();
    if !needle.is_empty() {
        rows.retain(|row| matches_search(row, &needle));
    }
    rows.sort_by(|a, b| {
        match sort {
            SortColumn::Local => a.id.local.cmp(&b.id.local),
            SortColumn::Remote => a.id.remote.cmp(&b.id.remote),
            SortColumn::Process => a.process_label().cmp(b.process_label()),
            SortColumn::Pid => a.id.pid.cmp(&b.id.pid),
            SortColumn::Protocol => a.id.protocol.cmp(&b.id.protocol),
            SortColumn::State => a.id.state.cmp(&b.id.state),
        }
        .then_with(|| a.id.cmp(&b.id))
    });
    rows.dedup_by(|a, b| a.id == b.id);
    if desc {
        rows.reverse();
    }
    rows
}

/// Whether a structured selection is still present in the current result.
pub fn live_selection(selected: Option<&RowId>, rows: &[Row]) -> Option<RowId> {
    selected
        .filter(|id| rows.iter().any(|row| &row.id == *id))
        .cloned()
}

#[cfg(test)]
mod tests;
