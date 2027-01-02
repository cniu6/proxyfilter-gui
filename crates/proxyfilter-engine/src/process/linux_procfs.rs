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

/// Processes that owned the most recent lookups. Apps that open one connection
/// usually open more, so scanning them first often ends the scan early.
static RECENT_OWNERS: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());
const RECENT_LIMIT: usize = 32;

fn remember_owner(pid: u32) {
    let Ok(mut recent) = RECENT_OWNERS.lock() else {
        return;
    };
    recent.retain(|p| *p != pid);
    recent.insert(0, pid);
    recent.truncate(RECENT_LIMIT);
}

fn pids(root: &Path) -> Vec<u32> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut all: Vec<u32> = entries
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| *pid != 0)
        .take(MAX_PIDS)
        .collect();
    let recent = RECENT_OWNERS.lock().map(|r| r.clone()).unwrap_or_default();
    // Stable partition: recent owners first, in recency order, then the rest.
    all.sort_by_key(|pid| recent.iter().position(|r| r == pid).unwrap_or(usize::MAX));
    all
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
                if wanted.is_some() {
                    remember_owner(pid);
                }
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

/// Executable metadata for a PID used in routing and auto-bypass decisions.
/// Fail-closed: only `/proc/<pid>/exe` is trusted. When `exe` is unreadable
/// (e.g. `EACCES`, `PR_SET_DUMPABLE=0`, or cross-namespace), returns `None`
/// instead of falling back to attacker-controlled `/proc/<pid>/comm`.
pub(crate) fn process(root: &Path, pid: u32) -> Option<RunningProcessInfo> {
    let exe = fs::read_link(root.join(pid.to_string()).join("exe")).ok()?;
    let path = exe.to_string_lossy();
    let path = path.strip_suffix(" (deleted)").unwrap_or(&path);
    if !path.starts_with('/') {
        return None;
    }
    process_info(pid, path.to_owned())
}

/// UI-only display metadata: prefers `/proc/<pid>/exe` and falls back to
/// `/proc/<pid>/comm` with an empty path and `is_proxy_core = false`. Never
/// used for routing or auto-bypass decisions.
fn process_for_display(root: &Path, pid: u32) -> Option<RunningProcessInfo> {
    if let Some(info) = process(root, pid) {
        return Some(info);
    }
    if pid == 0 {
        return None;
    }
    let comm = fs::read_to_string(root.join(pid.to_string()).join("comm")).ok()?;
    let comm = comm.trim();
    if comm.is_empty() {
        return None;
    }
    Some(RunningProcessInfo {
        pid,
        name: comm.to_owned(),
        path: String::new(),
        is_proxy_core: false,
    })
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
    // Only a concrete pair (both endpoints non-wildcard) can say its family.
    // A wildcard bind stays family-agnostic so a dual-stack `[::]:port` socket
    // can still own a v4 flow, matching the kernel's v6-only/v4-mapped view.
    let crossed = |local: SocketAddr, remote: SocketAddr| {
        !local.ip().is_unspecified()
            && !remote.ip().is_unspecified()
            && local.ip().to_canonical().is_ipv4() != remote.ip().to_canonical().is_ipv4()
    };
    if crossed(row_local, row_remote) || crossed(local, remote) {
        return None;
    }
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
        // A dual-stack `[::]:port` socket may own an IPv4 flow, but an AF_INET
        // `0.0.0.0:port` socket can never own a native IPv6 flow.
        if row_local.is_ipv4() && local.is_ipv6() {
            return None;
        }
        Some(2 + remote_rank)
    } else {
        None
    }
}

/// Keep only the best-ranked UDP rows for a datagram from `local` to
/// `remote`, dropping orphaned inodes. Ties stay together so an ambiguous
/// owner is refused instead of guessed.
fn select_udp_candidates(
    rows: Vec<ProcRow>,
    local: SocketAddr,
    remote: SocketAddr,
) -> Vec<ProcRow> {
    let (local, remote) = (canonical(local), canonical(remote));
    let ranked: Vec<(u8, ProcRow)> = rows
        .into_iter()
        .filter(|row| row.inode != 0)
        .filter_map(|row| udp_rank(row.local, row.remote, local, remote).map(|rank| (rank, row)))
        .collect();
    let Some(best) = ranked.iter().map(|(rank, _)| *rank).min() else {
        return Vec::new();
    };
    ranked
        .into_iter()
        .filter(|(rank, _)| *rank == best)
        .map(|(_, row)| row)
        .collect()
}

fn resolve_unique_pid(root: &Path, candidates: &[ProcRow]) -> Option<u32> {
    if candidates.is_empty() {
        return None;
    }
    let wanted: HashSet<u64> = candidates.iter().map(|r| r.inode).collect();
    let single_uid = candidates
        .first()
        .map(|first| first.uid)
        .filter(|&uid| candidates.iter().all(|r| r.uid == uid));
    let mut owners = match single_uid {
        Some(uid) => inode_owners(root, Some(&wanted), Some(uid)),
        None => inode_owners(root, Some(&wanted), None),
    };
    if single_uid.is_some() && wanted.iter().any(|inode| !owners.contains_key(inode)) {
        owners = inode_owners(root, Some(&wanted), None);
    }
    // Every candidate inode must map to the same non-zero PID.
    let mut unique_pid: Option<u32> = None;
    for inode in &wanted {
        let &pid = owners.get(inode)?;
        if pid == 0 {
            return None;
        }
        match unique_pid {
            None => unique_pid = Some(pid),
            Some(existing) if existing == pid => {}
            Some(_) => return None,
        }
    }
    unique_pid
}

/// Find the process whose UDP socket sent a datagram from `local` to `remote`:
/// a connected socket with that exact tuple, else an unconnected one on
/// `local`, else a wildcard bind on the port. Refuses an ambiguous owner.
pub(crate) fn udp_owner(
    root: &Path,
    local: SocketAddr,
    remote: SocketAddr,
) -> Option<RunningProcessInfo> {
    let candidates = select_udp_candidates(udp_rows(root), local, remote);
    let pid = resolve_unique_pid(root, &candidates)?;
    process(root, pid)
}

/// Every readable process with a resolvable executable, one entry per path.
pub(crate) fn running_processes(root: &Path) -> Vec<RunningProcessInfo> {
    let mut by_path: HashMap<String, RunningProcessInfo> = HashMap::new();
    for pid in pids(root) {
        let Some(info) = process_for_display(root, pid) else {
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

/// The parent PID from `/proc/<pid>/stat`. The command name sits in
/// parentheses and may itself hold spaces and parentheses, so fields are
/// counted from the last closing one.
fn parent_from_stat(stat: &str) -> Option<u32> {
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_whitespace().nth(1)?.parse().ok()
}

/// Every user process with its parent. Kernel threads have neither an
/// executable nor a command line and are left out.
pub(crate) fn nodes(root: &Path) -> Vec<super::ProcessNode> {
    pids(root)
        .into_iter()
        .filter_map(|pid| {
            let info = process_for_display(root, pid)?;
            let dir = root.join(pid.to_string());
            if info.path.is_empty() && !fs::read(dir.join("cmdline")).is_ok_and(|b| !b.is_empty()) {
                return None;
            }
            let parent = fs::read_to_string(dir.join("stat"))
                .ok()
                .and_then(|stat| parent_from_stat(&stat))
                .unwrap_or(0);
            Some(super::ProcessNode {
                pid,
                parent,
                name: info.name,
                path: info.path,
            })
        })
        .collect()
}

/// Resolve many flows with one read of the socket tables and one process
/// scan. Each answer matches what [`tcp_owner`] or [`udp_owner`] would give.
pub(crate) fn owners_batch(
    root: &Path,
    flows: &[(TransportProtocol, SocketAddr, SocketAddr)],
) -> Vec<Option<RunningProcessInfo>> {
    let is_dgram =
        |p: TransportProtocol| matches!(p, TransportProtocol::Udp | TransportProtocol::Quic);
    let needs = |udp: bool| flows.iter().any(|(p, ..)| is_dgram(*p) == udp);
    // Read only if the kernel cannot answer for one of the connections.
    let mut tcp: Option<Vec<ProcRow>> = None;
    let live = root == Path::new("/proc");
    let udp = if needs(true) {
        udp_rows(root)
    } else {
        Vec::new()
    };
    // Candidate socket rows per flow: one exact TCP row, or the best UDP tier.
    let candidates: Vec<Vec<ProcRow>> = flows
        .iter()
        .map(|&(proto, local, remote)| {
            let (local, remote) = (canonical(local), canonical(remote));
            if is_dgram(proto) {
                select_udp_candidates(udp.clone(), local, remote)
            } else {
                let diag = live
                    .then(|| crate::transparent::linux_sock::tcp_socket(local, remote))
                    .flatten();
                if let Some((inode, uid)) = diag {
                    return vec![ProcRow {
                        protocol: TransportProtocol::Tcp,
                        local,
                        remote,
                        state: 0x01,
                        uid,
                        inode,
                    }];
                }
                tcp.get_or_insert_with(|| tcp_rows(root))
                    .iter()
                    .find(|row| {
                        row.state != 0x0A
                            && canonical(row.local) == local
                            && canonical(row.remote) == remote
                    })
                    .filter(|row| row.inode != 0)
                    .cloned()
                    .into_iter()
                    .collect()
            }
        })
        .collect();
    let rows: Vec<&ProcRow> = candidates.iter().flatten().collect();
    if rows.is_empty() {
        return vec![None; flows.len()];
    }
    let wanted: HashSet<u64> = rows.iter().map(|r| r.inode).collect();
    let uid = rows[0].uid;
    let single_uid = rows.iter().all(|r| r.uid == uid).then_some(uid);
    let mut owners = inode_owners(root, Some(&wanted), single_uid);
    if single_uid.is_some() && wanted.iter().any(|i| !owners.contains_key(i)) {
        owners = inode_owners(root, Some(&wanted), None);
    }
    candidates
        .iter()
        .map(|rows| {
            let mut pid = None;
            for row in rows {
                let &owner = owners.get(&row.inode)?;
                if owner == 0 || pid.is_some_and(|p| p != owner) {
                    return None;
                }
                pid = Some(owner);
            }
            process(root, pid?)
        })
        .collect()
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
    fn the_parent_is_read_past_a_command_name_with_parentheses() {
        assert_eq!(parent_from_stat("42 (a) b (c)) S 7 42 42 0"), Some(7));
        assert_eq!(parent_from_stat("1 (systemd) S 0 1 1"), Some(0));
        assert_eq!(parent_from_stat("broken"), None);
    }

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
    fn udp_owner_prefers_exact_and_rejects_ambiguous_wildcards() {
        use std::os::unix::fs::symlink;

        struct TempDir(std::path::PathBuf);
        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let dir = TempDir(
            std::env::temp_dir().join(format!("proxyfilter-procfs-udp-{}", std::process::id())),
        );
        let root = &dir.0;
        let _ = fs::remove_dir_all(root);
        fs::create_dir_all(root.join("net")).unwrap();
        let uid = unsafe { libc::geteuid() };

        // 198.18.0.1 = 010012C6; ports: 5300 = 14B4, 5301 = 14B5, 5302 = 14B6
        let udp_table = format!(
            "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
               0: 00000000:14B4 00000000:0000 07 00000000:00000000 00:00000000 00000000 {uid} 0 60001 2 0000000000000000 0\n\
               1: 010012C6:14B4 00000000:0000 07 00000000:00000000 00:00000000 00000000 {uid} 0 60002 2 0000000000000000 0\n\
               2: 00000000:14B5 00000000:0000 07 00000000:00000000 00:00000000 00000000 {uid} 0 60003 2 0000000000000000 0\n\
               3: 00000000:14B6 00000000:0000 07 00000000:00000000 00:00000000 00000000 {uid} 0 60004 2 0000000000000000 0\n\
               4: 00000000:14B6 00000000:0000 07 00000000:00000000 00:00000000 00000000 {uid} 0 60005 2 0000000000000000 0\n"
        );
        fs::write(root.join("net/udp"), udp_table).unwrap();

        for (pid, name, inode) in [
            (101u32, "wild-a", 60001u64),
            (102, "exact-a", 60002),
            (103, "wild-only", 60003),
            (104, "dup-a", 60004),
            (105, "dup-b", 60005),
        ] {
            let pdir = root.join(pid.to_string());
            fs::create_dir_all(pdir.join("fd")).unwrap();
            fs::write(pdir.join("comm"), format!("{name}\n")).unwrap();
            symlink(format!("/usr/bin/{name}"), pdir.join("exe")).unwrap();
            symlink(format!("socket:[{inode}]"), pdir.join("fd/3")).unwrap();
        }

        let dns: SocketAddr = "1.1.1.1:53".parse().unwrap();
        let exact = udp_owner(root, "198.18.0.1:5300".parse().unwrap(), dns).unwrap();
        assert_eq!(exact.pid, 102);
        assert_eq!(exact.name, "exact-a");

        let wild = udp_owner(root, "198.18.0.1:5301".parse().unwrap(), dns).unwrap();
        assert_eq!(wild.pid, 103);
        assert_eq!(wild.name, "wild-only");

        assert!(udp_owner(root, "198.18.0.1:5302".parse().unwrap(), dns).is_none());
    }

    #[test]
    fn udp_rank_rejects_cross_family_endpoints() {
        let v6: SocketAddr = "[2001:db8::2]:5000".parse().unwrap();
        let v4: SocketAddr = "198.18.0.1:53".parse().unwrap();
        let any: SocketAddr = "0.0.0.0:0".parse().unwrap();
        assert_eq!(udp_rank("[::]:5000".parse().unwrap(), any, v6, v4), None);
        assert_eq!(udp_rank(v6, "[::]:0".parse().unwrap(), v4, v6), None);
        assert_eq!(udp_rank(v6, any, v6, v4), None);
        // An AF_INET 0.0.0.0 wildcard socket can never own a native IPv6 flow.
        assert_eq!(
            udp_rank(
                "0.0.0.0:5000".parse().unwrap(),
                any,
                v6,
                "[2001:db8::1]:53".parse().unwrap()
            ),
            None
        );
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

    #[test]
    fn unreadable_exe_fails_closed_for_routing_and_never_marks_comm_as_proxy_core() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("net")).unwrap();
        let uid = unsafe { libc::geteuid() };

        // 127.0.0.1:40000 (9C40) -> 127.0.0.1:7890 (1ED2)
        let tcp_table = format!(
            "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
               0: 0100007F:9C40 0100007F:1ED2 01 00000000:00000000 00:00000000 00000000 {uid} 0 80001 1 0000000000000000 100 0 0 10 0\n"
        );
        let udp_table = format!(
            "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
               0: 0100007F:9C41 00000000:0000 07 00000000:00000000 00:00000000 00000000 {uid} 0 80002 2 0000000000000000 0\n"
        );
        fs::write(root.join("net/tcp"), tcp_table).unwrap();
        fs::write(root.join("net/udp"), udp_table).unwrap();

        // Process 501 has spoofed `comm = mihomo` but no readable `exe` link.
        let pdir = root.join("501");
        fs::create_dir_all(pdir.join("fd")).unwrap();
        fs::write(pdir.join("comm"), "mihomo\n").unwrap();
        fs::write(pdir.join("cmdline"), b"mihomo\0").unwrap();
        fs::write(pdir.join("stat"), "501 (mihomo) S 1 501 501 0\n").unwrap();
        symlink("socket:[80001]", pdir.join("fd/3")).unwrap();
        symlink("socket:[80002]", pdir.join("fd/4")).unwrap();

        let tcp_local: SocketAddr = "127.0.0.1:40000".parse().unwrap();
        let tcp_remote: SocketAddr = "127.0.0.1:7890".parse().unwrap();
        let udp_local: SocketAddr = "127.0.0.1:40001".parse().unwrap();
        let udp_remote: SocketAddr = "1.1.1.1:53".parse().unwrap();

        assert!(process(root, 501).is_none());
        assert!(tcp_owner(root, tcp_local, tcp_remote).is_none());
        assert!(udp_owner(root, udp_local, udp_remote).is_none());
        assert_eq!(
            owners_batch(
                root,
                &[
                    (TransportProtocol::Tcp, tcp_local, tcp_remote),
                    (TransportProtocol::Udp, udp_local, udp_remote),
                ],
            )
            .into_iter()
            .filter(Option::is_some)
            .count(),
            0
        );

        // Display-only lists may show `comm`, but with empty path and `is_proxy_core = false`.
        let list = running_processes(root);
        let displayed = list.iter().find(|p| p.pid == 501).unwrap();
        assert_eq!(displayed.name, "mihomo");
        assert!(displayed.path.is_empty());
        assert!(!displayed.is_proxy_core);

        let tree = nodes(root);
        let node = tree.iter().find(|n| n.pid == 501).unwrap();
        assert_eq!(node.name, "mihomo");
        assert!(node.path.is_empty());
        assert_eq!(node.parent, 1);
    }
}
