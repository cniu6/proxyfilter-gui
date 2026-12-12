//! Read-only Windows process metadata and TCP ownership snapshots.
use super::{process_info, RunningProcessInfo};
use std::collections::HashMap;
use std::mem::{offset_of, size_of, size_of_val};
use std::net::{SocketAddr, SocketAddrV4, SocketAddrV6};
use windows::core::{Owned, PWSTR};
use windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID, MIB_TCPROW_OWNER_PID,
    MIB_TCPTABLE_OWNER_PID, MIB_TCP_STATE_ESTAB, TCP_TABLE_OWNER_PID_CONNECTIONS,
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

/// Rust u32 storage aligns the count and both Windows OWNER_PID row types.
fn table(family: u32) -> Option<Vec<u32>> {
    let mut words = Vec::<u32>::new();
    let mut bytes = 0;
    for _ in 0..4 {
        let buf = (!words.is_empty()).then_some(words.as_mut_ptr().cast());
        // A null probe returns the required size. Connections can change before the next call.
        let result = unsafe {
            GetExtendedTcpTable(
                buf,
                &mut bytes,
                false,
                family,
                TCP_TABLE_OWNER_PID_CONNECTIONS,
                0,
            )
        };
        if result == 0 {
            return Some(words);
        }
        if result != ERROR_INSUFFICIENT_BUFFER.0 || !(4..=8 * 1024 * 1024).contains(&bytes) {
            return None;
        }
        words.resize((bytes as usize).div_ceil(size_of::<u32>()), 0);
    }
    None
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

fn matches_v4(row: &MIB_TCPROW_OWNER_PID, peer: SocketAddrV4, listener: SocketAddrV4) -> bool {
    // The peer is the TCP client's LOCAL endpoint in the owner table. Address
    // bytes and the low 16 bits of each port are stored in network order.
    row.dwState == MIB_TCP_STATE_ESTAB.0 as u32
        && row.dwLocalAddr.to_ne_bytes() == peer.ip().octets()
        && row.dwRemoteAddr.to_ne_bytes() == listener.ip().octets()
        && u16::from_be(row.dwLocalPort as u16) == peer.port()
        && u16::from_be(row.dwRemotePort as u16) == listener.port()
}

fn matches_v6(row: &MIB_TCP6ROW_OWNER_PID, peer: SocketAddrV6, listener: SocketAddrV6) -> bool {
    row.dwState == MIB_TCP_STATE_ESTAB.0 as u32
        && row.ucLocalAddr == peer.ip().octets()
        && row.ucRemoteAddr == listener.ip().octets()
        && u16::from_be(row.dwLocalPort as u16) == peer.port()
        && u16::from_be(row.dwRemotePort as u16) == listener.port()
}

pub(super) fn lookup(peer: SocketAddr, listener: SocketAddr) -> Option<RunningProcessInfo> {
    let pid = match (peer, listener) {
        (SocketAddr::V4(client), SocketAddr::V4(server)) => {
            let data = table(AF_INET.0.into())?;
            let rows = unsafe {
                rows::<MIB_TCPROW_OWNER_PID>(&data, offset_of!(MIB_TCPTABLE_OWNER_PID, table))?
            };
            rows.iter()
                .find(|row| matches_v4(row, client, server))?
                .dwOwningPid
        }
        (SocketAddr::V6(client), SocketAddr::V6(server)) => {
            let data = table(AF_INET6.0.into())?;
            let rows = unsafe {
                rows::<MIB_TCP6ROW_OWNER_PID>(&data, offset_of!(MIB_TCP6TABLE_OWNER_PID, table))?
            };
            rows.iter()
                .find(|row| matches_v6(row, client, server))?
                .dwOwningPid
        }
        _ => return None,
    };
    query(pid, &mut vec![0; 32768])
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
