//! Windows kernel snapshots via GetExtendedTcpTable/GetExtendedUdpTable.
//! Buffer growth, row slicing and PID queries mirror `process::windows_peer`.
use super::{finish, ConnectionTable, SocketState, SystemConnection};
use anyhow::Result;
use proxyfilter_core::TransportProtocol;
use std::collections::HashMap;
use std::mem::{offset_of, size_of, size_of_val};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6};
use windows::core::{Owned, PWSTR};
use windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID,
    MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, MIB_TCP_STATE_CLOSE_WAIT, MIB_TCP_STATE_CLOSING,
    MIB_TCP_STATE_ESTAB, MIB_TCP_STATE_FIN_WAIT1, MIB_TCP_STATE_FIN_WAIT2, MIB_TCP_STATE_LAST_ACK,
    MIB_TCP_STATE_LISTEN, MIB_TCP_STATE_SYN_RCVD, MIB_TCP_STATE_SYN_SENT, MIB_TCP_STATE_TIME_WAIT,
    MIB_UDP6ROW_OWNER_PID, MIB_UDP6TABLE_OWNER_PID, MIB_UDPROW_OWNER_PID, MIB_UDPTABLE_OWNER_PID,
    TCP_TABLE_CLASS, TCP_TABLE_OWNER_PID_ALL, TCP_TABLE_OWNER_PID_LISTENER, UDP_TABLE_OWNER_PID,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};

/// One parsed row before owner names are attached.
#[derive(Debug)]
pub(super) struct RawRow {
    pub protocol: TransportProtocol,
    pub local: SocketAddr,
    pub remote: Option<SocketAddr>,
    pub state: Option<SocketState>,
    pub pid: u32,
}

fn port(raw: u32) -> u16 {
    // The low 16 bits of each port DWORD are stored in network byte order.
    u16::from_be(raw as u16)
}

pub(super) fn tcp_state(raw: u32) -> SocketState {
    use SocketState::*;
    if raw == MIB_TCP_STATE_ESTAB.0 as u32 {
        Established
    } else if raw == MIB_TCP_STATE_LISTEN.0 as u32 {
        Listen
    } else if raw == MIB_TCP_STATE_SYN_SENT.0 as u32 || raw == MIB_TCP_STATE_SYN_RCVD.0 as u32 {
        Connecting
    } else if raw == MIB_TCP_STATE_FIN_WAIT1.0 as u32
        || raw == MIB_TCP_STATE_FIN_WAIT2.0 as u32
        || raw == MIB_TCP_STATE_CLOSE_WAIT.0 as u32
        || raw == MIB_TCP_STATE_CLOSING.0 as u32
        || raw == MIB_TCP_STATE_LAST_ACK.0 as u32
        || raw == MIB_TCP_STATE_TIME_WAIT.0 as u32
    {
        Closing
    } else {
        Other
    }
}

fn remote_v4(addr: u32, raw_port: u32, state: SocketState) -> Option<SocketAddr> {
    (state != SocketState::Listen).then_some(SocketAddr::V4(SocketAddrV4::new(
        Ipv4Addr::from(addr.to_ne_bytes()),
        port(raw_port),
    )))
}

fn remote_v6(addr: [u8; 16], raw_port: u32, state: SocketState) -> Option<SocketAddr> {
    (state != SocketState::Listen).then_some(SocketAddr::V6(SocketAddrV6::new(
        Ipv6Addr::from(addr),
        port(raw_port),
        0,
        0,
    )))
}

fn tcp_v4(row: &MIB_TCPROW_OWNER_PID) -> RawRow {
    let state = tcp_state(row.dwState);
    RawRow {
        protocol: TransportProtocol::Tcp,
        local: SocketAddr::V4(SocketAddrV4::new(
            Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes()),
            port(row.dwLocalPort),
        )),
        remote: remote_v4(row.dwRemoteAddr, row.dwRemotePort, state),
        state: Some(state),
        pid: row.dwOwningPid,
    }
}

fn tcp_v6(row: &MIB_TCP6ROW_OWNER_PID) -> RawRow {
    let state = tcp_state(row.dwState);
    RawRow {
        protocol: TransportProtocol::Tcp,
        local: SocketAddr::V6(SocketAddrV6::new(
            Ipv6Addr::from(row.ucLocalAddr),
            port(row.dwLocalPort),
            0,
            0,
        )),
        remote: remote_v6(row.ucRemoteAddr, row.dwRemotePort, state),
        state: Some(state),
        pid: row.dwOwningPid,
    }
}

fn udp_v4(row: &MIB_UDPROW_OWNER_PID) -> RawRow {
    RawRow {
        protocol: TransportProtocol::Udp,
        local: SocketAddr::V4(SocketAddrV4::new(
            Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes()),
            port(row.dwLocalPort),
        )),
        remote: None,
        state: None,
        pid: row.dwOwningPid,
    }
}

fn udp_v6(row: &MIB_UDP6ROW_OWNER_PID) -> RawRow {
    RawRow {
        protocol: TransportProtocol::Udp,
        local: SocketAddr::V6(SocketAddrV6::new(
            Ipv6Addr::from(row.ucLocalAddr),
            port(row.dwLocalPort),
            0,
            0,
        )),
        remote: None,
        state: None,
        pid: row.dwOwningPid,
    }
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

pub(super) fn tcp_rows(words: &[u32], family: u32) -> Vec<RawRow> {
    if family == u32::from(AF_INET.0) {
        let offset = offset_of!(MIB_TCPTABLE_OWNER_PID, table);
        unsafe { rows::<MIB_TCPROW_OWNER_PID>(words, offset) }
            .map(|rows| rows.iter().map(tcp_v4).collect())
            .unwrap_or_default()
    } else {
        let offset = offset_of!(MIB_TCP6TABLE_OWNER_PID, table);
        unsafe { rows::<MIB_TCP6ROW_OWNER_PID>(words, offset) }
            .map(|rows| rows.iter().map(tcp_v6).collect())
            .unwrap_or_default()
    }
}

pub(super) fn udp_rows(words: &[u32], family: u32) -> Vec<RawRow> {
    if family == u32::from(AF_INET.0) {
        let offset = offset_of!(MIB_UDPTABLE_OWNER_PID, table);
        unsafe { rows::<MIB_UDPROW_OWNER_PID>(words, offset) }
            .map(|rows| rows.iter().map(udp_v4).collect())
            .unwrap_or_default()
    } else {
        let offset = offset_of!(MIB_UDP6TABLE_OWNER_PID, table);
        unsafe { rows::<MIB_UDP6ROW_OWNER_PID>(words, offset) }
            .map(|rows| rows.iter().map(udp_v6).collect())
            .unwrap_or_default()
    }
}

const MAX_TABLE_BYTES: usize = 8 * 1024 * 1024;
const MIN_GROWTH_HEADROOM: usize = 4096;

/// Add +25% headroom (at least +4096 bytes) on `ERROR_INSUFFICIENT_BUFFER` so
/// busy hosts do not fail all 4 retries while sockets churn between probes.
fn grown_buffer_bytes(required: usize) -> usize {
    let headroom = (required / 4).max(MIN_GROWTH_HEADROOM);
    required
        .saturating_add(headroom)
        .min(MAX_TABLE_BYTES + MAX_TABLE_BYTES / 4)
}

/// u32-aligned buffer with size-probe retries, mirroring `windows_peer::table`.
fn table_bytes_with_class(family: u32, udp: bool, tcp_class: TCP_TABLE_CLASS) -> Option<Vec<u32>> {
    let mut words = Vec::<u32>::new();
    for _ in 0..4 {
        let mut bytes = (words.len() * size_of::<u32>()) as u32;
        let buf = (!words.is_empty()).then_some(words.as_mut_ptr().cast());
        // A null probe returns the required size. Connections can change before
        // the next call, so the buffer grows with +25% (min 4096B) headroom.
        let result = unsafe {
            if udp {
                GetExtendedUdpTable(buf, &mut bytes, false, family, UDP_TABLE_OWNER_PID, 0)
            } else {
                GetExtendedTcpTable(buf, &mut bytes, false, family, tcp_class, 0)
            }
        };
        if result == 0 {
            return Some(words);
        }
        if result != ERROR_INSUFFICIENT_BUFFER.0 || !(4..=MAX_TABLE_BYTES as u32).contains(&bytes) {
            return None;
        }
        let grown = grown_buffer_bytes(bytes as usize);
        words.resize(grown.div_ceil(size_of::<u32>()), 0);
    }
    None
}

fn table_bytes(family: u32, udp: bool) -> Option<Vec<u32>> {
    table_bytes_with_class(family, udp, TCP_TABLE_OWNER_PID_ALL)
}

/// Basename of the process image only. The full path never leaves this module.
fn image_name(pid: u32, buf: &mut [u16]) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let handle =
        unsafe { Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?) };
    let mut len = buf.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            *handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .ok()?;
    }
    let full = String::from_utf16(buf.get(..len as usize)?).ok()?;
    let name = full.rsplit(['\\', '/']).next()?;
    (!name.is_empty()).then(|| name.to_owned())
}

/// Read all four kernel tables through `read`. An IPv4 TCP or UDP failure
/// aborts the snapshot; an IPv6 failure (for example IPv6 disabled) degrades
/// to an empty table so v4 rows still surface.
pub(super) fn collect(read: impl Fn(u32, bool) -> Option<Vec<u32>>) -> Result<Vec<RawRow>> {
    let mut raw = Vec::new();
    for udp in [false, true] {
        for family in [u32::from(AF_INET.0), u32::from(AF_INET6.0)] {
            let words = match read(family, udp) {
                Some(words) => words,
                None if family == u32::from(AF_INET6.0) => continue,
                None => return Err(anyhow::anyhow!("无法读取系统连接表")),
            };
            raw.extend(if udp {
                udp_rows(&words, family)
            } else {
                tcp_rows(&words, family)
            });
        }
    }
    Ok(raw)
}

/// Read only listening TCP sockets (`TCP_TABLE_OWNER_PID_LISTENER`) and UDP
/// sockets with owners. Returns `None` when IPv4 table retrieval fails so
/// callers such as `loop_guard` can preserve their last valid snapshot.
pub(super) fn try_owned_sockets() -> Option<Vec<super::OwnedSocket>> {
    let raw =
        collect(|family, udp| table_bytes_with_class(family, udp, TCP_TABLE_OWNER_PID_LISTENER))
            .ok()?;
    Some(
        raw.into_iter()
            .filter(|row| {
                row.protocol == TransportProtocol::Udp || row.state == Some(SocketState::Listen)
            })
            .map(|row| super::OwnedSocket {
                protocol: row.protocol,
                local: row.local,
                listening: row.state == Some(SocketState::Listen),
                pid: row.pid,
            })
            .collect(),
    )
}

pub(super) fn list() -> Result<ConnectionTable> {
    let raw = collect(table_bytes)?;
    // One image query per distinct PID; failures stay an empty basename.
    let mut names: HashMap<u32, String> = HashMap::new();
    let mut buf = vec![0u16; 32768];
    let mut items = Vec::with_capacity(raw.len());
    for row in raw {
        let process = match names.get(&row.pid) {
            Some(name) => name.clone(),
            None => {
                let name = image_name(row.pid, &mut buf).unwrap_or_default();
                names.insert(row.pid, name.clone());
                name
            }
        };
        items.push(SystemConnection {
            protocol: row.protocol,
            local: row.local,
            remote: row.remote,
            state: row.state,
            pid: row.pid,
            process,
        });
    }
    Ok(finish(items))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffer_growth_adds_at_least_25_percent_or_4096_bytes() {
        assert_eq!(grown_buffer_bytes(64), 64 + 4096);
        assert_eq!(grown_buffer_bytes(16_384), 16_384 + 4096);
        assert_eq!(grown_buffer_bytes(100_000), 125_000);
        assert_eq!(
            grown_buffer_bytes(MAX_TABLE_BYTES),
            MAX_TABLE_BYTES + MAX_TABLE_BYTES / 4
        );
    }

    #[test]
    fn try_owned_sockets_uses_listener_table_and_finds_live_sockets() {
        let tcp = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let udp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let me = std::process::id();
        let sockets = try_owned_sockets().expect("listener + UDP table query must succeed");
        assert!(sockets
            .iter()
            .any(|s| s.listening && s.pid == me && s.local == tcp.local_addr().unwrap()));
        assert!(sockets
            .iter()
            .any(|s| !s.listening && s.pid == me && s.local == udp.local_addr().unwrap()));
    }
}
