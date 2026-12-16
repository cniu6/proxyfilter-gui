//! Read-only Windows process metadata and TCP ownership snapshots.
use super::{process_info, RunningProcessInfo};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::mem::{offset_of, size_of, size_of_val};
use std::net::{SocketAddr, SocketAddrV4, SocketAddrV6};
use windows::core::{Owned, PWSTR};
use windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID,
    MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, MIB_TCP_STATE_ESTAB, MIB_TCP_STATE_SYN_SENT,
    MIB_UDP6ROW_OWNER_PID, MIB_UDP6TABLE_OWNER_PID, MIB_UDPROW_OWNER_PID, MIB_UDPTABLE_OWNER_PID,
    TCP_TABLE_OWNER_PID_CONNECTIONS, UDP_TABLE_OWNER_PID,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows::Win32::System::ProcessStatus::EnumProcesses;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};

fn query(pid: u32, path: &mut [u16]) -> Option<RunningProcessInfo> {
    if pid == 0 {
        return None;
    }
    // Only image metadata is needed. The handle is owned even on query failure.
    let handle =
        unsafe { Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?) };
    let mut len = path.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            *handle,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut len,
        )
        .ok()?;
    }
    process_info(pid, String::from_utf16(path.get(..len as usize)?).ok()?)
}

pub(super) fn list() -> Option<Vec<RunningProcessInfo>> {
    let mut pids = vec![0u32; 2048];
    loop {
        let capacity = size_of_val(pids.as_slice()) as u32;
        let mut written = 0;
        unsafe {
            EnumProcesses(pids.as_mut_ptr(), capacity, &mut written).ok()?;
        }
        if written < capacity || pids.len() >= 131_072 {
            pids.truncate(written as usize / size_of::<u32>());
            break;
        }
        pids.resize(pids.len() * 2, 0);
    }
    let mut paths = HashMap::new();
    let mut path = vec![0; 32768];
    for pid in pids {
        if let Some(info) = query(pid, &mut path) {
            paths.entry(info.path.to_ascii_lowercase()).or_insert(info);
        }
    }
    let mut processes: Vec<_> = paths.into_values().collect();
    processes.sort_by_cached_key(|p| {
        (
            !p.is_proxy_core,
            p.name.to_ascii_lowercase(),
            p.path.to_ascii_lowercase(),
        )
    });
    Some(processes)
}

const MAX_RETAINED_TABLE_WORDS: usize = 256 * 1024;
static TCP_TABLE_BUF: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static PATH_SCRATCH: Mutex<Vec<u16>> = Mutex::new(Vec::new());

#[derive(Clone, Copy)]
enum Table {
    Tcp,
    Udp,
}

/// Reuses a bounded scratch buffer (ProxyBridge g_pidtbl_buf style) so normal
/// lookups hit a single Win32 owner-table call with zero heap churn.
fn with_table<R>(
    table: Table,
    family: u32,
    inspect: impl FnOnce(&[u32]) -> Option<R>,
) -> Option<R> {
    let mut words = std::mem::take(&mut *TCP_TABLE_BUF.lock());
    let mut result_val = None;
    for _ in 0..4 {
        let mut bytes = (words.len() * size_of::<u32>()) as u32;
        let buf = (!words.is_empty()).then_some(words.as_mut_ptr().cast());
        // SAFETY: `words` lives across the call and `bytes` matches its byte length.
        let result = unsafe {
            match table {
                Table::Tcp => GetExtendedTcpTable(
                    buf,
                    &mut bytes,
                    false,
                    family,
                    TCP_TABLE_OWNER_PID_CONNECTIONS,
                    0,
                ),
                Table::Udp => {
                    GetExtendedUdpTable(buf, &mut bytes, false, family, UDP_TABLE_OWNER_PID, 0)
                }
            }
        };
        if result == 0 {
            result_val = inspect(&words);
            break;
        }
        if result != ERROR_INSUFFICIENT_BUFFER.0 || !(4..=8 * 1024 * 1024).contains(&bytes) {
            break;
        }
        words.resize((bytes as usize).div_ceil(size_of::<u32>()), 0);
    }
    if words.capacity() <= MAX_RETAINED_TABLE_WORDS {
        let mut slot = TCP_TABLE_BUF.lock();
        if slot.capacity() < words.capacity() {
            *slot = words;
        }
    }
    result_val
}

// SAFETY: T must be an integer-only Win32 row valid for any bit pattern,
// and offset must be the corresponding table's `table` field offset.
unsafe fn rows<T>(words: &[u32], offset: usize) -> Option<&[T]> {
    let len = *words.first()? as usize;
    let available = size_of_val(words).checked_sub(offset)?;
    if len > available / size_of::<T>() {
        return None;
    }
    let start = unsafe { words.as_ptr().cast::<u8>().add(offset).cast::<T>() };
    if !start.is_aligned() {
        return None;
    }
    Some(unsafe { std::slice::from_raw_parts(start, len) })
}

/// A client socket is attributable while connecting or connected. TUN sees
/// the SYN while the application's row is still `SYN_SENT`.
fn live_client_state(state: u32) -> bool {
    state == MIB_TCP_STATE_ESTAB.0 as u32 || state == MIB_TCP_STATE_SYN_SENT.0 as u32
}

fn matches_v4(row: &MIB_TCPROW_OWNER_PID, peer: SocketAddrV4, listener: SocketAddrV4) -> bool {
    // The peer is the TCP client's LOCAL endpoint in the owner table. Address
    // bytes and the low 16 bits of each port are stored in network order.
    live_client_state(row.dwState)
        && row.dwLocalAddr.to_ne_bytes() == peer.ip().octets()
        && row.dwRemoteAddr.to_ne_bytes() == listener.ip().octets()
        && u16::from_be(row.dwLocalPort as u16) == peer.port()
        && u16::from_be(row.dwRemotePort as u16) == listener.port()
}

fn matches_v6(row: &MIB_TCP6ROW_OWNER_PID, peer: SocketAddrV6, listener: SocketAddrV6) -> bool {
    live_client_state(row.dwState)
        && row.ucLocalAddr == peer.ip().octets()
        && row.ucRemoteAddr == listener.ip().octets()
        && u16::from_be(row.dwLocalPort as u16) == peer.port()
        && u16::from_be(row.dwRemotePort as u16) == listener.port()
}

pub(super) fn lookup(peer: SocketAddr, listener: SocketAddr) -> Option<RunningProcessInfo> {
    let pid = match (peer, listener) {
        (SocketAddr::V4(client), SocketAddr::V4(server)) => {
            with_table(Table::Tcp, AF_INET.0.into(), |data| {
                let rows = unsafe {
                    rows::<MIB_TCPROW_OWNER_PID>(data, offset_of!(MIB_TCPTABLE_OWNER_PID, table))?
                };
                rows.iter()
                    .find(|row| matches_v4(row, client, server))
                    .map(|row| row.dwOwningPid)
            })?
        }
        (SocketAddr::V6(client), SocketAddr::V6(server)) => {
            with_table(Table::Tcp, AF_INET6.0.into(), |data| {
                let rows = unsafe {
                    rows::<MIB_TCP6ROW_OWNER_PID>(data, offset_of!(MIB_TCP6TABLE_OWNER_PID, table))?
                };
                rows.iter()
                    .find(|row| matches_v6(row, client, server))
                    .map(|row| row.dwOwningPid)
            })?
        }
        _ => return None,
    };
    query_pid(pid)
}

/// Exact local match wins over a wildcard bind on the same port.
fn udp_rank(row_addr: &[u8], row_port: u32, local_ip: &[u8], port: u16) -> Option<u8> {
    if u16::from_be(row_port as u16) != port {
        return None;
    }
    if row_addr == local_ip {
        Some(0)
    } else if row_addr.iter().all(|b| *b == 0) {
        Some(1)
    } else {
        None
    }
}

/// Owner of the UDP socket bound to `local` (or to the wildcard on its port).
pub(super) fn lookup_udp(local: SocketAddr) -> Option<RunningProcessInfo> {
    let pid = match local {
        SocketAddr::V4(addr) => with_table(Table::Udp, AF_INET.0.into(), |data| {
            let rows = unsafe {
                rows::<MIB_UDPROW_OWNER_PID>(data, offset_of!(MIB_UDPTABLE_OWNER_PID, table))?
            };
            rows.iter()
                .filter_map(|row| {
                    udp_rank(
                        &row.dwLocalAddr.to_ne_bytes(),
                        row.dwLocalPort,
                        &addr.ip().octets(),
                        addr.port(),
                    )
                    .map(|rank| (rank, row.dwOwningPid))
                })
                .min_by_key(|(rank, _)| *rank)
                .map(|(_, pid)| pid)
        })?,
        SocketAddr::V6(addr) => with_table(Table::Udp, AF_INET6.0.into(), |data| {
            let rows = unsafe {
                rows::<MIB_UDP6ROW_OWNER_PID>(data, offset_of!(MIB_UDP6TABLE_OWNER_PID, table))?
            };
            rows.iter()
                .filter_map(|row| {
                    udp_rank(
                        &row.ucLocalAddr,
                        row.dwLocalPort,
                        &addr.ip().octets(),
                        addr.port(),
                    )
                    .map(|rank| (rank, row.dwOwningPid))
                })
                .min_by_key(|(rank, _)| *rank)
                .map(|(_, pid)| pid)
        })?,
    };
    query_pid(pid)
}

fn query_pid(pid: u32) -> Option<RunningProcessInfo> {
    let mut scratch = std::mem::take(&mut *PATH_SCRATCH.lock());
    if scratch.len() < 4096 {
        scratch.resize(4096, 0);
    }
    let info = query(pid, &mut scratch).or_else(|| {
        if scratch.len() < 32768 {
            scratch.resize(32768, 0);
            query(pid, &mut scratch)
        } else {
            None
        }
    });
    if scratch.capacity() <= 32768 {
        let mut slot = PATH_SCRATCH.lock();
        if slot.capacity() < scratch.capacity() {
            *slot = scratch;
        }
    }
    info
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::lookup_tcp_peer;
    use std::net::{TcpListener, TcpStream};

    #[test]
    fn established_client_requires_full_tuple() {
        let peer = "127.0.0.1:45678".parse::<SocketAddrV4>().unwrap();
        let server = "127.0.0.1:2189".parse::<SocketAddrV4>().unwrap();
        let mut row = MIB_TCPROW_OWNER_PID {
            dwState: MIB_TCP_STATE_ESTAB.0 as u32,
            dwLocalAddr: u32::from_ne_bytes(peer.ip().octets()),
            dwLocalPort: u32::from(peer.port().to_be()),
            dwRemoteAddr: u32::from_ne_bytes(server.ip().octets()),
            dwRemotePort: u32::from(server.port().to_be()),
            dwOwningPid: 123,
        };
        assert!(matches_v4(&row, peer, server));
        assert!(!matches_v4(&row, server, peer));
        assert!(!matches_v4(&row, peer, "127.0.0.2:2189".parse().unwrap()));
        row.dwState = 0;
        assert!(!matches_v4(&row, peer, server));
        // TUN captures the SYN before the application's row is established.
        row.dwState = MIB_TCP_STATE_SYN_SENT.0 as u32;
        assert!(matches_v4(&row, peer, server));
    }

    #[test]
    fn udp_rank_prefers_exact_bind_over_wildcard() {
        let local = [198, 18, 0, 1];
        let port = u32::from(5353u16.to_be());
        assert_eq!(udp_rank(&local, port, &local, 5353), Some(0));
        assert_eq!(udp_rank(&[0; 4], port, &local, 5353), Some(1));
        assert_eq!(udp_rank(&[10, 0, 0, 1], port, &local, 5353), None);
        assert_eq!(udp_rank(&local, port, &local, 53), None);
    }

    #[test]
    fn real_udp_socket_owner_v4() {
        let sock = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let found = lookup_udp(sock.local_addr().unwrap()).unwrap();
        assert_eq!(found.pid, std::process::id());
    }

    #[test]
    fn truncated_tables_return_unknown() {
        let offset = offset_of!(MIB_TCPTABLE_OWNER_PID, table);
        assert!(unsafe { rows::<MIB_TCPROW_OWNER_PID>(&[u32::MAX], offset) }.is_none());
        assert!(unsafe { rows::<MIB_TCPROW_OWNER_PID>(&[], offset) }.is_none());
    }

    fn check_lookup(listener: TcpListener) {
        let server = listener.local_addr().unwrap();
        let _client = TcpStream::connect(server).unwrap();
        let (_accepted, peer) = listener.accept().unwrap();
        let process = lookup_tcp_peer(peer, server).unwrap();
        assert_eq!(process.pid, std::process::id());
        let current = std::env::current_exe().unwrap();
        assert_eq!(process.name, current.file_name().unwrap().to_str().unwrap());
        assert_eq!(
            std::fs::canonicalize(process.path).unwrap(),
            current.canonicalize().unwrap()
        );
        if let SocketAddr::V4(peer) = peer {
            let mapped = SocketAddr::new(peer.ip().to_ipv6_mapped().into(), peer.port());
            assert_eq!(lookup_tcp_peer(mapped, server).unwrap().pid, process.pid);
        }
    }

    #[test]
    fn real_loopback_client_v4() {
        check_lookup(TcpListener::bind("127.0.0.1:0").unwrap());
    }

    #[test]
    fn real_loopback_client_v6_when_available() {
        if let Ok(listener) = TcpListener::bind("[::1]:0") {
            check_lookup(listener);
        }
    }
}
