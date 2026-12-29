//! Read-only Windows UDP socket ownership snapshots via `GetExtendedUdpTable`.
use super::windows_peer::{query_pid, rows, MAX_RETAINED_TABLE_WORDS};
use super::RunningProcessInfo;
use parking_lot::Mutex;
use std::mem::{offset_of, size_of};
use std::net::{SocketAddr, SocketAddrV4, SocketAddrV6};
use windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedUdpTable, MIB_UDP6ROW_OWNER_PID, MIB_UDP6TABLE_OWNER_PID, MIB_UDPROW_OWNER_PID,
    MIB_UDPTABLE_OWNER_PID, UDP_TABLE_OWNER_PID,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};

static UDP4_TABLE_BUF: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static UDP6_TABLE_BUF: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// Reuses a bounded per-family scratch buffer so nested v4 + dual-stack v6
/// lookups each hit a single `GetExtendedUdpTable` call without heap churn.
fn with_udp_table<R>(family: u32, inspect: impl FnOnce(&[u32]) -> Option<R>) -> Option<R> {
    let scratch = if family == u32::from(AF_INET6.0) {
        &UDP6_TABLE_BUF
    } else {
        &UDP4_TABLE_BUF
    };
    let mut words = std::mem::take(&mut *scratch.lock());
    let mut result_val = None;
    for _ in 0..4 {
        let mut bytes = (words.len() * size_of::<u32>()) as u32;
        let buf = (!words.is_empty()).then_some(words.as_mut_ptr().cast());
        // SAFETY: `words` lives across the call and `bytes` matches its byte length.
        let result =
            unsafe { GetExtendedUdpTable(buf, &mut bytes, false, family, UDP_TABLE_OWNER_PID, 0) };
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
        let mut slot = scratch.lock();
        if slot.capacity() < words.capacity() {
            *slot = words;
        }
    }
    result_val
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum PidMatch {
    #[default]
    None,
    Unique(u32),
    Ambiguous,
}

impl PidMatch {
    fn record(&mut self, pid: u32) {
        if pid == 0 {
            return;
        }
        *self = match *self {
            Self::None => Self::Unique(pid),
            Self::Unique(existing) if existing == pid => Self::Unique(existing),
            Self::Unique(_) | Self::Ambiguous => Self::Ambiguous,
        };
    }

    fn into_option(self) -> Option<u32> {
        match self {
            Self::Unique(pid) => Some(pid),
            Self::None | Self::Ambiguous => None,
        }
    }
}

fn find_v4_pid(table: &[MIB_UDPROW_OWNER_PID], local: SocketAddrV4) -> Option<u32> {
    let target_ip = local.ip().octets();
    let target_port = local.port();
    let mut exact = PidMatch::None;
    let mut wildcard = PidMatch::None;
    for row in table {
        if u16::from_be(row.dwLocalPort as u16) != target_port {
            continue;
        }
        let addr = row.dwLocalAddr.to_ne_bytes();
        if addr == target_ip {
            exact.record(row.dwOwningPid);
        } else if addr == [0, 0, 0, 0] {
            wildcard.record(row.dwOwningPid);
        }
    }
    match exact {
        PidMatch::Unique(pid) => Some(pid),
        PidMatch::Ambiguous => None,
        PidMatch::None => wildcard.into_option(),
    }
}

fn find_v6_pid(table: &[MIB_UDP6ROW_OWNER_PID], local: SocketAddrV6) -> Option<u32> {
    let target_ip = local.ip().octets();
    let target_port = local.port();
    let mut exact = PidMatch::None;
    let mut wildcard = PidMatch::None;
    for row in table {
        if u16::from_be(row.dwLocalPort as u16) != target_port {
            continue;
        }
        if row.ucLocalAddr == target_ip {
            exact.record(row.dwOwningPid);
        } else if row.ucLocalAddr == [0; 16] {
            wildcard.record(row.dwOwningPid);
        }
    }
    match exact {
        PidMatch::Unique(pid) => Some(pid),
        PidMatch::Ambiguous => None,
        PidMatch::None => wildcard.into_option(),
    }
}

fn find_v4_with_dual_stack(
    v4_table: &[MIB_UDPROW_OWNER_PID],
    v6_table: &[MIB_UDP6ROW_OWNER_PID],
    local: SocketAddrV4,
) -> Option<u32> {
    let target_ip = local.ip().octets();
    let mapped_ip = local.ip().to_ipv6_mapped().octets();
    let target_port = local.port();
    let mut exact = PidMatch::None;
    let mut v4_wildcard = PidMatch::None;
    let mut v6_wildcard = PidMatch::None;
    for row in v4_table {
        if u16::from_be(row.dwLocalPort as u16) != target_port {
            continue;
        }
        let addr = row.dwLocalAddr.to_ne_bytes();
        if addr == target_ip {
            exact.record(row.dwOwningPid);
        } else if addr == [0, 0, 0, 0] {
            v4_wildcard.record(row.dwOwningPid);
        }
    }
    for row in v6_table {
        if u16::from_be(row.dwLocalPort as u16) != target_port {
            continue;
        }
        if row.ucLocalAddr == mapped_ip {
            exact.record(row.dwOwningPid);
        } else if row.ucLocalAddr == [0; 16] {
            v6_wildcard.record(row.dwOwningPid);
        }
    }
    // Prefer exact IPv4 / `::ffff:ip`, then `0.0.0.0:port`. Only fall back to
    // `[::]:port` when no IPv4 row exists: `GetExtendedUdpTable` does not expose
    // `IPV6_V6ONLY`, so an unrelated v6-only wildcard must never shadow IPv4.
    match exact {
        PidMatch::Unique(pid) => Some(pid),
        PidMatch::Ambiguous => None,
        PidMatch::None => match v4_wildcard {
            PidMatch::Unique(pid) => Some(pid),
            PidMatch::Ambiguous => None,
            PidMatch::None => v6_wildcard.into_option(),
        },
    }
}

/// Identify the unambiguous owner of a local UDP socket endpoint.
pub(super) fn lookup_udp_owner(local: SocketAddr) -> Option<RunningProcessInfo> {
    let pid = match local {
        SocketAddr::V4(v4) => {
            // Dual-stack AF_INET6 UDP sockets (`[::]:port` / `[::ffff:ip]:port`)
            // appear exclusively in the AF_INET6 table on Windows.
            let v4_exact = with_udp_table(AF_INET.0.into(), |v4_data| {
                let v4_rows = unsafe {
                    rows::<MIB_UDPROW_OWNER_PID>(
                        v4_data,
                        offset_of!(MIB_UDPTABLE_OWNER_PID, table),
                    )?
                };
                match with_udp_table(AF_INET6.0.into(), |v6_data| {
                    let v6_rows = unsafe {
                        rows::<MIB_UDP6ROW_OWNER_PID>(
                            v6_data,
                            offset_of!(MIB_UDP6TABLE_OWNER_PID, table),
                        )?
                    };
                    Some(find_v4_with_dual_stack(v4_rows, v6_rows, v4))
                }) {
                    Some(result) => result,
                    None => find_v4_pid(v4_rows, v4),
                }
            });
            v4_exact?
        }
        SocketAddr::V6(v6) => with_udp_table(AF_INET6.0.into(), |data| {
            let table = unsafe {
                rows::<MIB_UDP6ROW_OWNER_PID>(data, offset_of!(MIB_UDP6TABLE_OWNER_PID, table))?
            };
            find_v6_pid(table, v6)
        })?,
    };
    query_pid(pid)
}

/// Resolve a batch of local UDP socket owners using at most one IPv4 and one
/// IPv6 `GetExtendedUdpTable` snapshot for the whole batch.
pub(crate) fn lookup_udp_batch(locals: &[SocketAddr]) -> Vec<Option<RunningProcessInfo>> {
    let mut pids = vec![None; locals.len()];
    let any_v4 = locals.iter().any(SocketAddr::is_ipv4);
    let any_v6 = locals.iter().any(SocketAddr::is_ipv6);
    if any_v4 {
        let _ = with_udp_table(AF_INET.0.into(), |v4_data| {
            let v4_rows = unsafe {
                rows::<MIB_UDPROW_OWNER_PID>(v4_data, offset_of!(MIB_UDPTABLE_OWNER_PID, table))?
            };
            let v6_ok = with_udp_table(AF_INET6.0.into(), |v6_data| {
                let v6_rows = unsafe {
                    rows::<MIB_UDP6ROW_OWNER_PID>(
                        v6_data,
                        offset_of!(MIB_UDP6TABLE_OWNER_PID, table),
                    )?
                };
                for (slot, &local) in pids.iter_mut().zip(locals) {
                    match local {
                        SocketAddr::V4(v4) => {
                            *slot = find_v4_with_dual_stack(v4_rows, v6_rows, v4);
                        }
                        SocketAddr::V6(v6) => {
                            *slot = find_v6_pid(v6_rows, v6);
                        }
                    }
                }
                Some(())
            });
            if v6_ok.is_none() {
                for (slot, &local) in pids.iter_mut().zip(locals) {
                    if let SocketAddr::V4(v4) = local {
                        *slot = find_v4_pid(v4_rows, v4);
                    }
                }
            }
            Some(())
        });
    } else if any_v6 {
        let _ = with_udp_table(AF_INET6.0.into(), |v6_data| {
            let v6_rows = unsafe {
                rows::<MIB_UDP6ROW_OWNER_PID>(v6_data, offset_of!(MIB_UDP6TABLE_OWNER_PID, table))?
            };
            for (slot, &local) in pids.iter_mut().zip(locals) {
                if let SocketAddr::V6(v6) = local {
                    *slot = find_v6_pid(v6_rows, v6);
                }
            }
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
    use std::net::{Ipv4Addr, Ipv6Addr, UdpSocket};

    fn v4_row(ip: Ipv4Addr, port: u16, pid: u32) -> MIB_UDPROW_OWNER_PID {
        MIB_UDPROW_OWNER_PID {
            dwLocalAddr: u32::from_ne_bytes(ip.octets()),
            dwLocalPort: u32::from(port.to_be()),
            dwOwningPid: pid,
        }
    }

    fn v6_row(ip: Ipv6Addr, port: u16, pid: u32) -> MIB_UDP6ROW_OWNER_PID {
        MIB_UDP6ROW_OWNER_PID {
            ucLocalAddr: ip.octets(),
            dwLocalScopeId: 0,
            dwLocalPort: u32::from(port.to_be()),
            dwOwningPid: pid,
        }
    }

    #[test]
    fn v4_udp_owner_prefers_exact_and_rejects_ambiguous_binds() {
        let query = "198.18.0.1:5300".parse::<SocketAddrV4>().unwrap();
        let exact_and_wildcard = [
            v4_row(Ipv4Addr::UNSPECIFIED, 5300, 200),
            v4_row(Ipv4Addr::new(198, 18, 0, 1), 5300, 100),
        ];
        assert_eq!(
            find_v4_with_dual_stack(&[], &[v6_row(Ipv6Addr::UNSPECIFIED, 5300, 300)], query),
            Some(300)
        );
        // An unambiguous 0.0.0.0:port owner must not be shadowed or made ambiguous by [::]:port.
        assert_eq!(
            find_v4_with_dual_stack(
                &[v4_row(Ipv4Addr::UNSPECIFIED, 5300, 200)],
                &[v6_row(Ipv6Addr::UNSPECIFIED, 5300, 300)],
                query
            ),
            Some(200)
        );
        assert_eq!(
            find_v4_with_dual_stack(
                &[],
                &[
                    v6_row(Ipv6Addr::UNSPECIFIED, 5300, 300),
                    v6_row(Ipv4Addr::new(198, 18, 0, 1).to_ipv6_mapped(), 5300, 400),
                ],
                query
            ),
            Some(400)
        );
        assert_eq!(find_v4_pid(&exact_and_wildcard, query), Some(100));

        let single_wildcard = [
            v4_row(Ipv4Addr::UNSPECIFIED, 5300, 0),
            v4_row(Ipv4Addr::UNSPECIFIED, 5300, 200),
            v4_row(Ipv4Addr::UNSPECIFIED, 5300, 200),
        ];
        assert_eq!(find_v4_pid(&single_wildcard, query), Some(200));

        let ambiguous_wildcard = [
            v4_row(Ipv4Addr::UNSPECIFIED, 5300, 200),
            v4_row(Ipv4Addr::UNSPECIFIED, 5300, 300),
        ];
        assert_eq!(find_v4_pid(&ambiguous_wildcard, query), None);

        let ambiguous_exact = [
            v4_row(Ipv4Addr::new(198, 18, 0, 1), 5300, 100),
            v4_row(Ipv4Addr::new(198, 18, 0, 1), 5300, 101),
            v4_row(Ipv4Addr::UNSPECIFIED, 5300, 200),
        ];
        assert_eq!(find_v4_pid(&ambiguous_exact, query), None);
    }

    #[test]
    fn v6_udp_owner_prefers_exact_and_rejects_ambiguous_binds() {
        let addr: Ipv6Addr = "2001:db8::2".parse().unwrap();
        let query = SocketAddrV6::new(addr, 5301, 0, 0);

        let exact_and_wildcard = [
            v6_row(Ipv6Addr::UNSPECIFIED, 5301, 200),
            v6_row(addr, 5301, 100),
        ];
        assert_eq!(find_v6_pid(&exact_and_wildcard, query), Some(100));

        let single_wildcard = [v6_row(Ipv6Addr::UNSPECIFIED, 5301, 200)];
        assert_eq!(find_v6_pid(&single_wildcard, query), Some(200));

        let ambiguous_wildcard = [
            v6_row(Ipv6Addr::UNSPECIFIED, 5301, 200),
            v6_row(Ipv6Addr::UNSPECIFIED, 5301, 300),
        ];
        assert_eq!(find_v6_pid(&ambiguous_wildcard, query), None);
    }

    #[test]
    fn live_loopback_udp_owner_v4_and_v6_when_available() {
        let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        let proc = lookup_udp_owner(sock.local_addr().unwrap()).unwrap();
        assert_eq!(proc.pid, std::process::id());
        if let Ok(sock6) = UdpSocket::bind("[::1]:0") {
            let proc6 = lookup_udp_owner(sock6.local_addr().unwrap()).unwrap();
            assert_eq!(proc6.pid, std::process::id());
        }
    }
}
