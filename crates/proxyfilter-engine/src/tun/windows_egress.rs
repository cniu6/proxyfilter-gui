//! Dynamic Windows physical egress tracking and source-address binding for TUN.
//!
//! Keeps `IP_UNICAST_IF` / `IPV6_UNICAST_IF` sockets bound to the active
//! physical adapter's preferred unicast IP so third-party WFP callout drivers
//! (such as Proxifier) cannot rewrite unbound outbound TCP sockets to loopback
//! and trigger `WSAEADDRNOTAVAIL` (10049), while tracking route and address
//! changes across adapter switches and DHCP renewals without restarting TUN.

use super::device::beats_split_routes;
use super::windows_wintun::{
    is_network_card, resolve_route_index, sockaddr_ip, sockaddr_v4, sockaddr_v6,
};
use parking_lot::RwLock;
use std::cmp::Reverse;
use std::ffi::c_void;
use std::mem::size_of;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE};
use windows::Win32::NetworkManagement::IpHelper::{
    CancelMibChangeNotify2, FreeMibTable, GetBestRoute2, GetIfEntry2, GetIpForwardTable2,
    GetIpInterfaceEntry, InitializeIpInterfaceEntry, NotifyRouteChange2,
    NotifyUnicastIpAddressChange, MIB_IF_ROW2, MIB_IPFORWARD_ROW2, MIB_IPFORWARD_TABLE2,
    MIB_IPINTERFACE_ROW, MIB_NOTIFICATION_TYPE, MIB_UNICASTIPADDRESS_ROW,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{
    bind, getsockname, setsockopt, WSAGetLastError, ADDRESS_FAMILY, AF_INET, AF_INET6, AF_UNSPEC,
    IN6_ADDR, IN6_ADDR_0, IN_ADDR, IN_ADDR_0, IPPROTO_IP, IPPROTO_IPV6, IPV6_UNICAST_IF,
    IP_UNICAST_IF, SOCKADDR, SOCKADDR_IN, SOCKADDR_IN6, SOCKADDR_IN6_0, SOCKADDR_INET, SOCKET,
    SOCKET_ERROR, WSAEADDRNOTAVAIL, WSAEINVAL,
};

const EGRESS_TTL: Duration = Duration::from_secs(2);
const PROBE_V4: Ipv4Addr = Ipv4Addr::new(8, 8, 8, 8);
const PROBE_V6: Ipv6Addr = Ipv6Addr::new(0x2001, 0x4860, 0x4860, 0, 0, 0, 0, 0x8888);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PhysicalEgress {
    pub if_index: u32,
    pub luid: u64,
    pub source: Option<IpAddr>,
    pub next_hop: Option<IpAddr>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EgressSnapshot {
    pub v4: PhysicalEgress,
    pub v6: Option<PhysicalEgress>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EgressCandidate {
    pub if_index: u32,
    pub luid: u64,
    /// 0 for a default route, 1 for one half of a split default.
    pub prefix_len: u8,
    pub cost: u32,
    pub is_hardware: bool,
    pub source: IpAddr,
    pub next_hop: Option<IpAddr>,
}

/// Whether a route to `prefix/len` is a default or split default that carries
/// `probe`. More specific routes say nothing about where the internet is.
pub(crate) fn covers_probe(prefix: IpAddr, len: u8, probe: IpAddr) -> bool {
    let top = |ip: IpAddr| match ip {
        IpAddr::V4(v4) => v4.octets()[0] & 0x80,
        IpAddr::V6(v6) => v6.octets()[0] & 0x80,
    };
    !beats_split_routes(len) && (len == 0 || top(prefix) == top(probe))
}

/// Choose the egress Windows itself would use without the tunnel: longest
/// prefix first, then cost, preferring hardware NICs on ties.
pub(crate) fn select_best_egress(candidates: &[EgressCandidate]) -> Option<PhysicalEgress> {
    candidates
        .iter()
        .min_by_key(|c| (Reverse(c.prefix_len), c.cost, !c.is_hardware, c.if_index))
        .map(|c| PhysicalEgress {
            if_index: c.if_index,
            luid: c.luid,
            source: Some(c.source),
            next_hop: c.next_hop,
        })
}

struct ActiveEgress {
    owner: u64,
    ours_index: u32,
    ours_luid: u64,
    ipv6_enabled: bool,
    snapshot: EgressSnapshot,
    refreshed_at: Instant,
}

static EGRESS_DIRTY: AtomicBool = AtomicBool::new(false);
static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);
static ACTIVE: RwLock<Option<ActiveEgress>> = RwLock::new(None);

// Callbacks must never acquire locks because `CancelMibChangeNotify2` waits for them.
unsafe extern "system" fn on_route_change(
    _ctx: *const c_void,
    _row: *const MIB_IPFORWARD_ROW2,
    _kind: MIB_NOTIFICATION_TYPE,
) {
    EGRESS_DIRTY.store(true, Ordering::Release);
}

unsafe extern "system" fn on_addr_change(
    _ctx: *const c_void,
    _row: *const MIB_UNICASTIPADDRESS_ROW,
    _kind: MIB_NOTIFICATION_TYPE,
) {
    EGRESS_DIRTY.store(true, Ordering::Release);
}

/// Owns OS route/address change notifications for one live Wintun instance.
pub(crate) struct EgressRegistration {
    owner: u64,
    route_notify: HANDLE,
    addr_notify: HANDLE,
}

// SAFETY: Notification handles are only canceled once in `Drop`.
unsafe impl Send for EgressRegistration {}
unsafe impl Sync for EgressRegistration {}

impl EgressRegistration {
    pub(crate) fn register(
        ours_index: u32,
        ours_luid: u64,
        initial_v4: PhysicalEgress,
        initial_v6: Option<PhysicalEgress>,
    ) -> Self {
        let owner = NEXT_OWNER.fetch_add(1, Ordering::Relaxed);
        let ipv6_enabled = initial_v6.is_some();
        {
            let mut active = ACTIVE.write();
            *active = Some(ActiveEgress {
                owner,
                ours_index,
                ours_luid,
                ipv6_enabled,
                snapshot: EgressSnapshot {
                    v4: initial_v4,
                    v6: initial_v6,
                },
                refreshed_at: Instant::now(),
            });
            EGRESS_DIRTY.store(false, Ordering::Release);
        }

        let mut route_notify = HANDLE::default();
        let rc_route = unsafe {
            NotifyRouteChange2(
                AF_UNSPEC,
                Some(on_route_change),
                std::ptr::null(),
                false,
                &mut route_notify,
            )
        };
        if rc_route != ERROR_SUCCESS {
            tracing::warn!(
                code = rc_route.0,
                "NotifyRouteChange2 failed; using TTL fallback"
            );
            route_notify = HANDLE::default();
        }

        let mut addr_notify = HANDLE::default();
        let rc_addr = unsafe {
            NotifyUnicastIpAddressChange(
                AF_UNSPEC,
                Some(on_addr_change),
                None,
                false,
                &mut addr_notify,
            )
        };
        if rc_addr != ERROR_SUCCESS {
            tracing::warn!(
                code = rc_addr.0,
                "NotifyUnicastIpAddressChange failed; using TTL fallback"
            );
            addr_notify = HANDLE::default();
        }

        Self {
            owner,
            route_notify,
            addr_notify,
        }
    }
}

impl Drop for EgressRegistration {
    fn drop(&mut self) {
        for handle in [self.route_notify, self.addr_notify] {
            if !handle.is_invalid() && !handle.0.is_null() {
                unsafe {
                    let _ = CancelMibChangeNotify2(handle);
                }
            }
        }
        let mut active = ACTIVE.write();
        if active.as_ref().is_some_and(|a| a.owner == self.owner) {
            *active = None;
        }
    }
}

/// Mark the cached physical egress snapshot stale so the next lookup re-queries Windows.
pub(crate) fn invalidate() {
    EGRESS_DIRTY.store(true, Ordering::Release);
}

/// Return the cached physical egress, refreshing from the OS table when dirty or expired.
pub(crate) fn refresh_if_needed() -> Option<EgressSnapshot> {
    let (owner, ours_index, ours_luid, ipv6_enabled, prev) = {
        let active = ACTIVE.read();
        let state = active.as_ref()?;
        if !EGRESS_DIRTY.load(Ordering::Acquire) && state.refreshed_at.elapsed() < EGRESS_TTL {
            return Some(state.snapshot);
        }
        (
            state.owner,
            state.ours_index,
            state.ours_luid,
            state.ipv6_enabled,
            state.snapshot,
        )
    };

    // Clear dirty before scanning so concurrent OS notifications trigger another refresh.
    EGRESS_DIRTY.store(false, Ordering::SeqCst);

    let v4 = discover_live_default(AF_INET, ours_index, ours_luid).unwrap_or(PhysicalEgress {
        source: source_ip_for(prev.v4.if_index, IpAddr::V4(PROBE_V4)),
        ..prev.v4
    });
    let v6 = if ipv6_enabled {
        discover_live_default(AF_INET6, ours_index, ours_luid).or_else(|| {
            prev.v6.map(|old| PhysicalEgress {
                source: source_ip_for(old.if_index, IpAddr::V6(PROBE_V6)),
                ..old
            })
        })
    } else {
        None
    };

    let updated = EgressSnapshot { v4, v6 };
    let mut active = ACTIVE.write();
    if let Some(state) = active.as_mut().filter(|a| a.owner == owner) {
        state.snapshot = updated;
        state.refreshed_at = Instant::now();
    }
    Some(updated)
}

fn is_usable_source(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => {
            !v4.is_unspecified()
                && !v4.is_loopback()
                && !v4.is_multicast()
                && !v4.is_broadcast()
                && !v4.is_link_local()
        }
        IpAddr::V6(v6) => {
            !v6.is_unspecified()
                && !v6.is_loopback()
                && !v6.is_multicast()
                && (v6.segments()[0] & 0xffc0) != 0xfe80
        }
    }
}

fn probe_sockaddr(family: ADDRESS_FAMILY) -> SOCKADDR_INET {
    if family == AF_INET6 {
        sockaddr_v6(PROBE_V6)
    } else {
        sockaddr_v4(PROBE_V4)
    }
}

fn source_ip_for(if_index: u32, target_ip: IpAddr) -> Option<IpAddr> {
    if if_index == 0 {
        return None;
    }
    let dest = match target_ip.to_canonical() {
        IpAddr::V4(_) => sockaddr_v4(PROBE_V4),
        IpAddr::V6(_) => sockaddr_v6(PROBE_V6),
    };
    let mut route = MIB_IPFORWARD_ROW2::default();
    let mut source = SOCKADDR_INET::default();
    let rc = unsafe { GetBestRoute2(None, if_index, None, &dest, 0, &mut route, &mut source) };
    if rc != ERROR_SUCCESS || route.InterfaceIndex != if_index {
        return None;
    }
    sockaddr_ip(&source).filter(|ip| is_usable_source(*ip))
}

fn discover_live_default(
    family: ADDRESS_FAMILY,
    ours_index: u32,
    ours_luid: u64,
) -> Option<PhysicalEgress> {
    let mut table = std::mem::MaybeUninit::<*mut MIB_IPFORWARD_TABLE2>::uninit();
    if unsafe { GetIpForwardTable2(family, table.as_mut_ptr()) } != ERROR_SUCCESS {
        return None;
    }
    // SAFETY: a successful call initialized `table`.
    let table = unsafe { table.assume_init() };
    // SAFETY: the table holds `NumEntries` rows until `FreeMibTable`.
    let rows = unsafe {
        std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize)
    };
    let probe = probe_sockaddr(family);
    let mut candidates = Vec::new();
    let probe_ip = sockaddr_ip(&probe);
    for row in rows {
        let prefix_len = row.DestinationPrefix.PrefixLength;
        let (Some(prefix), Some(to)) = (sockaddr_ip(&row.DestinationPrefix.Prefix), probe_ip)
        else {
            continue;
        };
        if !covers_probe(prefix, prefix_len, to) {
            continue;
        }
        let Some(if_index) = resolve_route_index(row, ours_luid) else {
            continue;
        };
        if if_index == ours_index {
            continue;
        }
        let mut if_row = MIB_IF_ROW2 {
            InterfaceIndex: if_index,
            ..Default::default()
        };
        if unsafe { GetIfEntry2(&mut if_row) } != ERROR_SUCCESS
            || if_row.OperStatus != IfOperStatusUp
        {
            continue;
        }
        let mut ip_if = MIB_IPINTERFACE_ROW::default();
        unsafe { InitializeIpInterfaceEntry(&mut ip_if) };
        ip_if.Family = family;
        ip_if.InterfaceIndex = if_index;
        if unsafe { GetIpInterfaceEntry(&mut ip_if) } != ERROR_SUCCESS {
            continue;
        }
        let mut best = MIB_IPFORWARD_ROW2::default();
        let mut src = SOCKADDR_INET::default();
        if unsafe { GetBestRoute2(None, if_index, None, &probe, 0, &mut best, &mut src) }
            != ERROR_SUCCESS
            || best.InterfaceIndex != if_index
        {
            continue;
        }
        let Some(source) = sockaddr_ip(&src).filter(|ip| is_usable_source(*ip)) else {
            continue;
        };
        let next_hop = sockaddr_ip(&row.NextHop).filter(|ip| !ip.is_unspecified());
        candidates.push(EgressCandidate {
            if_index,
            luid: unsafe { row.InterfaceLuid.Value },
            prefix_len,
            cost: row.Metric.saturating_add(ip_if.Metric),
            is_hardware: is_network_card(if_index),
            source,
            next_hop,
        });
    }
    unsafe { FreeMibTable(table.cast_const().cast()) };
    select_best_egress(&candidates)
}

/// Resolve the active `(if_index, preferred_source_ip)` for `target`.
/// Validates static guard indices first so invalid `0` indices always fail loudly.
pub(crate) fn resolve_egress(
    v4: u32,
    v6: Option<u32>,
    target: SocketAddr,
) -> std::io::Result<Option<(u32, Option<IpAddr>)>> {
    let ip = target.ip().to_canonical();
    let static_idx = if ip.is_ipv6() {
        match v6 {
            Some(0) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "无效的 IPv6 物理网卡接口索引",
                ));
            }
            Some(idx) => idx,
            None => return Ok(None),
        }
    } else if v4 != 0 {
        v4
    } else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "无效的 IPv4 物理网卡接口索引",
        ));
    };

    if let Some(snap) = refresh_if_needed() {
        if ip.is_ipv6() {
            if let Some(egress) = snap.v6 {
                return Ok(Some((egress.if_index, egress.source)));
            }
        } else {
            return Ok(Some((snap.v4.if_index, snap.v4.source)));
        }
    }
    Ok(Some((static_idx, source_ip_for(static_idx, ip))))
}

/// Preferred local source IP to pre-bind on an outbound UDP socket for `target`.
pub(crate) fn bind_source_ip(v4: u32, v6: Option<u32>, target: SocketAddr) -> Option<IpAddr> {
    resolve_egress(v4, v6, target).ok().flatten()?.1
}

fn apply_unicast_if(handle: SOCKET, is_v6: bool, if_index: u32) -> std::io::Result<()> {
    // Winsock expects IPv4 IP_UNICAST_IF in network order and IPV6_UNICAST_IF in host order.
    let (level, option, bytes) = if is_v6 {
        (IPPROTO_IPV6.0, IPV6_UNICAST_IF, if_index.to_ne_bytes())
    } else {
        (IPPROTO_IP.0, IP_UNICAST_IF, if_index.to_be_bytes())
    };
    if unsafe { setsockopt(handle, level, option, Some(&bytes)) } == SOCKET_ERROR {
        return Err(std::io::Error::from_raw_os_error(unsafe {
            WSAGetLastError().0
        }));
    }
    Ok(())
}

fn is_socket_unbound(handle: SOCKET) -> bool {
    let mut storage = SOCKADDR_INET::default();
    let mut len = size_of::<SOCKADDR_INET>() as i32;
    let rc = unsafe {
        getsockname(
            handle,
            (&mut storage as *mut SOCKADDR_INET).cast::<SOCKADDR>(),
            &mut len,
        )
    };
    rc == SOCKET_ERROR && unsafe { WSAGetLastError() } == WSAEINVAL
}

fn bind_source(handle: SOCKET, ip: IpAddr, if_index: u32) -> std::io::Result<()> {
    let rc = match ip.to_canonical() {
        IpAddr::V4(v4) => {
            let addr = SOCKADDR_IN {
                sin_family: AF_INET,
                sin_port: 0,
                sin_addr: IN_ADDR {
                    S_un: IN_ADDR_0 {
                        S_addr: u32::from_ne_bytes(v4.octets()),
                    },
                },
                sin_zero: [0; 8],
            };
            unsafe {
                bind(
                    handle,
                    (&addr as *const SOCKADDR_IN).cast::<SOCKADDR>(),
                    size_of::<SOCKADDR_IN>() as i32,
                )
            }
        }
        IpAddr::V6(v6) => {
            let scope_id = if v6.is_unicast_link_local() {
                if_index
            } else {
                0
            };
            let addr = SOCKADDR_IN6 {
                sin6_family: AF_INET6,
                sin6_port: 0,
                sin6_flowinfo: 0,
                sin6_addr: IN6_ADDR {
                    u: IN6_ADDR_0 { Byte: v6.octets() },
                },
                Anonymous: SOCKADDR_IN6_0 {
                    sin6_scope_id: scope_id,
                },
            };
            unsafe {
                bind(
                    handle,
                    (&addr as *const SOCKADDR_IN6).cast::<SOCKADDR>(),
                    size_of::<SOCKADDR_IN6>() as i32,
                )
            }
        }
    };
    if rc == SOCKET_ERROR {
        return Err(std::io::Error::from_raw_os_error(unsafe {
            WSAGetLastError().0
        }));
    }
    Ok(())
}

/// Pin `handle` to the live physical interface and bind unbound sockets to its
/// preferred source IP, refreshing once on `WSAEADDRNOTAVAIL` (10049).
pub(crate) fn protect_socket(
    handle: SOCKET,
    v4: u32,
    v6: Option<u32>,
    target: SocketAddr,
) -> std::io::Result<()> {
    let is_v6 = target.ip().to_canonical().is_ipv6();
    let Some((if_index, source_ip)) = resolve_egress(v4, v6, target)? else {
        return Ok(());
    };
    apply_unicast_if(handle, is_v6, if_index)?;
    if is_socket_unbound(handle) {
        if let Some(src) = source_ip {
            if let Err(err) = bind_source(handle, src, if_index) {
                if err.raw_os_error() == Some(WSAEADDRNOTAVAIL.0) {
                    invalidate();
                    if let Some((fresh_if, fresh_src)) = resolve_egress(v4, v6, target)? {
                        apply_unicast_if(handle, is_v6, fresh_if)?;
                        if let Some(fresh_ip) = fresh_src {
                            bind_source(handle, fresh_ip, fresh_if)?;
                        }
                        return Ok(());
                    }
                }
                return Err(err);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "windows_egress_tests.rs"]
mod tests;
