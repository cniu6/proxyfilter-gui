//! Read-only Windows UDP socket ownership snapshots via `GetExtendedUdpTable`.
use super::windows_peer::{query_pid, rows, MAX_RETAINED_TABLE_WORDS};
use super::RunningProcessInfo;
use parking_lot::Mutex;
use std::collections::HashMap;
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

/// Reserve +25% headroom when resizing so concurrent socket churn does not
/// exhaust the retry budget on `ERROR_INSUFFICIENT_BUFFER`.
fn grown_table_words(required_bytes: u32) -> usize {
    let bytes = required_bytes as usize;
    bytes.saturating_add(bytes / 4).div_ceil(size_of::<u32>())
}

struct UdpTableBuf {
    family: u32,
    words: Vec<u32>,
}

impl Drop for UdpTableBuf {
    fn drop(&mut self) {
        if self.words.capacity() <= MAX_RETAINED_TABLE_WORDS {
            let scratch = if self.family == u32::from(AF_INET6.0) {
                &UDP6_TABLE_BUF
            } else {
                &UDP4_TABLE_BUF
            };
            let mut slot = scratch.lock();
            if slot.capacity() < self.words.capacity() {
                *slot = std::mem::take(&mut self.words);
            }
        }
    }
}

/// Snapshot one UDP address family independently using a bounded scratch buffer.
fn fetch_udp_table(family: u32) -> Option<UdpTableBuf> {
    let scratch = if family == u32::from(AF_INET6.0) {
        &UDP6_TABLE_BUF
    } else {
        &UDP4_TABLE_BUF
    };
    let mut words = std::mem::take(&mut *scratch.lock());
    let mut ok = false;
    for _ in 0..4 {
        let mut bytes = (words.len() * size_of::<u32>()) as u32;
        let buf = (!words.is_empty()).then_some(words.as_mut_ptr().cast());
        // SAFETY: `words` lives across the call and `bytes` matches its byte length.
        let result =
            unsafe { GetExtendedUdpTable(buf, &mut bytes, false, family, UDP_TABLE_OWNER_PID, 0) };
        if result == 0 {
            ok = true;
            break;
        }
        if result != ERROR_INSUFFICIENT_BUFFER.0 || !(4..=8 * 1024 * 1024).contains(&bytes) {
            break;
        }
        words.resize(grown_table_words(bytes), 0);
    }
    let holder = UdpTableBuf { family, words };
    ok.then_some(holder)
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

    fn merge(mut self, other: Self) -> Self {
        match other {
            Self::None => self,
            Self::Unique(pid) => {
                self.record(pid);
                self
            }
            Self::Ambiguous => Self::Ambiguous,
        }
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

/// When the IPv4 table snapshot failed, match only explicit `::ffff:ip` rows so
/// an unrelated IPv6-only `[::]:port` wildcard cannot shadow an unread IPv4 row.
fn find_v4_mapped_exact_in_v6(
    v6_table: &[MIB_UDP6ROW_OWNER_PID],
    local: SocketAddrV4,
) -> Option<u32> {
    let mapped_ip = local.ip().to_ipv6_mapped().octets();
    let target_port = local.port();
    let mut exact = PidMatch::None;
    for row in v6_table {
        if u16::from_be(row.dwLocalPort as u16) == target_port && row.ucLocalAddr == mapped_ip {
            exact.record(row.dwOwningPid);
        }
    }
    exact.into_option()
}

type UdpIndex<const N: usize> = (HashMap<([u8; N], u16), PidMatch>, HashMap<u16, PidMatch>);

fn index_v4_udp(rows: &[MIB_UDPROW_OWNER_PID]) -> UdpIndex<4> {
    let mut exact = HashMap::with_capacity(rows.len().min(512));
    let mut wild = HashMap::with_capacity(64);
    for row in rows {
        let port = u16::from_be(row.dwLocalPort as u16);
        let addr = row.dwLocalAddr.to_ne_bytes();
        if addr == [0, 0, 0, 0] {
            wild.entry(port)
                .or_insert(PidMatch::None)
                .record(row.dwOwningPid);
        } else {
            exact
                .entry((addr, port))
                .or_insert(PidMatch::None)
                .record(row.dwOwningPid);
        }
    }
    (exact, wild)
}

fn index_v6_udp(rows: &[MIB_UDP6ROW_OWNER_PID]) -> UdpIndex<16> {
    let mut exact = HashMap::with_capacity(rows.len().min(512));
    let mut wild = HashMap::with_capacity(64);
    for row in rows {
        let port = u16::from_be(row.dwLocalPort as u16);
        if row.ucLocalAddr == [0; 16] {
            wild.entry(port)
                .or_insert(PidMatch::None)
                .record(row.dwOwningPid);
        } else {
            exact
                .entry((row.ucLocalAddr, port))
                .or_insert(PidMatch::None)
                .record(row.dwOwningPid);
        }
    }
    (exact, wild)
}

fn resolve_udp_batch_pids(
    locals: &[SocketAddr],
    v4_rows: Option<&[MIB_UDPROW_OWNER_PID]>,
    v6_rows: Option<&[MIB_UDP6ROW_OWNER_PID]>,
) -> Vec<Option<u32>> {
    if locals.len() < 4 {
        return locals
            .iter()
            .map(|&local| match local {
                SocketAddr::V4(v4) => match (v4_rows, v6_rows) {
                    (Some(v4_tbl), Some(v6_tbl)) => find_v4_with_dual_stack(v4_tbl, v6_tbl, v4),
                    (Some(v4_tbl), None) => find_v4_pid(v4_tbl, v4),
                    (None, Some(v6_tbl)) => find_v4_mapped_exact_in_v6(v6_tbl, v4),
                    (None, None) => None,
                },
                SocketAddr::V6(v6) => v6_rows.and_then(|v6_tbl| find_v6_pid(v6_tbl, v6)),
            })
            .collect();
    }
    let v4_idx = v4_rows.map(index_v4_udp);
    let v6_idx = v6_rows.map(index_v6_udp);
    locals
        .iter()
        .map(|&local| match local {
            SocketAddr::V4(v4) => {
                let port = v4.port();
                match (&v4_idx, &v6_idx) {
                    (Some((v4_exact, v4_wild)), Some((v6_exact, v6_wild))) => {
                        let e4 = v4_exact
                            .get(&(v4.ip().octets(), port))
                            .copied()
                            .unwrap_or_default();
                        let e6 = v6_exact
                            .get(&(v4.ip().to_ipv6_mapped().octets(), port))
                            .copied()
                            .unwrap_or_default();
                        match e4.merge(e6) {
                            PidMatch::Unique(pid) => Some(pid),
                            PidMatch::Ambiguous => None,
                            PidMatch::None => {
                                match v4_wild.get(&port).copied().unwrap_or_default() {
                                    PidMatch::Unique(pid) => Some(pid),
                                    PidMatch::Ambiguous => None,
                                    PidMatch::None => v6_wild
                                        .get(&port)
                                        .copied()
                                        .unwrap_or_default()
                                        .into_option(),
                                }
                            }
                        }
                    }
                    (Some((v4_exact, v4_wild)), None) => {
                        match v4_exact
                            .get(&(v4.ip().octets(), port))
                            .copied()
                            .unwrap_or_default()
                        {
                            PidMatch::Unique(pid) => Some(pid),
                            PidMatch::Ambiguous => None,
                            PidMatch::None => v4_wild
                                .get(&port)
                                .copied()
                                .unwrap_or_default()
                                .into_option(),
                        }
                    }
                    (None, Some((v6_exact, _))) => v6_exact
                        .get(&(v4.ip().to_ipv6_mapped().octets(), port))
                        .copied()
                        .unwrap_or_default()
                        .into_option(),
                    (None, None) => None,
                }
            }
            SocketAddr::V6(v6) => {
                let (v6_exact, v6_wild) = v6_idx.as_ref()?;
                let port = v6.port();
                match v6_exact
                    .get(&(v6.ip().octets(), port))
                    .copied()
                    .unwrap_or_default()
                {
                    PidMatch::Unique(pid) => Some(pid),
                    PidMatch::Ambiguous => None,
                    PidMatch::None => v6_wild
                        .get(&port)
                        .copied()
                        .unwrap_or_default()
                        .into_option(),
                }
            }
        })
        .collect()
}

fn lookup_udp_pids(locals: &[SocketAddr]) -> Vec<Option<u32>> {
    let any_v4 = locals.iter().any(SocketAddr::is_ipv4);
    let any_v6 = locals.iter().any(SocketAddr::is_ipv6);
    let v4_buf = if any_v4 {
        fetch_udp_table(AF_INET.0.into())
    } else {
        None
    };
    let v6_buf = if any_v4 || any_v6 {
        fetch_udp_table(AF_INET6.0.into())
    } else {
        None
    };
    let v4_rows = v4_buf.as_ref().and_then(|b| unsafe {
        rows::<MIB_UDPROW_OWNER_PID>(&b.words, offset_of!(MIB_UDPTABLE_OWNER_PID, table))
    });
    let v6_rows = v6_buf.as_ref().and_then(|b| unsafe {
        rows::<MIB_UDP6ROW_OWNER_PID>(&b.words, offset_of!(MIB_UDP6TABLE_OWNER_PID, table))
    });
    resolve_udp_batch_pids(locals, v4_rows, v6_rows)
}

/// Identify the unambiguous owner of a local UDP socket endpoint.
pub(super) fn lookup_udp_owner(local: SocketAddr) -> Option<RunningProcessInfo> {
    let pid = lookup_udp_pids(&[local]).into_iter().next()??;
    query_pid(pid)
}

/// Resolve a batch of local UDP socket owners using independent IPv4 and IPv6
/// `GetExtendedUdpTable` snapshots so failure in one family never blocks the other.
pub(crate) fn lookup_udp_batch(locals: &[SocketAddr]) -> Vec<Option<RunningProcessInfo>> {
    lookup_udp_pids(locals)
        .into_iter()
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
    fn grown_table_words_adds_headroom() {
        assert_eq!(
            grown_table_words(100),
            (125usize).div_ceil(size_of::<u32>())
        );
        assert_eq!(
            grown_table_words(400),
            (500usize).div_ceil(size_of::<u32>())
        );
    }

    #[test]
    fn resolve_udp_batch_pids_decouples_v4_and_v6_snapshots() {
        let v4_exact_addr: SocketAddr = "198.18.0.1:5300".parse().unwrap();
        let v4_mapped_addr: SocketAddr = "198.18.0.2:5301".parse().unwrap();
        let v4_unmapped_addr: SocketAddr = "198.18.0.3:5302".parse().unwrap();
        let v6_addr: SocketAddr = "[2001:db8::2]:5303".parse().unwrap();
        let locals = [v4_exact_addr, v4_mapped_addr, v4_unmapped_addr, v6_addr];

        let v4_rows = [v4_row(Ipv4Addr::new(198, 18, 0, 1), 5300, 100)];
        let v6_rows = [
            v6_row(Ipv4Addr::new(198, 18, 0, 2).to_ipv6_mapped(), 5301, 200),
            v6_row(Ipv6Addr::UNSPECIFIED, 5302, 300),
            v6_row("2001:db8::2".parse().unwrap(), 5303, 400),
        ];

        assert_eq!(
            resolve_udp_batch_pids(&locals, Some(&v4_rows), Some(&v6_rows)),
            vec![Some(100), Some(200), Some(300), Some(400)]
        );
        // IPv6 table failure must not lose IPv4 answers.
        assert_eq!(
            resolve_udp_batch_pids(&locals, Some(&v4_rows), None),
            vec![Some(100), None, None, None]
        );
        // IPv4 table failure must not lose IPv6 or exact mapped-v4 answers, and
        // must not let `[::]:5302` wildcard shadow an unread IPv4 entry.
        assert_eq!(
            resolve_udp_batch_pids(&locals, None, Some(&v6_rows)),
            vec![None, Some(200), None, Some(400)]
        );
        assert_eq!(
            resolve_udp_batch_pids(&locals, None, None),
            vec![None, None, None, None]
        );
    }

    #[test]
    fn indexed_udp_batch_matches_linear_scan_with_ambiguity_and_wildcards() {
        let locals: [SocketAddr; 6] = [
            "198.18.0.1:5300".parse().unwrap(),
            "198.18.0.2:5301".parse().unwrap(),
            "198.18.0.3:5302".parse().unwrap(),
            "198.18.0.4:5304".parse().unwrap(),
            "198.18.0.5:5305".parse().unwrap(),
            "[2001:db8::2]:5303".parse().unwrap(),
        ];
        let v4_rows = [
            v4_row(Ipv4Addr::new(198, 18, 0, 1), 5300, 100),
            v4_row(Ipv4Addr::UNSPECIFIED, 5300, 999),
            v4_row(Ipv4Addr::UNSPECIFIED, 5302, 300),
            v4_row(Ipv4Addr::new(198, 18, 0, 4), 5304, 401),
            v4_row(Ipv4Addr::new(198, 18, 0, 4), 5304, 402),
            v4_row(Ipv4Addr::UNSPECIFIED, 5305, 501),
            v4_row(Ipv4Addr::UNSPECIFIED, 5305, 502),
        ];
        let v6_rows = [
            v6_row(Ipv4Addr::new(198, 18, 0, 2).to_ipv6_mapped(), 5301, 200),
            v6_row(Ipv6Addr::UNSPECIFIED, 5302, 888),
            v6_row("2001:db8::2".parse().unwrap(), 5303, 400),
        ];
        let expected = vec![Some(100), Some(200), Some(300), None, None, Some(400)];
        assert_eq!(
            resolve_udp_batch_pids(&locals, Some(&v4_rows), Some(&v6_rows)),
            expected
        );
        // Compare each query against single-item linear scan.
        let linear: Vec<Option<u32>> = locals
            .iter()
            .map(|&l| match l {
                SocketAddr::V4(v4) => find_v4_with_dual_stack(&v4_rows, &v6_rows, v4),
                SocketAddr::V6(v6) => find_v6_pid(&v6_rows, v6),
            })
            .collect();
        assert_eq!(linear, expected);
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
