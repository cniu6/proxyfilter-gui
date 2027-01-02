//! Read-only snapshot of the kernel TCP/UDP connection tables.
//!
//! One synchronous call returns one kernel view. Call it from a blocking
//! worker, never from the UI thread. Values contain executable basenames only;
//! no paths, command lines, credentials or cached state.

use proxyfilter_core::TransportProtocol;
use std::net::SocketAddr;

/// Pure structured queries over one snapshot (no system calls or DNS).
pub mod lookup;
#[cfg(test)]
mod tests;
#[cfg(windows)]
mod windows_table;

pub use lookup::{
    find, matches, owner_known, role, AddressFamilyQuery, EndpointQuery, PortRange, SocketQuery,
    SocketRole, StateQuery,
};

/// TCP states collapsed to what a rule author needs to read a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(serde::Deserialize))]
pub enum SocketState {
    Listen,
    Connecting,
    Established,
    Closing,
    Other,
}

/// One kernel table row. `process` is an executable basename, empty when the
/// owner cannot be resolved (system pseudo-processes or access denied).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(serde::Deserialize))]
pub struct SystemConnection {
    pub protocol: TransportProtocol,
    pub local: SocketAddr,
    /// UDP endpoints and TCP listeners have no remote peer.
    pub remote: Option<SocketAddr>,
    /// `Some` for TCP rows, `None` for UDP endpoints.
    pub state: Option<SocketState>,
    pub pid: u32,
    /// Executable basename only, never a path.
    pub process: String,
}

/// One bounded snapshot plus truncation and owner-resolution counters.
#[derive(Debug, Default, serde::Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(serde::Deserialize))]
pub struct ConnectionTable {
    pub items: Vec<SystemConnection>,
    pub truncated: bool,
    /// Rows whose PID could not be resolved to an executable name.
    pub unknown_owners: usize,
}

/// Hard cap so a busy host cannot produce an unbounded list.
pub const MAX_CONNECTIONS: usize = 8192;

/// One synchronous kernel snapshot. Call it from a blocking worker, never from
/// the UI thread. Unsupported platforms return an error, not sample data.
pub fn list_system_connections() -> anyhow::Result<ConnectionTable> {
    #[cfg(windows)]
    {
        windows_table::list()
    }
    #[cfg(target_os = "linux")]
    {
        Ok(linux_list(std::path::Path::new("/proc")))
    }
    #[cfg(target_os = "macos")]
    {
        Ok(macos_list())
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        Err(unavailable())
    }
}

/// Whether a listening socket bound to `local` can accept traffic destined for
/// one of the configured local proxy node endpoints.
pub(crate) fn listener_matches_endpoint(
    local: std::net::SocketAddr,
    endpoints: &[(Option<std::net::IpAddr>, u16)],
) -> bool {
    let local_ip = local.ip().to_canonical();
    endpoints.iter().any(|&(target_ip, port)| {
        if local.port() != port {
            return false;
        }
        if local_ip.is_unspecified() {
            return !local_ip.is_ipv4() || target_ip.is_none_or(|ip| ip.to_canonical().is_ipv4());
        }
        match target_ip {
            None => local_ip.is_loopback(),
            Some(ip) => {
                let ip = ip.to_canonical();
                if ip.is_unspecified() {
                    local_ip.is_ipv4() || ip.is_ipv6()
                } else {
                    local_ip == ip
                }
            }
        }
    })
}

/// One socket of the kernel table, as far as ownership questions need it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OwnedSocket {
    pub protocol: TransportProtocol,
    pub local: std::net::SocketAddr,
    pub listening: bool,
    pub pid: u32,
}

/// TCP listeners and UDP sockets with their owners, without the 8192-row
/// display cap. Returns `None` when the underlying OS socket table could not
/// be read so callers can keep their last valid snapshot instead of clearing it.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) fn try_owned_sockets() -> Option<Vec<OwnedSocket>> {
    #[cfg(windows)]
    {
        windows_table::try_owned_sockets()
    }
    #[cfg(target_os = "linux")]
    {
        use crate::process::linux_procfs;
        let root = std::path::Path::new("/proc");
        if std::fs::metadata(root.join("net/tcp")).is_err()
            && std::fs::metadata(root.join("net/udp")).is_err()
        {
            return None;
        }
        let mut rows = linux_procfs::tcp_rows(root);
        rows.extend(linux_procfs::udp_rows(root));
        rows.retain(|r| {
            r.protocol == TransportProtocol::Udp || r.socket_state() == Some(SocketState::Listen)
        });
        let inodes = rows.iter().map(|r| r.inode).collect();
        let owners = linux_procfs::inode_owners(root, Some(&inodes), None);
        Some(
            rows.into_iter()
                .filter_map(|r| {
                    Some(OwnedSocket {
                        protocol: r.protocol,
                        local: r.local,
                        listening: r.protocol == TransportProtocol::Tcp,
                        pid: *owners.get(&r.inode)?,
                    })
                })
                .collect(),
        )
    }
    #[cfg(target_os = "macos")]
    {
        use crate::process::macos_libproc::{self, SockProto};
        Some(
            macos_libproc::sockets()
                .into_iter()
                .map(|(pid, sock)| {
                    let protocol = match sock.proto {
                        SockProto::Tcp => TransportProtocol::Tcp,
                        SockProto::Udp => TransportProtocol::Udp,
                    };
                    OwnedSocket {
                        protocol,
                        local: sock.local,
                        listening: sock.tcp_state == Some(1),
                        pid,
                    }
                })
                .collect(),
        )
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        None
    }
}

/// TCP listeners and UDP sockets with their owners, without the 8192-row display cap. Sockets whose owner this user
/// cannot see are left out.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn owned_sockets() -> Vec<OwnedSocket> {
    try_owned_sockets().unwrap_or_default()
}

/// XNU `TSI_S_*` TCP states collapsed like the other platforms.
#[cfg(any(target_os = "macos", test))]
fn macos_state(state: i32) -> SocketState {
    match state {
        1 => SocketState::Listen,
        2 | 3 => SocketState::Connecting,
        4 => SocketState::Established,
        5..=10 => SocketState::Closing,
        _ => SocketState::Other,
    }
}

/// macOS rows from `libproc`. A socket shared by several processes is listed
/// once, under the first owner found.
#[cfg(target_os = "macos")]
fn macos_list() -> ConnectionTable {
    use crate::process::macos_libproc::{self, SockProto};
    let mut names: std::collections::HashMap<u32, String> = std::collections::HashMap::new();
    let mut seen = std::collections::HashSet::new();
    let mut items = Vec::new();
    for (pid, sock) in macos_libproc::sockets() {
        let protocol = match sock.proto {
            SockProto::Tcp => TransportProtocol::Tcp,
            SockProto::Udp => TransportProtocol::Udp,
        };
        if !seen.insert((protocol, sock.local, sock.remote)) {
            continue;
        }
        let state = sock.tcp_state.map(macos_state);
        let remote = match (protocol, state) {
            (TransportProtocol::Tcp, Some(SocketState::Listen)) | (TransportProtocol::Udp, _) => {
                None
            }
            _ => Some(sock.remote),
        };
        let process = names
            .entry(pid)
            .or_insert_with(|| macos_libproc::process_name(pid).unwrap_or_default())
            .clone();
        items.push(SystemConnection {
            protocol,
            local: sock.local,
            remote,
            state,
            pid,
            process,
        });
    }
    finish(items)
}

/// Linux rows from procfs. Sockets of processes this user cannot inspect keep
/// PID 0 and an empty name, exactly like an unresolvable Windows owner.
#[cfg(target_os = "linux")]
fn linux_list(root: &std::path::Path) -> ConnectionTable {
    use crate::process::linux_procfs;
    let mut rows = linux_procfs::tcp_rows(root);
    rows.extend(linux_procfs::udp_rows(root));
    let owners = linux_procfs::inode_owners(root, None, None);
    let mut names: std::collections::HashMap<u32, String> = std::collections::HashMap::new();
    let items = rows
        .into_iter()
        .map(|row| {
            let state = row.socket_state();
            let pid = owners.get(&row.inode).copied().unwrap_or(0);
            let process = if pid == 0 {
                String::new()
            } else {
                names
                    .entry(pid)
                    .or_insert_with(|| {
                        linux_procfs::process(root, pid)
                            .map(|p| p.name)
                            .unwrap_or_default()
                    })
                    .clone()
            };
            let remote = match (row.protocol, state) {
                (TransportProtocol::Tcp, Some(SocketState::Listen))
                | (TransportProtocol::Udp, _) => None,
                _ => Some(row.remote),
            };
            SystemConnection {
                protocol: row.protocol,
                local: row.local,
                remote,
                state,
                pid,
                process,
            }
        })
        .collect();
    finish(items)
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn unavailable() -> anyhow::Error {
    std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "本平台尚未实现系统连接枚举",
    )
    .into()
}

/// Display rank: established TCP first, connecting/closing next, UDP after,
/// listeners last. `Other` TCP states stay with the mid group.
fn rank(item: &SystemConnection) -> u8 {
    match (item.protocol, item.state) {
        (TransportProtocol::Tcp, Some(SocketState::Established)) => 0,
        (TransportProtocol::Tcp, Some(SocketState::Listen)) => 3,
        (TransportProtocol::Tcp, _) => 1,
        _ => 2,
    }
}

fn remote_key(item: &SystemConnection) -> (String, u16) {
    item.remote
        .map(|addr| (addr.ip().to_string(), addr.port()))
        .unwrap_or_default()
}

/// Sort into display order, then truncate so established rows survive first.
fn finish(mut items: Vec<SystemConnection>) -> ConnectionTable {
    items.sort_by(|a, b| {
        rank(a)
            .cmp(&rank(b))
            .then_with(|| a.process.to_lowercase().cmp(&b.process.to_lowercase()))
            .then_with(|| remote_key(a).cmp(&remote_key(b)))
            .then_with(|| a.local.to_string().cmp(&b.local.to_string()))
            .then_with(|| a.pid.cmp(&b.pid))
    });
    let truncated = items.len() > MAX_CONNECTIONS;
    items.truncate(MAX_CONNECTIONS);
    let unknown_owners = items.iter().filter(|item| item.process.is_empty()).count();
    ConnectionTable {
        items,
        truncated,
        unknown_owners,
    }
}
