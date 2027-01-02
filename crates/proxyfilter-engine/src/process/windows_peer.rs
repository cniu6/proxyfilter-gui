//! Read-only Windows process metadata and TCP ownership snapshots.
use super::{process_info, RunningProcessInfo};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::{offset_of, size_of, size_of_val};
use std::net::{SocketAddr, SocketAddrV4, SocketAddrV6};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use windows::core::{s, w, Owned, PWSTR};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, FILETIME};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID, MIB_TCPROW_OWNER_PID,
    MIB_TCPTABLE_OWNER_PID, MIB_TCP_STATE_ESTAB, MIB_TCP_STATE_SYN_SENT,
    TCP_TABLE_OWNER_PID_CONNECTIONS,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::ProcessStatus::EnumProcesses;
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::Storage::FileSystem::QueryDosDeviceW;

const MAX_PID_CACHE: usize = 1024;
/// Skip `OpenProcess` + `GetProcessTimes` when the same PID was verified moments ago.
const PID_CACHE_FRESH_TTL: Duration = Duration::from_millis(250);
const SYSTEM_PROCESS_ID_INFORMATION: u32 = 0x58;
const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;
const DOS_DEVICE_CACHE_TTL: Duration = Duration::from_secs(10);
const DOS_DEVICE_MISS_REFRESH: Duration = Duration::from_secs(1);

type PidCacheMap = HashMap<u32, (u64, Instant, RunningProcessInfo)>;
static PID_CACHE: Mutex<Option<PidCacheMap>> = Mutex::new(None);
type DosDeviceCache = Option<(Instant, Vec<(String, String)>)>;
static DOS_DEVICE_CACHE: Mutex<DosDeviceCache> = Mutex::new(None);

#[repr(C)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *mut u16,
}

#[repr(C)]
struct SystemProcessIdInformation {
    process_id: usize,
    image_name: UnicodeString,
}

type NtQuerySystemInformationFn = unsafe extern "system" fn(
    system_information_class: u32,
    system_information: *mut c_void,
    system_information_length: u32,
    return_length: *mut u32,
) -> i32;

fn nt_query_system_information() -> Option<NtQuerySystemInformationFn> {
    static FN: OnceLock<Option<NtQuerySystemInformationFn>> = OnceLock::new();
    *FN.get_or_init(|| unsafe {
        let ntdll = GetModuleHandleW(w!("ntdll.dll")).ok()?;
        let sym = GetProcAddress(ntdll, s!("NtQuerySystemInformation"))?;
        Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            NtQuerySystemInformationFn,
        >(sym))
    })
}

fn call_nt_image_path(
    func: NtQuerySystemInformationFn,
    pid: u32,
    buf: &mut [u16],
) -> (i32, u16, u16) {
    // `UNICODE_STRING.MaximumLength` is a `u16` byte count, so clamp to 32767 code units.
    let max_units = buf.len().min((u16::MAX as usize) / 2);
    let max_bytes = (max_units * size_of::<u16>()) as u16;
    let mut info = SystemProcessIdInformation {
        process_id: pid as usize,
        image_name: UnicodeString {
            length: 0,
            maximum_length: max_bytes,
            buffer: buf.as_mut_ptr(),
        },
    };
    let mut ret_len = 0u32;
    let status = unsafe {
        func(
            SYSTEM_PROCESS_ID_INFORMATION,
            (&raw mut info).cast(),
            size_of::<SystemProcessIdInformation>() as u32,
            &mut ret_len,
        )
    };
    (
        status,
        info.image_name.length,
        info.image_name.maximum_length,
    )
}

/// Read-only fallback for protected processes (PPL, GamingServices, anti-cheat)
/// where `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` returns access denied.
fn query_nt_image_path(pid: u32, scratch: &mut [u16]) -> Option<String> {
    let func = nt_query_system_information()?;
    let (status, len, max_len) = call_nt_image_path(func, pid, scratch);
    let decode = |buf: &[u16], length: u16, maximum_length: u16| -> Option<String> {
        if length == 0 || !length.is_multiple_of(2) || length > maximum_length {
            return None;
        }
        let units = usize::from(length) / 2;
        String::from_utf16(buf.get(..units)?).ok()
    };
    if status >= 0 {
        return decode(scratch, len, max_len);
    }
    if status == STATUS_INFO_LENGTH_MISMATCH && max_len > 0 {
        let needed_units = usize::from(max_len)
            .div_ceil(2)
            .min((u16::MAX as usize) / 2);
        let mut retry = vec![0u16; needed_units];
        let (retry_status, retry_len, retry_max) = call_nt_image_path(func, pid, &mut retry);
        if retry_status >= 0 {
            return decode(&retry, retry_len, retry_max);
        }
    }
    None
}

fn collect_dos_device_mappings() -> Vec<(String, String)> {
    let mut mappings = Vec::new();
    let mut buf = vec![0u16; 1024];
    for drive in b'A'..=b'Z' {
        let name = [u16::from(drive), u16::from(b':'), 0];
        let len = unsafe { QueryDosDeviceW(name.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
        if len == 0 {
            continue;
        }
        let slice = &buf[..(len as usize).min(buf.len())];
        let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        if end == 0 {
            continue;
        }
        if let Ok(device) = String::from_utf16(&slice[..end]) {
            if !device.is_empty() {
                mappings.push((device, format!("{}:", drive as char)));
            }
        }
    }
    mappings
}

/// Replace the longest case-insensitive NT device prefix on a path boundary
/// (so `\Device\HarddiskVolume1` never collides with `\Device\HarddiskVolume10`).
/// Unmapped paths are preserved verbatim so basename extraction still works.
fn map_nt_device_path(nt_path: &str, mappings: &[(String, String)]) -> String {
    let mut best: Option<(&str, &str)> = None;
    for (device, drive) in mappings {
        if device.is_empty() || nt_path.len() < device.len() {
            continue;
        }
        let Some(prefix) = nt_path.get(..device.len()) else {
            continue;
        };
        let rest = &nt_path[device.len()..];
        if prefix.eq_ignore_ascii_case(device)
            && (rest.is_empty() || rest.starts_with('\\'))
            && best.is_none_or(|(prev, _)| device.len() > prev.len())
        {
            best = Some((device.as_str(), drive.as_str()));
        }
    }
    match best {
        Some((device, drive)) => format!("{drive}{}", &nt_path[device.len()..]),
        None => nt_path.to_owned(),
    }
}

fn nt_to_win32_path(nt_path: &str) -> String {
    let now = Instant::now();
    let (cached, age) = {
        let guard = DOS_DEVICE_CACHE.lock();
        match guard.as_ref() {
            Some((at, list)) => (Some(list.clone()), now.saturating_duration_since(*at)),
            None => (None, DOS_DEVICE_CACHE_TTL),
        }
    };
    if let Some(mappings) = cached {
        if age < DOS_DEVICE_CACHE_TTL {
            let mapped = map_nt_device_path(nt_path, &mappings);
            if mapped != nt_path || age < DOS_DEVICE_MISS_REFRESH {
                return mapped;
            }
        }
    }
    let fresh = collect_dos_device_mappings();
    let mapped = map_nt_device_path(nt_path, &fresh);
    *DOS_DEVICE_CACHE.lock() = Some((now, fresh));
    mapped
}

fn query(pid: u32, path: &mut [u16]) -> Option<RunningProcessInfo> {
    if pid == 0 {
        return None;
    }
    let now = Instant::now();
    {
        let guard = PID_CACHE.lock();
        if let Some(map) = guard.as_ref() {
            if let Some((_, checked_at, info)) = map.get(&pid) {
                if now.saturating_duration_since(*checked_at) < PID_CACHE_FRESH_TTL {
                    return Some(info.clone());
                }
            }
        }
    }
    // Only image metadata is needed. The handle is owned even on query failure.
    let raw_handle = match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        Ok(handle) => handle,
        Err(_) => {
            let nt_path = query_nt_image_path(pid, path)?;
            let info = process_info(pid, nt_to_win32_path(&nt_path))?;
            let mut guard = PID_CACHE.lock();
            let map = guard.get_or_insert_with(|| HashMap::with_capacity(64));
            if map.len() >= MAX_PID_CACHE {
                map.clear();
            }
            // Stamp `0` disables post-TTL creation-time reuse while keeping the 250ms fresh cache.
            map.insert(pid, (0, now, info.clone()));
            return Some(info);
        }
    };
    let handle = unsafe { Owned::new(raw_handle) };
    // Verify the exact 64-bit process creation timestamp so PID reuse can never
    // return stale metadata from a previous short-lived process.
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let stamp = unsafe {
        GetProcessTimes(*handle, &mut created, &mut exited, &mut kernel, &mut user)
            .ok()
            .map(|()| (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
            .unwrap_or(0)
    };
    if stamp != 0 {
        let mut guard = PID_CACHE.lock();
        if let Some(map) = guard.as_mut() {
            if let Some((cached_stamp, checked_at, info)) = map.get_mut(&pid) {
                if *cached_stamp == stamp {
                    *checked_at = now;
                    return Some(info.clone());
                }
            }
        }
    }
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
    let info = process_info(pid, String::from_utf16(path.get(..len as usize)?).ok()?)?;
    if stamp != 0 {
        let mut guard = PID_CACHE.lock();
        let map = guard.get_or_insert_with(|| HashMap::with_capacity(64));
        if map.len() >= MAX_PID_CACHE {
            map.clear();
        }
        map.insert(pid, (stamp, now, info.clone()));
    }
    Some(info)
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

pub(super) const MAX_RETAINED_TABLE_WORDS: usize = 256 * 1024;
static TCP4_TABLE_BUF: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static TCP6_TABLE_BUF: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static PATH_SCRATCH: Mutex<Vec<u16>> = Mutex::new(Vec::new());

/// Reuses a bounded per-family scratch buffer (ProxyBridge g_pidtbl_buf style)
/// so normal lookups hit a single Win32 GetExtendedTcpTable call with zero heap churn.
fn with_table<R>(family: u32, inspect: impl FnOnce(&[u32]) -> Option<R>) -> Option<R> {
    let scratch = if family == u32::from(AF_INET6.0) {
        &TCP6_TABLE_BUF
    } else {
        &TCP4_TABLE_BUF
    };
    let mut words = std::mem::take(&mut *scratch.lock());
    let mut result_val = None;
    for _ in 0..4 {
        let mut bytes = (words.len() * size_of::<u32>()) as u32;
        let buf = (!words.is_empty()).then_some(words.as_mut_ptr().cast());
        // SAFETY: `words` lives across the call and `bytes` matches its byte length.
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
            result_val = inspect(&words);
            break;
        }
        if result != ERROR_INSUFFICIENT_BUFFER.0 || !(4..=8 * 1024 * 1024).contains(&bytes) {
            break;
        }
        // Leave room to grow: each call that does not fit reads the whole
        // table for nothing, and busy machines add rows between calls.
        words.resize(
            (bytes as usize + bytes as usize / 4).div_ceil(size_of::<u32>()),
            0,
        );
    }
    if words.capacity() <= MAX_RETAINED_TABLE_WORDS {
        let mut slot = scratch.lock();
        if slot.capacity() < words.capacity() {
            *slot = words;
        }
    }
    result_val
}

// SAFETY: T must be an integer-only Win32 row valid for any bit pattern,
// and offset must be the corresponding table's `table` field offset.
pub(super) unsafe fn rows<T>(words: &[u32], offset: usize) -> Option<&[T]> {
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

fn tcp_state_matches(state: u32, allow_syn_sent: bool) -> bool {
    state == MIB_TCP_STATE_ESTAB.0 as u32
        || (allow_syn_sent && state == MIB_TCP_STATE_SYN_SENT.0 as u32)
}

fn matches_v4(
    row: &MIB_TCPROW_OWNER_PID,
    peer: SocketAddrV4,
    listener: SocketAddrV4,
    allow_syn_sent: bool,
) -> bool {
    // The peer is the TCP client's LOCAL endpoint in the owner table. Address
    // bytes and the low 16 bits of each port are stored in network order.
    tcp_state_matches(row.dwState, allow_syn_sent)
        && row.dwLocalAddr.to_ne_bytes() == peer.ip().octets()
        && row.dwRemoteAddr.to_ne_bytes() == listener.ip().octets()
        && u16::from_be(row.dwLocalPort as u16) == peer.port()
        && u16::from_be(row.dwRemotePort as u16) == listener.port()
}

fn matches_v6(
    row: &MIB_TCP6ROW_OWNER_PID,
    peer: SocketAddrV6,
    listener: SocketAddrV6,
    allow_syn_sent: bool,
) -> bool {
    tcp_state_matches(row.dwState, allow_syn_sent)
        && row.ucLocalAddr == peer.ip().octets()
        && row.ucRemoteAddr == listener.ip().octets()
        && u16::from_be(row.dwLocalPort as u16) == peer.port()
        && u16::from_be(row.dwRemotePort as u16) == listener.port()
}

pub(super) fn query_pid(pid: u32) -> Option<RunningProcessInfo> {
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

fn matches_v4_mapped_in_v6(
    rows: &[MIB_TCP6ROW_OWNER_PID],
    client: SocketAddrV4,
    server: SocketAddrV4,
    allow_syn_sent: bool,
) -> Option<u32> {
    let client_v6 = SocketAddrV6::new(client.ip().to_ipv6_mapped(), client.port(), 0, 0);
    let server_v6 = SocketAddrV6::new(server.ip().to_ipv6_mapped(), server.port(), 0, 0);
    rows.iter()
        .find(|row| matches_v6(row, client_v6, server_v6, allow_syn_sent))
        .map(|row| row.dwOwningPid)
}

fn find_pid(local: SocketAddr, remote: SocketAddr, allow_syn_sent: bool) -> Option<u32> {
    match (local, remote) {
        (SocketAddr::V4(client), SocketAddr::V4(server)) => with_table(AF_INET.0.into(), |data| {
            let rows = unsafe {
                rows::<MIB_TCPROW_OWNER_PID>(data, offset_of!(MIB_TCPTABLE_OWNER_PID, table))?
            };
            rows.iter()
                .find(|row| matches_v4(row, client, server, allow_syn_sent))
                .map(|row| row.dwOwningPid)
        })
        .or_else(|| {
            // Dual-stack AF_INET6 TCP sockets connected to IPv4-mapped peers may
            // be recorded in the AF_INET6 table instead of AF_INET.
            with_table(AF_INET6.0.into(), |data| {
                let rows = unsafe {
                    rows::<MIB_TCP6ROW_OWNER_PID>(data, offset_of!(MIB_TCP6TABLE_OWNER_PID, table))?
                };
                matches_v4_mapped_in_v6(rows, client, server, allow_syn_sent)
            })
        }),
        (SocketAddr::V6(client), SocketAddr::V6(server)) => with_table(AF_INET6.0.into(), |data| {
            let rows = unsafe {
                rows::<MIB_TCP6ROW_OWNER_PID>(data, offset_of!(MIB_TCP6TABLE_OWNER_PID, table))?
            };
            rows.iter()
                .find(|row| matches_v6(row, client, server, allow_syn_sent))
                .map(|row| row.dwOwningPid)
        }),
        _ => None,
    }
}

/// Strict `ESTAB`-only lookup for accepted loopback Mixed peers.
pub(super) fn lookup(peer: SocketAddr, listener: SocketAddr) -> Option<RunningProcessInfo> {
    query_pid(find_pid(peer, listener, false)?)
}

/// Owner lookup for captured TCP flows (TUN / WinDivert), matching both
/// `SYN_SENT` and `ESTAB` sockets on non-loopback or loopback tuples.
pub(super) fn lookup_owner(local: SocketAddr, remote: SocketAddr) -> Option<RunningProcessInfo> {
    query_pid(find_pid(local, remote, true)?)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct TcpKey<const N: usize> {
    local: [u8; N],
    local_port: u16,
    remote: [u8; N],
    remote_port: u16,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct StatePids {
    estab: Option<u32>,
    any: Option<u32>,
}

impl StatePids {
    fn record(&mut self, state: u32, pid: u32) {
        let estab = state == MIB_TCP_STATE_ESTAB.0 as u32;
        if self.any.is_none() {
            self.any = Some(pid);
        }
        if estab && self.estab.is_none() {
            self.estab = Some(pid);
        }
    }

    fn pid(self, allow_syn_sent: bool) -> Option<u32> {
        if allow_syn_sent {
            self.any
        } else {
            self.estab
        }
    }
}

type TcpIndex<const N: usize> = HashMap<TcpKey<N>, StatePids>;

fn index_v4_active(rows: &[MIB_TCPROW_OWNER_PID]) -> TcpIndex<4> {
    let mut index: TcpIndex<4> = HashMap::with_capacity(rows.len().min(512));
    for row in rows {
        if !tcp_state_matches(row.dwState, true) {
            continue;
        }
        let key = TcpKey {
            local: row.dwLocalAddr.to_ne_bytes(),
            local_port: u16::from_be(row.dwLocalPort as u16),
            remote: row.dwRemoteAddr.to_ne_bytes(),
            remote_port: u16::from_be(row.dwRemotePort as u16),
        };
        index
            .entry(key)
            .or_default()
            .record(row.dwState, row.dwOwningPid);
    }
    index
}

fn index_v6_active(rows: &[MIB_TCP6ROW_OWNER_PID]) -> TcpIndex<16> {
    let mut index: TcpIndex<16> = HashMap::with_capacity(rows.len().min(512));
    for row in rows {
        if !tcp_state_matches(row.dwState, true) {
            continue;
        }
        let key = TcpKey {
            local: row.ucLocalAddr,
            local_port: u16::from_be(row.dwLocalPort as u16),
            remote: row.ucRemoteAddr,
            remote_port: u16::from_be(row.dwRemotePort as u16),
        };
        index
            .entry(key)
            .or_default()
            .record(row.dwState, row.dwOwningPid);
    }
    index
}

fn resolve_v4_tcp_batch(
    queries: &[(SocketAddr, SocketAddr, bool)],
    rows: &[MIB_TCPROW_OWNER_PID],
    pids: &mut [Option<u32>],
) {
    if queries.len() < 4 {
        for (slot, &(local, remote, allow_syn)) in pids.iter_mut().zip(queries) {
            if let (SocketAddr::V4(c), SocketAddr::V4(s)) = (local, remote) {
                *slot = rows
                    .iter()
                    .find(|row| matches_v4(row, c, s, allow_syn))
                    .map(|row| row.dwOwningPid);
            }
        }
        return;
    }
    let index = index_v4_active(rows);
    for (slot, &(local, remote, allow_syn)) in pids.iter_mut().zip(queries) {
        if let (SocketAddr::V4(c), SocketAddr::V4(s)) = (local, remote) {
            let key = TcpKey {
                local: c.ip().octets(),
                local_port: c.port(),
                remote: s.ip().octets(),
                remote_port: s.port(),
            };
            *slot = index.get(&key).and_then(|s| s.pid(allow_syn));
        }
    }
}

fn resolve_v6_tcp_batch(
    queries: &[(SocketAddr, SocketAddr, bool)],
    rows: &[MIB_TCP6ROW_OWNER_PID],
    pids: &mut [Option<u32>],
) {
    if queries.len() < 4 {
        for (slot, &(local, remote, allow_syn)) in pids.iter_mut().zip(queries) {
            match (local, remote) {
                (SocketAddr::V6(c), SocketAddr::V6(s)) => {
                    *slot = rows
                        .iter()
                        .find(|row| matches_v6(row, c, s, allow_syn))
                        .map(|row| row.dwOwningPid);
                }
                (SocketAddr::V4(c), SocketAddr::V4(s)) if slot.is_none() => {
                    *slot = matches_v4_mapped_in_v6(rows, c, s, allow_syn);
                }
                _ => {}
            }
        }
        return;
    }
    let index = index_v6_active(rows);
    for (slot, &(local, remote, allow_syn)) in pids.iter_mut().zip(queries) {
        match (local, remote) {
            (SocketAddr::V6(c), SocketAddr::V6(s)) => {
                let key = TcpKey {
                    local: c.ip().octets(),
                    local_port: c.port(),
                    remote: s.ip().octets(),
                    remote_port: s.port(),
                };
                *slot = index.get(&key).and_then(|s| s.pid(allow_syn));
            }
            (SocketAddr::V4(c), SocketAddr::V4(s)) if slot.is_none() => {
                let key = TcpKey {
                    local: c.ip().to_ipv6_mapped().octets(),
                    local_port: c.port(),
                    remote: s.ip().to_ipv6_mapped().octets(),
                    remote_port: s.port(),
                };
                *slot = index.get(&key).and_then(|s| s.pid(allow_syn));
            }
            _ => {}
        }
    }
}

/// Answer a batch of `(local, remote, allow_syn_sent)` TCP lookups using at most
/// one IPv4 and one IPv6 `GetExtendedTcpTable` kernel snapshot for the whole batch.
/// For batches of 4 or more queries, active (`ESTAB` / `SYN_SENT`) rows are indexed
/// once so `TIME_WAIT`-heavy tables avoid O(queries × rows) linear scans.
pub(crate) fn lookup_tcp_batch(
    queries: &[(SocketAddr, SocketAddr, bool)],
) -> Vec<Option<RunningProcessInfo>> {
    let mut pids = vec![None; queries.len()];
    let any_v4 = queries
        .iter()
        .any(|(l, r, _)| matches!((l, r), (SocketAddr::V4(_), SocketAddr::V4(_))));
    let any_v6 = queries
        .iter()
        .any(|(l, r, _)| matches!((l, r), (SocketAddr::V6(_), SocketAddr::V6(_))));
    if any_v4 {
        let _ = with_table(AF_INET.0.into(), |data| {
            let rows = unsafe {
                rows::<MIB_TCPROW_OWNER_PID>(data, offset_of!(MIB_TCPTABLE_OWNER_PID, table))?
            };
            resolve_v4_tcp_batch(queries, rows, &mut pids);
            Some(())
        });
    }
    let need_v6_fallback = queries.iter().zip(&pids).any(|((l, r, _), pid)| {
        pid.is_none() && matches!((l, r), (SocketAddr::V4(_), SocketAddr::V4(_)))
    });
    if any_v6 || need_v6_fallback {
        let _ = with_table(AF_INET6.0.into(), |data| {
            let rows = unsafe {
                rows::<MIB_TCP6ROW_OWNER_PID>(data, offset_of!(MIB_TCP6TABLE_OWNER_PID, table))?
            };
            resolve_v6_tcp_batch(queries, rows, &mut pids);
            Some(())
        });
    }
    pids.into_iter()
        .map(|pid| pid.and_then(query_pid))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::lookup_tcp_peer;
    use std::net::{TcpListener, TcpStream};
    use windows::Win32::NetworkManagement::IpHelper::{
        MIB_TCP_STATE_LISTEN, MIB_TCP_STATE_TIME_WAIT,
    };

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
        assert!(matches_v4(&row, peer, server, false));
        assert!(!matches_v4(&row, server, peer, false));
        assert!(!matches_v4(
            &row,
            peer,
            "127.0.0.2:2189".parse().unwrap(),
            false
        ));
        row.dwState = MIB_TCP_STATE_SYN_SENT.0 as u32;
        assert!(!matches_v4(&row, peer, server, false));
        row.dwState = 0;
        assert!(!matches_v4(&row, peer, server, false));
    }

    #[test]
    fn owner_matches_non_loopback_syn_sent_and_estab_only() {
        let local_v4 = "198.18.0.1:50000".parse::<SocketAddrV4>().unwrap();
        let remote_v4 = "1.1.1.1:443".parse::<SocketAddrV4>().unwrap();
        let mut row_v4 = MIB_TCPROW_OWNER_PID {
            dwState: MIB_TCP_STATE_SYN_SENT.0 as u32,
            dwLocalAddr: u32::from_ne_bytes(local_v4.ip().octets()),
            dwLocalPort: u32::from(local_v4.port().to_be()),
            dwRemoteAddr: u32::from_ne_bytes(remote_v4.ip().octets()),
            dwRemotePort: u32::from(remote_v4.port().to_be()),
            dwOwningPid: 4242,
        };
        assert!(matches_v4(&row_v4, local_v4, remote_v4, true));
        assert!(!matches_v4(&row_v4, local_v4, remote_v4, false));

        row_v4.dwState = MIB_TCP_STATE_ESTAB.0 as u32;
        assert!(matches_v4(&row_v4, local_v4, remote_v4, true));
        assert!(lookup_tcp_peer(local_v4.into(), remote_v4.into()).is_none());

        for rejected in [
            MIB_TCP_STATE_LISTEN.0 as u32,
            MIB_TCP_STATE_TIME_WAIT.0 as u32,
        ] {
            row_v4.dwState = rejected;
            assert!(!matches_v4(&row_v4, local_v4, remote_v4, true));
        }

        let local_v6 = "[2001:db8::2]:50001".parse::<SocketAddrV6>().unwrap();
        let remote_v6 = "[2606:4700:4700::1111]:443"
            .parse::<SocketAddrV6>()
            .unwrap();
        let mut row_v6 = MIB_TCP6ROW_OWNER_PID {
            ucLocalAddr: local_v6.ip().octets(),
            dwLocalScopeId: 0,
            dwLocalPort: u32::from(local_v6.port().to_be()),
            ucRemoteAddr: remote_v6.ip().octets(),
            dwRemoteScopeId: 0,
            dwRemotePort: u32::from(remote_v6.port().to_be()),
            dwState: MIB_TCP_STATE_SYN_SENT.0 as u32,
            dwOwningPid: 5252,
        };
        assert!(matches_v6(&row_v6, local_v6, remote_v6, true));
        assert!(!matches_v6(&row_v6, local_v6, remote_v6, false));

        row_v6.dwState = MIB_TCP_STATE_ESTAB.0 as u32;
        assert!(matches_v6(&row_v6, local_v6, remote_v6, true));

        for rejected in [
            MIB_TCP_STATE_LISTEN.0 as u32,
            MIB_TCP_STATE_TIME_WAIT.0 as u32,
        ] {
            row_v6.dwState = rejected;
            assert!(!matches_v6(&row_v6, local_v6, remote_v6, true));
        }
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

    #[tokio::test]
    async fn dual_stack_v6_client_to_v4_listener_resolves_via_v6_table_fallback() {
        use std::os::windows::io::AsRawSocket;
        use windows_sys::Win32::Networking::WinSock::{setsockopt, IPPROTO_IPV6, IPV6_V6ONLY};

        let client_v4: SocketAddrV4 = "127.0.0.1:50123".parse().unwrap();
        let server_v4_synthetic: SocketAddrV4 = "127.0.0.1:2189".parse().unwrap();
        let mapped_row = MIB_TCP6ROW_OWNER_PID {
            ucLocalAddr: client_v4.ip().to_ipv6_mapped().octets(),
            dwLocalScopeId: 0,
            dwLocalPort: u32::from(client_v4.port().to_be()),
            ucRemoteAddr: server_v4_synthetic.ip().to_ipv6_mapped().octets(),
            dwRemoteScopeId: 0,
            dwRemotePort: u32::from(server_v4_synthetic.port().to_be()),
            dwState: MIB_TCP_STATE_ESTAB.0 as u32,
            dwOwningPid: 7777,
        };
        assert_eq!(
            matches_v4_mapped_in_v6(&[mapped_row], client_v4, server_v4_synthetic, false),
            Some(7777)
        );

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let server = listener.local_addr().unwrap();
        let Ok(sock) = tokio::net::TcpSocket::new_v6() else {
            return;
        };
        let zero: i32 = 0;
        let rc = unsafe {
            setsockopt(
                sock.as_raw_socket() as _,
                IPPROTO_IPV6,
                IPV6_V6ONLY,
                (&raw const zero).cast(),
                size_of::<i32>() as i32,
            )
        };
        if rc != 0 {
            return;
        }
        let SocketAddr::V4(server_v4) = server else {
            unreachable!()
        };
        let mapped_target = SocketAddr::V6(SocketAddrV6::new(
            server_v4.ip().to_ipv6_mapped(),
            server_v4.port(),
            0,
            0,
        ));
        let Ok(_client) = sock.connect(mapped_target).await else {
            return;
        };
        let (_accepted, peer) = listener.accept().unwrap();
        assert!(peer.is_ipv4());
        let owner = lookup_tcp_peer(peer, server).expect("dual-stack AF_INET6 client must resolve");
        assert_eq!(owner.pid, std::process::id());
        let batch = lookup_tcp_batch(&[(peer, server, false)]);
        assert_eq!(batch[0].as_ref().map(|p| p.pid), Some(std::process::id()));
    }

    #[test]
    fn nt_device_path_maps_drives_safely_and_preserves_unmapped_basename() {
        let mappings = vec![
            (r"\Device\HarddiskVolume1".to_owned(), "C:".to_owned()),
            (r"\Device\HarddiskVolume10".to_owned(), "D:".to_owned()),
        ];
        assert_eq!(
            map_nt_device_path(
                r"\device\harddiskvolume1\Windows\System32\svchost.exe",
                &mappings
            ),
            r"C:\Windows\System32\svchost.exe"
        );
        assert_eq!(
            map_nt_device_path(r"\Device\HarddiskVolume10\Games\App.exe", &mappings),
            r"D:\Games\App.exe"
        );
        let unmapped = r"\Device\HarddiskVolume99\Program Files\WindowsApps\GamingServices.exe";
        let kept = map_nt_device_path(unmapped, &mappings);
        assert_eq!(kept, unmapped);
        let info = process_info(4242, kept).unwrap();
        assert_eq!(info.name, "GamingServices.exe");
        assert_eq!(info.path, unmapped);
    }

    #[test]
    fn nt_query_system_process_id_information_resolves_current_exe() {
        let mut scratch = vec![0u16; 32768];
        let nt_path = query_nt_image_path(std::process::id(), &mut scratch)
            .expect("NtQuerySystemInformation(0x58) should resolve current process");
        let win32 = nt_to_win32_path(&nt_path);
        let current = std::env::current_exe().unwrap();
        assert_eq!(
            std::fs::canonicalize(win32).unwrap(),
            current.canonicalize().unwrap()
        );
    }

    #[test]
    fn indexed_batch_matches_linear_scan_for_v4_and_v6() {
        let v4_row = |local: &str, remote: &str, state: u32, pid: u32| {
            let l: SocketAddrV4 = local.parse().unwrap();
            let r: SocketAddrV4 = remote.parse().unwrap();
            MIB_TCPROW_OWNER_PID {
                dwState: state,
                dwLocalAddr: u32::from_ne_bytes(l.ip().octets()),
                dwLocalPort: u32::from(l.port().to_be()),
                dwRemoteAddr: u32::from_ne_bytes(r.ip().octets()),
                dwRemotePort: u32::from(r.port().to_be()),
                dwOwningPid: pid,
            }
        };
        let v6_row = |local: &str, remote: &str, state: u32, pid: u32| {
            let l: SocketAddrV6 = local.parse().unwrap();
            let r: SocketAddrV6 = remote.parse().unwrap();
            MIB_TCP6ROW_OWNER_PID {
                ucLocalAddr: l.ip().octets(),
                dwLocalScopeId: 0,
                dwLocalPort: u32::from(l.port().to_be()),
                ucRemoteAddr: r.ip().octets(),
                dwRemoteScopeId: 0,
                dwRemotePort: u32::from(r.port().to_be()),
                dwState: state,
                dwOwningPid: pid,
            }
        };
        let estab = MIB_TCP_STATE_ESTAB.0 as u32;
        let syn_sent = MIB_TCP_STATE_SYN_SENT.0 as u32;
        let time_wait = MIB_TCP_STATE_TIME_WAIT.0 as u32;

        let v4_rows = [
            v4_row("172.31.255.253:50001", "198.51.100.1:443", time_wait, 999),
            v4_row("172.31.255.253:50001", "198.51.100.1:443", syn_sent, 101),
            v4_row("172.31.255.253:50001", "198.51.100.1:443", estab, 102),
            v4_row("172.31.255.253:50002", "198.51.100.2:443", time_wait, 888),
        ];
        let v6_rows = [
            v6_row("[2001:db8::1]:51001", "[2606:4700::1]:443", time_wait, 777),
            v6_row("[2001:db8::1]:51001", "[2606:4700::1]:443", estab, 201),
            v6_row(
                "[::ffff:127.0.0.1]:52001",
                "[::ffff:127.0.0.1]:8765",
                estab,
                301,
            ),
            v6_row(
                "[::ffff:127.0.0.1]:52002",
                "[::ffff:127.0.0.1]:8765",
                syn_sent,
                302,
            ),
        ];
        let queries: Vec<(SocketAddr, SocketAddr, bool)> = vec![
            (
                "172.31.255.253:50001".parse().unwrap(),
                "198.51.100.1:443".parse().unwrap(),
                true,
            ),
            (
                "172.31.255.253:50001".parse().unwrap(),
                "198.51.100.1:443".parse().unwrap(),
                false,
            ),
            (
                "172.31.255.253:50002".parse().unwrap(),
                "198.51.100.2:443".parse().unwrap(),
                true,
            ),
            (
                "[2001:db8::1]:51001".parse().unwrap(),
                "[2606:4700::1]:443".parse().unwrap(),
                false,
            ),
            (
                "127.0.0.1:52001".parse().unwrap(),
                "127.0.0.1:8765".parse().unwrap(),
                false,
            ),
            (
                "127.0.0.1:52002".parse().unwrap(),
                "127.0.0.1:8765".parse().unwrap(),
                false,
            ),
            (
                "127.0.0.1:52002".parse().unwrap(),
                "127.0.0.1:8765".parse().unwrap(),
                true,
            ),
        ];
        assert!(queries.len() >= 4);

        let mut indexed = vec![None; queries.len()];
        resolve_v4_tcp_batch(&queries, &v4_rows, &mut indexed);
        resolve_v6_tcp_batch(&queries, &v6_rows, &mut indexed);

        let mut linear = vec![None; queries.len()];
        for (slot, &(local, remote, allow_syn)) in linear.iter_mut().zip(&queries) {
            match (local, remote) {
                (SocketAddr::V4(c), SocketAddr::V4(s)) => {
                    *slot = v4_rows
                        .iter()
                        .find(|row| matches_v4(row, c, s, allow_syn))
                        .map(|row| row.dwOwningPid)
                        .or_else(|| matches_v4_mapped_in_v6(&v6_rows, c, s, allow_syn));
                }
                (SocketAddr::V6(c), SocketAddr::V6(s)) => {
                    *slot = v6_rows
                        .iter()
                        .find(|row| matches_v6(row, c, s, allow_syn))
                        .map(|row| row.dwOwningPid);
                }
                _ => {}
            }
        }
        assert_eq!(
            indexed,
            vec![
                Some(101),
                Some(102),
                None,
                Some(201),
                Some(301),
                None,
                Some(302)
            ]
        );
        assert_eq!(indexed, linear);
    }
}
