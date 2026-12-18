//! Pure, bounded filters over one kernel snapshot. All helpers are offline:
//! they never read the OS, resolve names or change sockets.
#[cfg(test)]
mod tests;

use crate::connections::{SocketState, SystemConnection};
use proxyfilter_core::TransportProtocol;

/// The endpoint role a row plays in a local diagnostic table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SocketRole {
    /// TCP listener: no remote peer, waiting on a local port.
    Listen,
    /// TCP connection with an established peer.
    Established,
    /// TCP connection still opening, closing, or in another transient state.
    Active,
    /// UDP endpoint; no peer or TCP state is reported by the kernel table.
    Udp,
}

/// Address family filter. `Both` keeps matching behaviour unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AddressFamilyQuery {
    #[default]
    Both,
    V4,
    V6,
}

/// Inclusive port interval. A blank endpoint applies no constraint; when both
/// endpoints are set the order is checked by the UI before a query is built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PortRange {
    pub first: Option<u16>,
    pub last: Option<u16>,
}

impl PortRange {
    /// Exact port, or no constraint when `None`.
    pub fn exact(port: Option<u16>) -> Self {
        Self {
            first: port,
            last: port,
        }
    }

    /// Whether `port` lies inside the inclusive range.
    pub fn contains(self, port: u16) -> bool {
        self.first.is_none_or(|first| port >= first) && self.last.is_none_or(|last| port <= last)
    }
}

/// Structured endpoint filter: side, address, exact port and range are all
/// exact after canonicalizing IPv4-mapped IPv6 addresses. A wildcard local
/// address is not an exact match for a particular interface address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EndpointQuery {
    pub use_remote: bool,
    pub addr: Option<std::net::IpAddr>,
    pub port: Option<u16>,
    pub range: PortRange,
    pub family: AddressFamilyQuery,
}

/// Structured state filter. `Udp` matches only UDP rows; each TCP state
/// matches exactly that collapsed kernel state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StateQuery {
    #[default]
    Any,
    Listen,
    Established,
    Active,
    Udp,
}

/// A SQL-like structured row query. Empty fields mean "no constraint"; the
/// multiple selected protocols are ORed, all other fields are ANDed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SocketQuery {
    pub tcp: bool,
    pub udp: bool,
    pub local: EndpointQuery,
    pub remote: EndpointQuery,
    pub state: StateQuery,
    /// `Some(0)` means "only rows with an unknown owner".
    pub pid: Option<u32>,
    /// Literal executable basename from the snapshot, compared exactly
    /// case-insensitively; never a path or a translated name.
    pub process: Option<String>,
}

/// TCP states other than listen/establish that count as active traffic.
pub fn is_active_state(state: SocketState) -> bool {
    matches!(
        state,
        SocketState::Connecting | SocketState::Closing | SocketState::Other
    )
}

/// Which role a row plays, derived from the protocol and TCP state fields.
pub fn role(item: &SystemConnection) -> SocketRole {
    match (item.protocol, item.state) {
        (TransportProtocol::Tcp, Some(SocketState::Listen)) => SocketRole::Listen,
        (TransportProtocol::Tcp, Some(SocketState::Established)) => SocketRole::Established,
        (TransportProtocol::Tcp, Some(state)) if is_active_state(state) => SocketRole::Active,
        _ => SocketRole::Udp,
    }
}

/// Compare canonical addresses so an IPv4 query can find an IPv4-mapped IPv6
/// socket, and vice versa, without treating a wildcard as a specific host.
fn same_addr(left: std::net::IpAddr, right: std::net::IpAddr) -> bool {
    left.to_canonical() == right.to_canonical()
}

fn family_matches(addr: std::net::IpAddr, family: AddressFamilyQuery) -> bool {
    // Classify after canonicalization so IPv4-mapped IPv6 sockets count as
    // IPv4 endpoints and never appear under the IPv6-only filter.
    match family {
        AddressFamilyQuery::Both => true,
        AddressFamilyQuery::V4 => addr.to_canonical().is_ipv4(),
        AddressFamilyQuery::V6 => {
            matches!(addr, std::net::IpAddr::V6(_)) && addr.to_canonical().is_ipv6()
        }
    }
}

fn endpoint_matches(item: &SystemConnection, query: &EndpointQuery) -> bool {
    let endpoint = if query.use_remote {
        item.remote
    } else {
        Some(item.local)
    };
    let Some(endpoint) = endpoint else {
        // Remote mode excludes unconnected UDP sockets and listeners.
        return false;
    };
    let addr = endpoint.ip();
    let port = endpoint.port();
    if query.addr.is_none() && !family_matches(addr, query.family) {
        return false;
    }
    if query.addr.is_some() && addr.is_unspecified() {
        return false;
    }
    let port_matches = if let Some(exact) = query.port {
        port == exact
    } else {
        query.range.contains(port)
    };
    port_matches
        && query.addr.is_none_or(|want| same_addr(addr, want))
        && family_matches(addr, query.family)
}

fn protocol_matches(item: &SystemConnection, query: &SocketQuery) -> bool {
    match item.protocol {
        TransportProtocol::Tcp => query.tcp,
        TransportProtocol::Udp => query.udp,
        // The kernel table emits TCP and UDP rows only. Never silently widen
        // a selected protocol by matching other TransportProtocol variants.
        _ => false,
    }
}

fn state_matches(item: &SystemConnection, query: StateQuery) -> bool {
    match query {
        StateQuery::Any => true,
        StateQuery::Listen => item.state == Some(SocketState::Listen),
        StateQuery::Established => item.state == Some(SocketState::Established),
        StateQuery::Active => item.state.is_some_and(is_active_state),
        StateQuery::Udp => item.protocol == TransportProtocol::Udp,
    }
}

fn owner_matches(item: &SystemConnection, query: &SocketQuery) -> bool {
    if let Some(pid) = query.pid {
        if item.pid != pid {
            return false;
        }
        if pid == 0 && !item.process.is_empty() {
            return false;
        }
    }
    query.process.as_ref().is_none_or(|name| {
        let name = name.trim();
        name.is_empty() || item.process.eq_ignore_ascii_case(name)
    })
}

/// Apply one structured query to a snapshot row. All comparisons are local
/// and read-only; text never determines a protocol, state or error type.
pub fn matches(item: &SystemConnection, query: &SocketQuery) -> bool {
    protocol_matches(item, query)
        && state_matches(item, query.state)
        && endpoint_matches(item, &query.local)
        && endpoint_matches(item, &query.remote)
        && owner_matches(item, query)
}

/// Collect matching row indices from one snapshot. Stable order is the
/// snapshot's own display order, so the UI can key selection by index.
pub fn find(table: &[SystemConnection], query: &SocketQuery) -> Vec<usize> {
    table
        .iter()
        .enumerate()
        .filter_map(|(index, item)| matches(item, query).then_some(index))
        .collect()
}

/// A row is owned only when the kernel resolved a nonzero PID and a basename.
/// Access denied and system pseudo-processes remain unknown, never guessed.
pub fn owner_known(item: &SystemConnection) -> bool {
    item.pid != 0 && !item.process.trim().is_empty()
}
