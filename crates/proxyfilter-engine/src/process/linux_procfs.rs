//! Read-only Linux socket ownership from procfs.
//!
//! `/proc/net/{tcp,tcp6,udp,udp6}` list kernel sockets with their inode, and
//! `/proc/<pid>/fd/*` links name the inodes each process holds. Only processes
//! the current user may inspect are resolved; others stay unknown and must
//! never be treated as a trusted process.
use super::{process_info, RunningProcessInfo};
use crate::connections::SocketState;
use proxyfilter_core::TransportProtocol;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::Path;

/// Upper bound on processes scanned per snapshot, so a host with an unusual
/// process count cannot stall a blocking worker for long.
const MAX_PIDS: usize = 65_536;

/// One parsed `/proc/net/*` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProcRow {
    pub protocol: TransportProtocol,
    pub local: SocketAddr,
    pub remote: SocketAddr,
    /// Raw kernel TCP state (`01` ESTABLISHED … `0A` LISTEN). UDP uses `07`.
    pub state: u8,
    /// Owner UID of the socket, used to narrow the process scan.
    pub uid: u32,
    pub inode: u64,
}

impl ProcRow {
    /// TCP display state, or `None` for UDP endpoints.
    pub fn socket_state(&self) -> Option<SocketState> {
        if self.protocol != TransportProtocol::Tcp {
            return None;
        }
        Some(match self.state {
            0x01 => SocketState::Established,
            0x0A => SocketState::Listen,
            0x02 | 0x03 => SocketState::Connecting,
            0x04..=0x09 | 0x0B => SocketState::Closing,
            _ => SocketState::Other,
        })
    }
}

/// Decode a `/proc/net` hex address. Each 32-bit word is printed in host
/// order, so its native-endian bytes are the address bytes in network order.
fn parse_addr(hex: &str) -> Option<SocketAddr> {
    let (ip, port) = hex.split_once(':')?;
    let port = u16::from_str_radix(port, 16).ok()?;
    let word = |i: usize| -> Option<[u8; 4]> {
        let chunk = ip.get(i * 8..i * 8 + 8)?;
        Some(u32::from_str_radix(chunk, 16).ok()?.to_ne_bytes())
    };
    let ip = match ip.len() {
        8 => IpAddr::V4(Ipv4Addr::from(word(0)?)),
        32 => {
            let mut bytes = [0u8; 16];
            for i in 0..4 {
                bytes[i * 4..i * 4 + 4].copy_from_slice(&word(i)?);
            }
            IpAddr::V6(Ipv6Addr::from(bytes))
        }
        _ => return None,
    };
    Some(SocketAddr::new(ip, port))
}

/// Parse one `/proc/net/{tcp,udp}[6]` table. Malformed lines are skipped.
pub(crate) fn parse_table(text: &str, protocol: TransportProtocol) -> Vec<ProcRow> {
    text.lines()
        .skip(1)
        .filter_map(|line| {
            let mut cols = line.split_whitespace();
            let _slot = cols.next()?;
            let local = parse_addr(cols.next()?)?;
            let remote = parse_addr(cols.next()?)?;
            let state = u8::from_str_radix(cols.next()?, 16).ok()?;
            // tx/rx queue, timer and retransmits precede the uid, timeout and inode.
            let uid = cols.nth(3)?.parse().ok()?;
            let inode = cols.nth(1)?.parse().ok()?;
            Some(ProcRow {
                protocol,
                local,
                remote,
                state,
                uid,
                inode,
            })
        })
        .collect()
}

fn read_table(root: &Path, file: &str, protocol: TransportProtocol) -> Vec<ProcRow> {
    fs::read_to_string(root.join("net").join(file))
        .map(|text| parse_table(&text, protocol))
        .unwrap_or_default()
}

/// TCP rows from both families. Missing IPv6 support yields only IPv4 rows.
pub(crate) fn tcp_rows(root: &Path) -> Vec<ProcRow> {
    let mut rows = read_table(root, "tcp", TransportProtocol::Tcp);
    rows.extend(read_table(root, "tcp6", TransportProtocol::Tcp));
    rows
}

/// UDP rows from both families.
pub(crate) fn udp_rows(root: &Path) -> Vec<ProcRow> {
    let mut rows = read_table(root, "udp", TransportProtocol::Udp);
    rows.extend(read_table(root, "udp6", TransportProtocol::Udp));
    rows
}

fn pids(root: &Path) -> Vec<u32> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| *pid != 0)
        .take(MAX_PIDS)
        .collect()
}

fn socket_inode(link: &Path) -> Option<u64> {
    let target = fs::read_link(link).ok()?;
    let text = target.to_str()?;
    text.strip_prefix("socket:[")?
        .strip_suffix(']')?
        .parse()
        .ok()
}

/// Map socket inodes to owning PIDs. With `wanted`, stop once every wanted
/// inode is found. With `uid`, only that user's processes are scanned.
/// Unreadable `fd` directories (other users) are skipped.
pub(crate) fn inode_owners(
    root: &Path,
    wanted: Option<&HashSet<u64>>,
    uid: Option<u32>,
) -> HashMap<u64, u32> {
    use std::os::unix::fs::MetadataExt;
    let mut owners = HashMap::new();
    for pid in pids(root) {
        if let Some(uid) = uid {
            if fs::metadata(root.join(pid.to_string()))
                .map(|m| m.uid())
                .ok()
                != Some(uid)
            {
                continue;
            }
        }
        let Ok(fds) = fs::read_dir(root.join(pid.to_string()).join("fd")) else {
            continue;
        };
        for fd in fds.flatten() {
            let Some(inode) = socket_inode(&fd.path()) else {
                continue;
            };
            if wanted.is_none_or(|set| set.contains(&inode)) {
                owners.entry(inode).or_insert(pid);
            }
        }
        if let Some(set) = wanted {
            if set.iter().all(|inode| owners.contains_key(inode)) {
                break;
            }
        }
    }
    owners
}

/// Executable metadata for a PID: the `exe` link when readable, otherwise the
/// kernel's short command name with no path.
pub(crate) fn process(root: &Path, pid: u32) -> Option<RunningProcessInfo> {
    let dir = root.join(pid.to_string());
    if let Ok(exe) = fs::read_link(dir.join("exe")) {
        let path = exe.to_string_lossy();
        let path = path.strip_suffix(" (deleted)").unwrap_or(&path);
        if let Some(info) = process_info(pid, path.to_owned()) {
            return Some(info);
        }
    }
    let comm = fs::read_to_string(dir.join("comm")).ok()?;
    let comm = comm.trim();
    let mut info = process_info(pid, comm.to_owned())?;
    info.path.clear();
    Some(info)
}

fn canonical(addr: SocketAddr) -> SocketAddr {
    SocketAddr::new(addr.ip().to_canonical(), addr.port())
}

/// Find the process whose TCP socket has exactly this local and remote
/// endpoint, in any state. IPv4-mapped IPv6 rows compare equal to IPv4.
pub(crate) fn tcp_owner(
    root: &Path,
    local: SocketAddr,
    remote: SocketAddr,
) -> Option<RunningProcessInfo> {
    let (local, remote) = (canonical(local), canonical(remote));
    let row = tcp_rows(root).into_iter().find(|row| {
        row.state != 0x0A && canonical(row.local) == local && canonical(row.remote) == remote
    })?;
    // Inode 0 marks a socket already orphaned by its process (TIME_WAIT).
    if row.inode == 0 {
        return None;
    }
    let wanted = HashSet::from([row.inode]);
    // A socket normally belongs to a process of the same user. Fall back to a
    // full scan for sockets handed across users (for example by a setuid helper).
    let pid = match inode_owners(root, Some(&wanted), Some(row.uid)).get(&row.inode) {
        Some(pid) => *pid,
        None => *inode_owners(root, Some(&wanted), None).get(&row.inode)?,
    };
    process(root, pid)
}

/// How well a UDP row answers for a datagram from `local` to `remote`: a
/// connected socket with the exact tuple beats an unconnected one on the same
/// address, which beats a wildcard bind on the same port.
pub(crate) fn udp_rank(
    row_local: SocketAddr,
    row_remote: SocketAddr,
    local: SocketAddr,
    remote: SocketAddr,
) -> Option<u8> {
    let (row_local, row_remote) = (canonical(row_local), canonical(row_remote));
    if row_local.port() != local.port() {
        return None;
    }
    let remote_rank = if row_remote.port() == 0 && row_remote.ip().is_unspecified() {
        1
    } else if row_remote == remote {
        0
    } else {
        return None;
    };
    if row_local.ip() == local.ip() {
        Some(remote_rank)
    } else if row_local.ip().is_unspecified() {
        Some(2 + remote_rank)
    } else {
        None
    }
}

/// Find the process whose UDP socket sent a datagram from `local` to `remote`.
pub(crate) fn udp_owner(
    root: &Path,
    local: SocketAddr,
    remote: SocketAddr,
) -> Option<RunningProcessInfo> {
    let (local, remote) = (canonical(local), canonical(remote));
    let row = udp_rows(root)
        .into_iter()
        .filter(|row| row.inode != 0)
        .filter_map(|row| udp_rank(row.local, row.remote, local, remote).map(|rank| (rank, row)))
        .min_by_key(|(rank, _)| *rank)?
        .1;
    let wanted = HashSet::from([row.inode]);
    let pid = match inode_owners(root, Some(&wanted), Some(row.uid)).get(&row.inode) {
        Some(pid) => *pid,
        None => *inode_owners(root, Some(&wanted), None).get(&row.inode)?,
    };
    process(root, pid)
}

/// Every readable process with a resolvable executable, one entry per path.
pub(crate) fn running_processes(root: &Path) -> Vec<RunningProcessInfo> {
    let mut by_path: HashMap<String, RunningProcessInfo> = HashMap::new();
    for pid in pids(root) {
        let Some(info) = process(root, pid) else {
            continue;
        };
        // Kernel threads have no exe link and no command line.
        let has_cmdline =
            fs::read(root.join(pid.to_string()).join("cmdline")).is_ok_and(|b| !b.is_empty());
        if info.path.is_empty() && !has_cmdline {
            continue;
        }
        let key = if info.path.is_empty() {
            info.name.clone()
        } else {
            info.path.clone()
        };
        by_path.entry(key).or_insert(info);
    }
    by_path.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TCP: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:4E22 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 11111 1 0000000000000000 100 0 0 10 0
   1: 0100007F:B5A2 0100007F:4E22 01 00000000:00000000 00:00000000 00000000  1000        0 22222 1 0000000000000000 20 4 30 10 -1
   2: 010012C6:C350 08080808:01BB 02 00000000:00000000 01:00000064 00000000  1000        0 33333 2 0000000000000000 100 0 0 10 -1
   garbage line
";

    const TCP6: &str = "  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 00000000000000000000000001000000:0050 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 44444 1 0000000000000000 100 0 0 10 0
   1: 0000000000000000FFFF00000100007F:9C40 0000000000000000FFFF00000100007F:4E22 01 00000000:00000000 00:00000000 00000000     0        0 55555 1 0000000000000000 100 0 0 10 0
";

    #[test]
    fn parses_ipv4_rows_with_state_and_inode() {
        let rows = parse_table(TCP, TransportProtocol::Tcp);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].local, "127.0.0.1:20002".parse().unwrap());
        assert_eq!(rows[0].socket_state(), Some(SocketState::Listen));
        assert_eq!(rows[1].remote, "127.0.0.1:20002".parse().unwrap());
        assert_eq!(rows[1].socket_state(), Some(SocketState::Established));
        assert_eq!(rows[1].inode, 22222);
        assert_eq!(rows[1].uid, 1000);
        assert_eq!(rows[2].local, "198.18.0.1:50000".parse().unwrap());
        assert_eq!(rows[2].remote, "8.8.8.8:443".parse().unwrap());
        assert_eq!(rows[2].socket_state(), Some(SocketState::Connecting));
    }

    #[test]
    fn parses_ipv6_and_mapped_rows() {
        let rows = parse_table(TCP6, TransportProtocol::Tcp);
        assert_eq!(rows[0].local, "[::1]:80".parse().unwrap());
        assert_eq!(canonical(rows[1].local), "127.0.0.1:40000".parse().unwrap());
        let udp = parse_table(TCP6, TransportProtocol::Udp);
        assert_eq!(udp[0].socket_state(), None);
    }

    #[test]
    fn live_owner_and_process_list_include_this_test() {
        let root = Path::new("/proc");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let server = listener.local_addr().unwrap();
        let client = std::net::TcpStream::connect(server).unwrap();
        let (_accepted, _) = listener.accept().unwrap();
        let me = tcp_owner(root, client.local_addr().unwrap(), server).unwrap();
        assert_eq!(me.pid, std::process::id());
        let exe = std::env::current_exe().unwrap();
        assert_eq!(me.path, exe.to_string_lossy());
        // The accepted side is a different tuple and must not answer for the client.
        assert!(tcp_owner(root, server, "127.0.0.1:9".parse().unwrap()).is_none());
        assert!(running_processes(root)
            .iter()
            .any(|p| p.path == exe.to_string_lossy()));
    }

    #[test]
    fn udp_rank_prefers_connected_then_exact_then_wildcard() {
        let local: SocketAddr = "198.18.0.1:5000".parse().unwrap();
        let remote: SocketAddr = "1.1.1.1:53".parse().unwrap();
        let any: SocketAddr = "0.0.0.0:0".parse().unwrap();
        assert_eq!(udp_rank(local, remote, local, remote), Some(0));
        assert_eq!(udp_rank(local, any, local, remote), Some(1));
        assert_eq!(
            udp_rank("0.0.0.0:5000".parse().unwrap(), any, local, remote),
            Some(3)
        );
        assert_eq!(
            udp_rank(
                "[::]:5000".parse().unwrap(),
                "[::]:0".parse().unwrap(),
                local,
                remote
            ),
            Some(3)
        );
        assert_eq!(
            udp_rank(local, "8.8.8.8:53".parse().unwrap(), local, remote),
            None
        );
        assert_eq!(
            udp_rank("10.0.0.1:5000".parse().unwrap(), any, local, remote),
            None
        );
        assert_eq!(
            udp_rank(local, any, "198.18.0.1:5001".parse().unwrap(), remote),
            None
        );
    }

    #[test]
    fn live_udp_owner_is_this_test() {
        let sock = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let local = sock.local_addr().unwrap();
        let me = udp_owner(Path::new("/proc"), local, "127.0.0.1:9".parse().unwrap()).unwrap();
        assert_eq!(me.pid, std::process::id());
    }
}
