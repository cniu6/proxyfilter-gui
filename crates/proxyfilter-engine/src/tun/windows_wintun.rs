//! Dynamic `wintun.dll` loader and Windows IP Helper route/interface manager
//! supporting Windows 7 SP1+, 8.1, 10, and 11 (x64, ARM64, x86) with Secure Boot
//! and HVCI enabled.

use super::device::{
    active_tun_ipv4, beats_split_routes, OutboundGuard, TunConfig, TunDevice, WakeControl, Waker,
};
use super::windows_egress::{self, EgressRegistration, PhysicalEgress};
use crate::embedded_drivers::DriverLibrary;
use anyhow::{ensure, Context, Result};
use parking_lot::{Condvar, Mutex, RwLock};
use std::collections::HashSet;
use std::ffi::{c_void, OsStr};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::{GUID, PCSTR, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_BUFFER_OVERFLOW, ERROR_NOT_FOUND, ERROR_OBJECT_ALREADY_EXISTS,
    ERROR_SUCCESS, HANDLE, HMODULE,
};
use windows::Win32::NetworkManagement::IpHelper::{
    ConvertInterfaceLuidToIndex, CreateIpForwardEntry2, CreateUnicastIpAddressEntry,
    DeleteIpForwardEntry2, DeleteUnicastIpAddressEntry, FreeMibTable, GetBestRoute2, GetIfEntry2,
    GetIpForwardTable2, GetIpInterfaceEntry, GetUnicastIpAddressEntry, InitializeIpForwardEntry,
    InitializeIpInterfaceEntry, InitializeUnicastIpAddressEntry, SetIpInterfaceEntry, MIB_IF_ROW2,
    MIB_IPFORWARD_ROW2, MIB_IPFORWARD_TABLE2, MIB_IPINTERFACE_ROW, MIB_UNICASTIPADDRESS_ROW,
};
use windows::Win32::NetworkManagement::Ndis::NET_LUID_LH;
use windows::Win32::Networking::WinSock::{
    ADDRESS_FAMILY, AF_INET, AF_INET6, IN6_ADDR, IN6_ADDR_0, IN_ADDR, IN_ADDR_0, SOCKADDR_IN,
    SOCKADDR_IN6, SOCKADDR_IN6_0, SOCKADDR_INET,
};
use windows::Win32::System::LibraryLoader::GetProcAddress;
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects};

const WINTUN_RING_CAPACITY: u32 = 0x0100_0000; // 16 MiB ring buffer
const WINTUN_RING_FALLBACK_CAPACITY: u32 = 0x0080_0000; // 8 MiB fallback
const TX_RING_RETRY_LIMIT: Duration = Duration::from_millis(2);
const TX_RING_SPIN_RETRIES: u32 = 32;
const WINTUN_ADAPTER_GUID: GUID = GUID::from_u128(0x9f4c_5d61_7e82_4a31_b540_2209_c0a8_1801);

type WintunCreateAdapterFn = unsafe extern "system" fn(
    name: *const u16,
    tunnel_type: *const u16,
    requested_guid: *const GUID,
) -> *mut c_void;
type WintunCloseAdapterFn = unsafe extern "system" fn(adapter: *mut c_void);
type WintunGetAdapterLuidFn = unsafe extern "system" fn(adapter: *mut c_void, luid: *mut u64);
type WintunStartSessionFn =
    unsafe extern "system" fn(adapter: *mut c_void, capacity: u32) -> *mut c_void;
type WintunEndSessionFn = unsafe extern "system" fn(session: *mut c_void);
type WintunGetReadWaitEventFn = unsafe extern "system" fn(session: *mut c_void) -> HANDLE;
type WintunReceivePacketFn =
    unsafe extern "system" fn(session: *mut c_void, packet_size: *mut u32) -> *const u8;
type WintunReleaseReceivePacketFn =
    unsafe extern "system" fn(session: *mut c_void, packet: *const u8);
type WintunAllocateSendPacketFn =
    unsafe extern "system" fn(session: *mut c_void, packet_size: u32) -> *mut u8;
type WintunSendPacketFn = unsafe extern "system" fn(session: *mut c_void, packet: *const u8);

struct WintunApi {
    _library: Arc<DriverLibrary>,
    create_adapter: WintunCreateAdapterFn,
    close_adapter: WintunCloseAdapterFn,
    get_adapter_luid: WintunGetAdapterLuidFn,
    start_session: WintunStartSessionFn,
    end_session: WintunEndSessionFn,
    get_read_wait_event: WintunGetReadWaitEventFn,
    receive_packet: WintunReceivePacketFn,
    release_receive_packet: WintunReleaseReceivePacketFn,
    allocate_send_packet: WintunAllocateSendPacketFn,
    send_packet: WintunSendPacketFn,
}

unsafe impl Send for WintunApi {}
unsafe impl Sync for WintunApi {}

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

unsafe fn load_sym<T>(module: HMODULE, name: &[u8]) -> Result<T> {
    let ptr = GetProcAddress(module, PCSTR(name.as_ptr())).with_context(|| {
        format!(
            "wintun.dll 缺少导出符号 {}",
            String::from_utf8_lossy(name).trim_end_matches('\0')
        )
    })?;
    Ok(std::mem::transmute_copy(&ptr))
}

impl WintunApi {
    fn load() -> Result<Self> {
        let library = DriverLibrary::load("wintun.dll")?;
        let module = library.module;
        unsafe {
            Ok(Self {
                _library: library,
                create_adapter: load_sym(module, b"WintunCreateAdapter\0")?,
                close_adapter: load_sym(module, b"WintunCloseAdapter\0")?,
                get_adapter_luid: load_sym(module, b"WintunGetAdapterLUID\0")?,
                start_session: load_sym(module, b"WintunStartSession\0")?,
                end_session: load_sym(module, b"WintunEndSession\0")?,
                get_read_wait_event: load_sym(module, b"WintunGetReadWaitEvent\0")?,
                receive_packet: load_sym(module, b"WintunReceivePacket\0")?,
                release_receive_packet: load_sym(module, b"WintunReleaseReceivePacket\0")?,
                allocate_send_packet: load_sym(module, b"WintunAllocateSendPacket\0")?,
                send_packet: load_sym(module, b"WintunSendPacket\0")?,
            })
        }
    }
}

pub(super) fn sockaddr_v4(ip: Ipv4Addr) -> SOCKADDR_INET {
    let mut inet = SOCKADDR_INET::default();
    inet.Ipv4 = SOCKADDR_IN {
        sin_family: AF_INET,
        sin_port: 0,
        sin_addr: IN_ADDR {
            S_un: IN_ADDR_0 {
                S_addr: u32::from_ne_bytes(ip.octets()),
            },
        },
        sin_zero: [0; 8],
    };
    inet
}

pub(super) fn sockaddr_v6(ip: Ipv6Addr) -> SOCKADDR_INET {
    let mut inet = SOCKADDR_INET::default();
    inet.Ipv6 = SOCKADDR_IN6 {
        sin6_family: AF_INET6,
        sin6_port: 0,
        sin6_flowinfo: 0,
        sin6_addr: IN6_ADDR {
            u: IN6_ADDR_0 { Byte: ip.octets() },
        },
        Anonymous: SOCKADDR_IN6_0 { sin6_scope_id: 0 },
    };
    inet
}

/// Route creation is fail-closed: only success and "already present" may be
/// ignored, so a proxy bypass route can never silently become a TUN route.
pub(super) fn windows_route_failure_is_fatal(code: u32) -> bool {
    code != ERROR_SUCCESS.0 && code != ERROR_OBJECT_ALREADY_EXISTS.0
}

/// Only an address this run actually added may be removed during rollback.
pub(super) fn windows_should_remove_v6_address(added_by_this_run: bool) -> bool {
    added_by_this_run
}

#[derive(Clone, Copy)]
struct PhysicalRoute {
    luid: NET_LUID_LH,
    if_index: u32,
    next_hop: SOCKADDR_INET,
    source: Option<IpAddr>,
    mtu: Option<u16>,
}

impl PhysicalRoute {
    fn egress(self) -> PhysicalEgress {
        PhysicalEgress {
            if_index: self.if_index,
            luid: unsafe { self.luid.Value },
            source: self.source,
            next_hop: sockaddr_ip(&self.next_hop).filter(|ip| !ip.is_unspecified()),
            mtu: self.mtu,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EgressKey {
    v4_if_index: u32,
    v4_luid: u64,
    v4_source: Option<IpAddr>,
    v4_next_hop: Option<IpAddr>,
    v6: Option<(u32, u64, Option<IpAddr>)>,
}

impl EgressKey {
    fn from_egress(v4: PhysicalEgress, v6: Option<PhysicalEgress>) -> Self {
        Self {
            v4_if_index: v4.if_index,
            v4_luid: v4.luid,
            v4_source: v4.source,
            v4_next_hop: v4.next_hop,
            v6: v6.map(|e| (e.if_index, e.luid, e.next_hop)),
        }
    }

    fn route_changed_from(self, other: Self) -> bool {
        self.v4_if_index != other.v4_if_index
            || self.v4_luid != other.v4_luid
            || self.v4_next_hop != other.v4_next_hop
            || self.v6 != other.v6
    }
}

fn should_retarget_bypass(
    old_if_index: u32,
    old_luid: u64,
    old_next_hop: Option<IpAddr>,
    egress: PhysicalEgress,
) -> bool {
    (old_if_index != 0 && old_if_index != egress.if_index)
        || old_luid != egress.luid
        || old_next_hop != egress.next_hop
}

/// Validate that a `GetBestRoute2` row identifies a non-loopback physical
/// interface distinct from our own Wintun adapter, returning its non-zero index.
fn accept_physical_route(
    is_loopback: bool,
    route_luid: u64,
    adapter_luid: u64,
    if_index: u32,
) -> Option<u32> {
    if is_loopback || route_luid == 0 || route_luid == adapter_luid || if_index == 0 {
        return None;
    }
    Some(if_index)
}

pub(super) fn resolve_route_index(route: &MIB_IPFORWARD_ROW2, adapter_luid: u64) -> Option<u32> {
    let raw_luid = unsafe { route.InterfaceLuid.Value };
    let if_index = if route.InterfaceIndex != 0 {
        route.InterfaceIndex
    } else {
        let mut converted = 0u32;
        let rc = unsafe { ConvertInterfaceLuidToIndex(&route.InterfaceLuid, &mut converted) };
        if rc == ERROR_SUCCESS {
            converted
        } else {
            0
        }
    };
    accept_physical_route(route.Loopback, raw_luid, adapter_luid, if_index)
}

/// Saved list of the proxy bypass routes on the physical interface. Routes
/// on the Wintun adapter go away with it; these would not.
pub(crate) const SAVED_BYPASS: &str = "tun-bypass-routes";

/// Tracks `/32` and `/128` proxy bypass routes installed by this process so
/// `routed_around_tunnel` never mistakes our own bypass routes for foreign LAN
/// or static routes and strips `IP_UNICAST_IF` / source-IP binding protection.
static OWN_BYPASS_IPS: RwLock<Option<HashSet<IpAddr>>> = RwLock::new(None);

fn is_own_bypass_ip(ip: IpAddr) -> bool {
    let canonical = ip.to_canonical();
    OWN_BYPASS_IPS
        .read()
        .as_ref()
        .is_some_and(|set| set.contains(&canonical))
}

fn set_own_bypass_ips(ips: impl IntoIterator<Item = IpAddr>) {
    let set: HashSet<IpAddr> = ips.into_iter().map(|ip| ip.to_canonical()).collect();
    let mut slot = OWN_BYPASS_IPS.write();
    if set.is_empty() {
        *slot = None;
    } else {
        *slot = Some(set);
    }
}

fn build_bypass_row(ip: IpAddr, egress: PhysicalEgress) -> MIB_IPFORWARD_ROW2 {
    let mut row = MIB_IPFORWARD_ROW2::default();
    unsafe { InitializeIpForwardEntry(&mut row) };
    row.InterfaceLuid = NET_LUID_LH { Value: egress.luid };
    row.InterfaceIndex = egress.if_index;
    match ip.to_canonical() {
        IpAddr::V4(v4) => {
            row.DestinationPrefix.Prefix = sockaddr_v4(v4);
            row.DestinationPrefix.PrefixLength = 32;
            let nh = match egress.next_hop {
                Some(IpAddr::V4(g)) => g,
                _ => Ipv4Addr::UNSPECIFIED,
            };
            row.NextHop = sockaddr_v4(nh);
        }
        IpAddr::V6(v6) => {
            row.DestinationPrefix.Prefix = sockaddr_v6(v6);
            row.DestinationPrefix.PrefixLength = 128;
            let nh = match egress.next_hop {
                Some(IpAddr::V6(g)) => g,
                _ => Ipv6Addr::UNSPECIFIED,
            };
            row.NextHop = sockaddr_v6(nh);
        }
    }
    row.Metric = 1;
    row
}

fn compute_bypass_diff(
    current: &[IpAddr],
    desired: &[IpAddr],
    ipv6_enabled: bool,
) -> (Vec<IpAddr>, Vec<IpAddr>) {
    let current_set: HashSet<IpAddr> = current.iter().map(IpAddr::to_canonical).collect();
    let mut desired_set = HashSet::new();
    let mut to_add = Vec::new();
    for &raw in desired {
        let ip = raw.to_canonical();
        if ip.is_loopback() || ip.is_unspecified() || (ip.is_ipv6() && !ipv6_enabled) {
            continue;
        }
        if desired_set.insert(ip) && !current_set.contains(&ip) {
            to_add.push(ip);
        }
    }
    let mut to_remove = Vec::new();
    for &raw in current {
        let ip = raw.to_canonical();
        if !desired_set.contains(&ip) && !to_remove.contains(&ip) {
            to_remove.push(ip);
        }
    }
    (to_add, to_remove)
}

pub(super) fn sockaddr_ip(addr: &SOCKADDR_INET) -> Option<IpAddr> {
    // SAFETY: the family field is shared by every member of the union.
    unsafe {
        match addr.si_family {
            AF_INET => Some(IpAddr::from(addr.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes())),
            AF_INET6 => Some(IpAddr::from(addr.Ipv6.sin6_addr.u.Byte)),
            _ => None,
        }
    }
}

struct RouteGuard {
    split_rows: Vec<MIB_IPFORWARD_ROW2>,
    bypass_rows: Vec<(IpAddr, MIB_IPFORWARD_ROW2)>,
    /// Bypass IPs whose routes already existed before this run started; kept
    /// in `OWN_BYPASS_IPS` so our own proxy sockets stay protected, but never
    /// deleted on `Drop`.
    existing_bypass_ips: Vec<IpAddr>,
    /// Addresses this run added. IPv4 is left untouched because old configs
    /// relied on the adapter keeping its address; a pre-existing ULA address
    /// is not ours to delete even when the opt-in is enabled.
    addresses: Vec<MIB_UNICASTIPADDRESS_ROW>,
}

unsafe impl Send for RouteGuard {}
unsafe impl Sync for RouteGuard {}

impl RouteGuard {
    fn configure(
        adapter_luid: u64,
        cfg: &TunConfig,
    ) -> Result<(Self, OutboundGuard, PhysicalEgress, Option<PhysicalEgress>)> {
        let luid = NET_LUID_LH {
            Value: adapter_luid,
        };

        // 1. Discover the physical default interfaces BEFORE installing TUN
        // split routes so outbound sockets bypass Wintun without looping.
        // IPv6 discovery is only required when the user explicitly opted in;
        // old (v4-only) configs keep their byte-for-byte previous scope.
        let physical_v4 = discover_physical_default_v4(adapter_luid)
            .context("找不到物理默认 IPv4 出口网卡，无法避免 TUN 回环")?;
        let physical_v6_route =
            if cfg.ipv6_enabled {
                Some(discover_physical_default_v6(adapter_luid).context(
                    "找不到物理默认 IPv6 出口网卡，无法安全接管 IPv6（未安装 IPv6 路由）",
                )?)
            } else {
                None
            };
        let physical_v6_index = physical_v6_route.map(|route| route.if_index);

        // 2. Assign unicast IPv4 address on the Wintun adapter.
        let mut ip_row = MIB_UNICASTIPADDRESS_ROW::default();
        unsafe { InitializeUnicastIpAddressEntry(&mut ip_row) };
        ip_row.InterfaceLuid = luid;
        ip_row.Address = sockaddr_v4(cfg.ipv4_addr);
        ip_row.OnLinkPrefixLength = cfg.ipv4_prefix;
        ip_row.DadState = windows::Win32::Networking::WinSock::IpDadStatePreferred;
        let ip_err = unsafe { CreateUnicastIpAddressEntry(&ip_row) };
        ensure!(
            ip_err == ERROR_SUCCESS || ip_err == ERROR_OBJECT_ALREADY_EXISTS,
            "配置 Wintun 网卡 IPv4 地址失败 (code {})",
            ip_err.0
        );
        // "Already exists" also means another adapter holds the address. Taking
        // over the routes then would swallow every connection and answer none.
        if ip_err == ERROR_OBJECT_ALREADY_EXISTS {
            let mut held = ip_row;
            ensure!(
                unsafe { GetUnicastIpAddressEntry(&mut held) } == ERROR_SUCCESS,
                "TUN 地址 {} 已被另一张网卡占用，请先停掉占用它的程序",
                cfg.ipv4_addr
            );
        }

        let mut guard = Self {
            split_rows: Vec::new(),
            bypass_rows: Vec::new(),
            existing_bypass_ips: Vec::new(),
            addresses: Vec::new(),
        };

        if ip_err == ERROR_SUCCESS {
            guard.addresses.push(ip_row);
        }

        // 3. Pin upstream proxy IPs that only the default route covers (/32 or
        // /128) in addition to socket-level interface pinning. A server with a
        // narrower route (its own LAN, a static route, a VPN) is already kept
        // out of the tunnel: a host route through the default gateway would
        // cut every program off from a proxy on the local network.
        // v6 bypasses are only installed with the explicit opt-in.
        for &ip in &cfg.bypass_ips {
            match ip {
                IpAddr::V4(v4) => {
                    if v4.is_loopback() || v4.is_unspecified() {
                        continue;
                    }
                    let Some(via) = bypass_via(ip, adapter_luid, physical_v4) else {
                        continue;
                    };
                    let mut row = MIB_IPFORWARD_ROW2::default();
                    unsafe { InitializeIpForwardEntry(&mut row) };
                    row.InterfaceLuid = via.luid;
                    row.InterfaceIndex = via.if_index;
                    row.DestinationPrefix.Prefix = sockaddr_v4(v4);
                    row.DestinationPrefix.PrefixLength = 32;
                    row.NextHop = via.next_hop;
                    row.Metric = 1;
                    let rc = unsafe { CreateIpForwardEntry2(&row) };
                    if windows_route_failure_is_fatal(rc.0) {
                        return Err(anyhow::anyhow!(
                            "安装 IPv4 代理节点绕过路由失败 (code {})",
                            rc.0
                        ));
                    }
                    if rc == ERROR_SUCCESS {
                        guard.bypass_rows.push((ip, row));
                        guard.sync_own_bypass_ips();
                        guard.record_bypass();
                    } else if rc == ERROR_OBJECT_ALREADY_EXISTS {
                        guard.existing_bypass_ips.push(ip.to_canonical());
                        guard.sync_own_bypass_ips();
                    }
                }
                IpAddr::V6(v6) if cfg.ipv6_enabled => {
                    if v6.is_loopback() || v6.is_unspecified() {
                        continue;
                    }
                    let Some(v6_route) = physical_v6_route else {
                        continue;
                    };
                    let Some(via) = bypass_via(ip, adapter_luid, v6_route) else {
                        continue;
                    };
                    let mut row = MIB_IPFORWARD_ROW2::default();
                    unsafe { InitializeIpForwardEntry(&mut row) };
                    row.InterfaceLuid = via.luid;
                    row.InterfaceIndex = via.if_index;
                    row.DestinationPrefix.Prefix = sockaddr_v6(v6);
                    row.DestinationPrefix.PrefixLength = 128;
                    row.NextHop = via.next_hop;
                    row.Metric = 1;
                    let rc = unsafe { CreateIpForwardEntry2(&row) };
                    if windows_route_failure_is_fatal(rc.0) {
                        return Err(anyhow::anyhow!(
                            "安装 IPv6 代理节点绕过路由失败 (code {})",
                            rc.0
                        ));
                    }
                    if rc == ERROR_SUCCESS {
                        guard.bypass_rows.push((ip, row));
                        guard.sync_own_bypass_ips();
                        guard.record_bypass();
                    } else if rc == ERROR_OBJECT_ALREADY_EXISTS {
                        guard.existing_bypass_ips.push(ip.to_canonical());
                        guard.sync_own_bypass_ips();
                    }
                }
                IpAddr::V6(_) => {}
            }
        }

        // 4. Install split-default routes (0.0.0.0/1 + 128.0.0.0/1) so original
        // 0.0.0.0/0 is untouched. IPv6 sheared routes are opt-in only.
        for base in [Ipv4Addr::new(0, 0, 0, 0), Ipv4Addr::new(128, 0, 0, 0)] {
            let mut row = MIB_IPFORWARD_ROW2::default();
            unsafe { InitializeIpForwardEntry(&mut row) };
            row.InterfaceLuid = luid;
            row.DestinationPrefix.Prefix = sockaddr_v4(base);
            row.DestinationPrefix.PrefixLength = 1;
            row.NextHop = sockaddr_v4(Ipv4Addr::UNSPECIFIED);
            row.Metric = 5;
            let rc = unsafe { CreateIpForwardEntry2(&row) };
            if windows_route_failure_is_fatal(rc.0) {
                return Err(anyhow::anyhow!(
                    "安装 TUN 分裂默认路由 {base}/1 失败 (code {})",
                    rc.0
                ));
            }
            if rc == ERROR_SUCCESS {
                guard.split_rows.push(row);
            }
        }
        if cfg.ipv6_enabled {
            let mut ip_row = MIB_UNICASTIPADDRESS_ROW::default();
            unsafe { InitializeUnicastIpAddressEntry(&mut ip_row) };
            ip_row.InterfaceLuid = luid;
            ip_row.Address = sockaddr_v6(cfg.ipv6_addr);
            ip_row.OnLinkPrefixLength = cfg.ipv6_prefix;
            ip_row.DadState = windows::Win32::Networking::WinSock::IpDadStatePreferred;
            let ip_err = unsafe { CreateUnicastIpAddressEntry(&ip_row) };
            ensure!(
                ip_err == ERROR_SUCCESS || ip_err == ERROR_OBJECT_ALREADY_EXISTS,
                "配置 Wintun 网卡 IPv6 地址失败 (code {})",
                ip_err.0
            );
            // "Already exists" also means another adapter holds the address.
            // Verify it belongs to this adapter before installing v6 split routes.
            if ip_err == ERROR_OBJECT_ALREADY_EXISTS {
                let mut held = ip_row;
                ensure!(
                    unsafe { GetUnicastIpAddressEntry(&mut held) } == ERROR_SUCCESS,
                    "TUN IPv6 地址 {} 已被另一张网卡占用，请先停掉占用它的程序",
                    cfg.ipv6_addr
                );
            }
            // Do not delete a ULA address that was already on a reused adapter.
            if windows_should_remove_v6_address(ip_err == ERROR_SUCCESS) {
                guard.addresses.push(ip_row);
            }
            for base in [
                Ipv6Addr::UNSPECIFIED,
                Ipv6Addr::new(0x8000, 0, 0, 0, 0, 0, 0, 0),
            ] {
                let mut row = MIB_IPFORWARD_ROW2::default();
                unsafe { InitializeIpForwardEntry(&mut row) };
                row.InterfaceLuid = luid;
                row.DestinationPrefix.Prefix = sockaddr_v6(base);
                row.DestinationPrefix.PrefixLength = 1;
                row.NextHop = sockaddr_v6(Ipv6Addr::UNSPECIFIED);
                row.Metric = 5;
                let rc = unsafe { CreateIpForwardEntry2(&row) };
                if windows_route_failure_is_fatal(rc.0) {
                    return Err(anyhow::anyhow!(
                        "安装 TUN IPv6 分裂默认路由失败 (code {})",
                        rc.0
                    ));
                }
                if rc == ERROR_SUCCESS {
                    guard.split_rows.push(row);
                }
            }
        }

        // Sync the adapter's OS-visible MTU with `cfg.mtu` instead of leaving
        // Wintun at its 65535 default, which advertises oversized MSS values.
        configure_interface_mtu(luid, AF_INET, cfg.mtu);
        if cfg.ipv6_enabled {
            configure_interface_mtu(luid, AF_INET6, cfg.mtu);
        }

        let outbound_guard = OutboundGuard::WindowsUnicastIf {
            v4: physical_v4.if_index,
            v6: physical_v6_index,
        };
        Ok((
            guard,
            outbound_guard,
            physical_v4.egress(),
            physical_v6_route.map(PhysicalRoute::egress),
        ))
    }
}

fn configure_interface_mtu(luid: NET_LUID_LH, family: ADDRESS_FAMILY, mtu: u16) {
    let mut row = MIB_IPINTERFACE_ROW::default();
    unsafe { InitializeIpInterfaceEntry(&mut row) };
    row.Family = family;
    row.InterfaceLuid = luid;
    let rc = unsafe { GetIpInterfaceEntry(&mut row) };
    if rc != ERROR_SUCCESS {
        tracing::warn!(
            code = rc.0,
            ?family,
            "GetIpInterfaceEntry failed for Wintun MTU"
        );
        return;
    }
    row.SitePrefixLength = 0;
    row.NlMtu = u32::from(mtu);
    // Allow replies injected back into our own Wintun adapter even when a
    // socket is bound to a different local interface address.
    row.WeakHostReceive = true;
    let rc = unsafe { SetIpInterfaceEntry(&mut row) };
    if rc != ERROR_SUCCESS {
        tracing::warn!(
            code = rc.0,
            ?family,
            mtu,
            "SetIpInterfaceEntry failed for Wintun MTU"
        );
    }
}

impl RouteGuard {
    fn sync_own_bypass_ips(&self) {
        set_own_bypass_ips(
            self.bypass_rows
                .iter()
                .map(|(ip, _)| *ip)
                .chain(self.existing_bypass_ips.iter().copied()),
        );
    }

    fn record_bypass(&self) {
        let entries: Vec<_> = self
            .bypass_rows
            .iter()
            .map(|(ip, row)| crate::leftovers::RouteEntry {
                prefix: ipnet::IpNet::from(*ip),
                nic: unsafe { row.InterfaceLuid.Value }.to_string(),
                gateway: sockaddr_ip(&row.NextHop).map(|g| g.to_string()),
            })
            .collect();
        crate::leftovers::routes::record(SAVED_BYPASS, &entries);
    }

    fn sync_bypass_ips(
        &mut self,
        ips: &[IpAddr],
        ipv6_enabled: bool,
        v4_egress: Option<PhysicalEgress>,
        v6_egress: Option<PhysicalEgress>,
    ) {
        let current: Vec<IpAddr> = self
            .bypass_rows
            .iter()
            .map(|(ip, _)| *ip)
            .chain(self.existing_bypass_ips.iter().copied())
            .collect();
        let (to_add, to_remove) = compute_bypass_diff(&current, ips, ipv6_enabled);
        if to_add.is_empty() && to_remove.is_empty() {
            return;
        }
        let remove_set: HashSet<IpAddr> = to_remove.into_iter().collect();
        let mut changed = false;
        let mut own_changed = false;
        let before_existing = self.existing_bypass_ips.len();
        self.existing_bypass_ips
            .retain(|ip| !remove_set.contains(&ip.to_canonical()));
        if self.existing_bypass_ips.len() != before_existing {
            own_changed = true;
        }
        let mut kept = Vec::with_capacity(self.bypass_rows.len() + to_add.len());
        for (ip, row) in self.bypass_rows.drain(..) {
            if remove_set.contains(&ip.to_canonical()) {
                let rc = unsafe { DeleteIpForwardEntry2(&row) };
                if rc == ERROR_SUCCESS || rc == ERROR_NOT_FOUND {
                    changed = true;
                    own_changed = true;
                } else {
                    tracing::warn!(
                        code = rc.0,
                        "hot-reload bypass route removal failed; keeping record"
                    );
                    kept.push((ip, row));
                }
            } else {
                kept.push((ip, row));
            }
        }
        for ip in to_add {
            // Skip servers already reachable outside the tunnel's /1 split routes.
            if routed_around_tunnel(ip) {
                continue;
            }
            let egress = match ip {
                IpAddr::V4(_) => v4_egress,
                IpAddr::V6(_) => v6_egress,
            };
            let Some(egress) = egress else {
                continue;
            };
            let row = build_bypass_row(ip, egress);
            let rc = unsafe { CreateIpForwardEntry2(&row) };
            if windows_route_failure_is_fatal(rc.0) {
                tracing::warn!(code = rc.0, "hot-reload bypass route creation failed");
            } else if rc == ERROR_SUCCESS {
                kept.push((ip, row));
                changed = true;
                own_changed = true;
            } else if rc == ERROR_OBJECT_ALREADY_EXISTS {
                let canonical = ip.to_canonical();
                if !self.existing_bypass_ips.contains(&canonical) {
                    self.existing_bypass_ips.push(canonical);
                    own_changed = true;
                }
            }
        }
        self.bypass_rows = kept;
        if own_changed {
            self.sync_own_bypass_ips();
        }
        if changed {
            self.record_bypass();
        }
    }

    fn retarget_bypass(
        &mut self,
        new_v4: Option<PhysicalEgress>,
        new_v6: Option<PhysicalEgress>,
    ) -> bool {
        if self.bypass_rows.is_empty() {
            return true;
        }
        let mut next = Vec::with_capacity(self.bypass_rows.len());
        let mut changed = false;
        let mut all_ok = true;
        for (ip, old_row) in std::mem::take(&mut self.bypass_rows) {
            let target = match ip {
                IpAddr::V4(_) => new_v4,
                IpAddr::V6(_) => new_v6,
            };
            let Some(egress) = target else {
                next.push((ip, old_row));
                continue;
            };
            let old_luid = unsafe { old_row.InterfaceLuid.Value };
            let old_next_hop = sockaddr_ip(&old_row.NextHop).filter(|ip| !ip.is_unspecified());
            if !should_retarget_bypass(old_row.InterfaceIndex, old_luid, old_next_hop, egress) {
                next.push((ip, old_row));
                continue;
            }
            let new_row = build_bypass_row(ip, egress);
            let rc = unsafe { CreateIpForwardEntry2(&new_row) };
            if rc == ERROR_SUCCESS {
                let del_rc = unsafe { DeleteIpForwardEntry2(&old_row) };
                if del_rc == ERROR_SUCCESS || del_rc == ERROR_NOT_FOUND {
                    next.push((ip, new_row));
                    changed = true;
                } else {
                    all_ok = false;
                    tracing::warn!(
                        code = del_rc.0,
                        "old bypass route cleanup failed; rolling back new route and keeping previous record"
                    );
                    let rollback_rc = unsafe { DeleteIpForwardEntry2(&new_row) };
                    if rollback_rc != ERROR_SUCCESS && rollback_rc != ERROR_NOT_FOUND {
                        tracing::warn!(
                            code = rollback_rc.0,
                            "new bypass route rollback failed after old route cleanup failure"
                        );
                    }
                    next.push((ip, old_row));
                }
            } else if rc == ERROR_OBJECT_ALREADY_EXISTS {
                let canonical = ip.to_canonical();
                if !self.existing_bypass_ips.contains(&canonical) {
                    self.existing_bypass_ips.push(canonical);
                }
                changed = true;
                let del_rc = unsafe { DeleteIpForwardEntry2(&old_row) };
                if del_rc != ERROR_SUCCESS && del_rc != ERROR_NOT_FOUND {
                    all_ok = false;
                    tracing::warn!(
                        code = del_rc.0,
                        "old bypass route cleanup failed after target already existed; keeping previous record"
                    );
                    next.push((ip, old_row));
                }
            } else {
                all_ok = false;
                tracing::warn!(
                    code = rc.0,
                    "bypass route retarget failed; keeping previous route"
                );
                next.push((ip, old_row));
            }
        }
        self.bypass_rows = next;
        if changed {
            self.sync_own_bypass_ips();
            self.record_bypass();
        }
        all_ok
    }
}

impl Drop for RouteGuard {
    fn drop(&mut self) {
        let mut failed = Vec::new();
        for (ip, row) in self.bypass_rows.drain(..).rev() {
            let rc = unsafe { DeleteIpForwardEntry2(&row) };
            if rc != ERROR_SUCCESS && rc != ERROR_NOT_FOUND {
                tracing::warn!(code = rc.0, "bypass route cleanup failed; keeping record");
                failed.push((ip, row));
            }
        }
        failed.reverse();
        self.bypass_rows = failed;
        self.existing_bypass_ips.clear();
        set_own_bypass_ips(std::iter::empty());
        self.record_bypass();
        for row in self.split_rows.drain(..).rev() {
            let rc = unsafe { DeleteIpForwardEntry2(&row) };
            if rc != ERROR_SUCCESS && rc != ERROR_NOT_FOUND {
                tracing::warn!(code = rc.0, "split route cleanup failed");
            }
        }
        for row in self.addresses.drain(..).rev() {
            unsafe {
                let _ = DeleteUnicastIpAddressEntry(&row);
            }
        }
    }
}

fn adapter_index(luid: &NET_LUID_LH) -> Option<u32> {
    let mut index = 0u32;
    let rc = unsafe { ConvertInterfaceLuidToIndex(luid, &mut index) };
    (rc == ERROR_SUCCESS && index != 0).then_some(index)
}

/// Wait for our split routes to take effect, then ask `pin_ignored`.
fn loops_back_once_up(pinned: u32, ours: u32) -> bool {
    let started = Instant::now();
    // Index 0 pins nothing: it asks where unpinned traffic goes.
    while !pin_ignored(0, ours) && started.elapsed() < ROUTES_UP {
        std::thread::sleep(Duration::from_millis(100));
    }
    pin_ignored(pinned, ours)
}

/// How long a new adapter gets to make its routes count.
const ROUTES_UP: Duration = Duration::from_secs(3);

/// Whether a socket pinned to adapter `index` would still leave through `ours`.
/// Windows honors `IP_UNICAST_IF` for a network card, but for some virtual
/// adapters (the tunnel of Clash/mihomo) it takes the best route of all.
fn pin_ignored(index: u32, ours: u32) -> bool {
    // A documentation address: only the default and split routes cover it.
    let dest = sockaddr_v4(Ipv4Addr::new(192, 0, 2, 1));
    let mut route = MIB_IPFORWARD_ROW2::default();
    let mut source = SOCKADDR_INET::default();
    let rc = unsafe { GetBestRoute2(None, index, None, &dest, 0, &mut route, &mut source) };
    rc == ERROR_SUCCESS && route.InterfaceIndex == ours
}

/// The cost Windows gives a default route: its own metric plus the adapter's.
fn route_cost(route: &MIB_IPFORWARD_ROW2) -> Option<u32> {
    let mut adapter = MIB_IPINTERFACE_ROW::default();
    unsafe { InitializeIpInterfaceEntry(&mut adapter) };
    adapter.Family = AF_INET;
    adapter.InterfaceIndex = route.InterfaceIndex;
    let rc = unsafe { GetIpInterfaceEntry(&mut adapter) };
    (rc == ERROR_SUCCESS).then(|| route.Metric.saturating_add(adapter.Metric))
}

pub(super) fn is_network_card(index: u32) -> bool {
    let mut row = MIB_IF_ROW2 {
        InterfaceIndex: index,
        ..Default::default()
    };
    let rc = unsafe { GetIfEntry2(&mut row) };
    // Bit 0 is `HardwareInterface`.
    rc == ERROR_SUCCESS && row.InterfaceAndOperStatusFlags._bitfield & 1 != 0
}

/// Whether a virtual adapter has appeared with a better default route than the
/// card we are pinned to, and Windows will not let us pin to it: the tunnel of
/// another program that was started after ours.
fn rival_tunnel(ours: u32, pinned: u32) -> bool {
    let mut table = std::mem::MaybeUninit::<*mut MIB_IPFORWARD_TABLE2>::uninit();
    if unsafe { GetIpForwardTable2(AF_INET, table.as_mut_ptr()) } != ERROR_SUCCESS {
        return false;
    }
    // SAFETY: a successful call has written the table pointer.
    let table = unsafe { table.assume_init() };
    // SAFETY: the call succeeded, so the table holds `NumEntries` rows until freed.
    let rows = unsafe {
        std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize)
    };
    let defaults = || {
        rows.iter()
            .filter(|r| r.DestinationPrefix.PrefixLength == 0)
    };
    let pinned_cost = defaults()
        .filter(|r| r.InterfaceIndex == pinned)
        .filter_map(route_cost)
        .min()
        .unwrap_or(u32::MAX);
    let rival = defaults().any(|r| {
        r.InterfaceIndex != ours
            && r.InterfaceIndex != pinned
            && !is_network_card(r.InterfaceIndex)
            && route_cost(r).is_some_and(|cost| cost < pinned_cost)
            && pin_ignored(r.InterfaceIndex, ours)
    });
    unsafe { FreeMibTable(table.cast_const().cast()) };
    rival
}

/// How often the running tunnel looks for a rival.
const RIVAL_CHECK: Duration = Duration::from_secs(2);

/// The route the system would use for `ip` right now, and the source address
/// it would send from. Read-only.
fn best_route(ip: IpAddr) -> Option<(MIB_IPFORWARD_ROW2, Option<IpAddr>)> {
    let dest = match ip {
        IpAddr::V4(v4) => sockaddr_v4(v4),
        IpAddr::V6(v6) => sockaddr_v6(v6),
    };
    let mut route = MIB_IPFORWARD_ROW2::default();
    let mut source = SOCKADDR_INET::default();
    let rc = unsafe { GetBestRoute2(None, 0, None, &dest, 0, &mut route, &mut source) };
    (rc == ERROR_SUCCESS).then(|| (route, sockaddr_ip(&source)))
}

/// Where the bypass route of one proxy server goes, asked before the tunnel's
/// routes exist. `None` means the server needs none.
fn bypass_via(ip: IpAddr, adapter_luid: u64, default: PhysicalRoute) -> Option<PhysicalRoute> {
    let Some((route, source)) = best_route(ip) else {
        return Some(default);
    };
    if beats_split_routes(route.DestinationPrefix.PrefixLength) {
        return None;
    }
    if route.DestinationPrefix.PrefixLength == 0 {
        return Some(default);
    }
    // Another VPN's /1 routes: keep leaving that way.
    let if_index = resolve_route_index(&route, adapter_luid)?;
    Some(PhysicalRoute {
        luid: route.InterfaceLuid,
        if_index,
        next_hop: route.NextHop,
        source,
        mtu: default.mtu,
    })
}

/// Whether the system sends `ip` past the tunnel without any help: a directly
/// connected network, a static route or a VPN. Such a socket must not be
/// pinned to the default interface, which may not reach that network at all.
/// Host bypass routes installed by this process always return `false` so our
/// own proxy sockets keep `IP_UNICAST_IF` and source-IP binding protection.
pub(super) fn routed_around_tunnel(ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    if is_own_bypass_ip(ip) {
        return false;
    }
    let tunnel_v6 = TunConfig::default().ipv6_addr;
    best_route(ip).is_some_and(|(route, source)| {
        beats_split_routes(route.DestinationPrefix.PrefixLength)
            && source != Some(IpAddr::V4(active_tun_ipv4()))
            && source != Some(IpAddr::V6(tunnel_v6))
    })
}

fn physical_route_from_egress(family: ADDRESS_FAMILY, egress: PhysicalEgress) -> PhysicalRoute {
    let next_hop = if family == AF_INET6 {
        match egress.next_hop {
            Some(IpAddr::V6(v6)) => sockaddr_v6(v6),
            _ => sockaddr_v6(Ipv6Addr::UNSPECIFIED),
        }
    } else {
        match egress.next_hop {
            Some(IpAddr::V4(v4)) => sockaddr_v4(v4),
            _ => sockaddr_v4(Ipv4Addr::UNSPECIFIED),
        }
    };
    PhysicalRoute {
        luid: NET_LUID_LH { Value: egress.luid },
        if_index: egress.if_index,
        next_hop,
        source: egress.source,
        mtu: egress.mtu,
    }
}

fn discover_physical_default(
    family: ADDRESS_FAMILY,
    probe: IpAddr,
    adapter_luid: u64,
) -> Option<PhysicalRoute> {
    let ours_index = if adapter_luid == 0 {
        0
    } else {
        adapter_index(&NET_LUID_LH {
            Value: adapter_luid,
        })
        .unwrap_or(0)
    };
    if let Some(egress) = windows_egress::discover_live_default(family, ours_index, adapter_luid) {
        return Some(physical_route_from_egress(family, egress));
    }
    let (route, source) = best_route(probe)?;
    let if_index = resolve_route_index(&route, adapter_luid)?;
    Some(PhysicalRoute {
        luid: route.InterfaceLuid,
        if_index,
        next_hop: route.NextHop,
        source,
        mtu: windows_egress::query_interface_mtu(family, if_index),
    })
}

fn discover_physical_default_v4(adapter_luid: u64) -> Option<PhysicalRoute> {
    discover_physical_default(AF_INET, Ipv4Addr::new(8, 8, 8, 8).into(), adapter_luid)
}

fn discover_physical_default_v6(adapter_luid: u64) -> Option<PhysicalRoute> {
    let probe = Ipv6Addr::new(0x2001, 0x4860, 0x4860, 0, 0, 0, 0, 0x8888);
    discover_physical_default(AF_INET6, probe.into(), adapter_luid)
}

fn wait_monitor_stop(stop: &(Mutex<bool>, Condvar), timeout: Duration) -> bool {
    let mut stopped = stop.0.lock();
    if *stopped {
        return true;
    }
    let _ = stop.1.wait_for(&mut stopped, timeout);
    *stopped
}

fn take_flagged_notice(flag: &AtomicBool, notice: &Mutex<Option<String>>) -> Option<String> {
    if !flag.load(Ordering::Acquire) {
        return None;
    }
    let mut slot = notice.lock();
    let msg = slot.take();
    flag.store(false, Ordering::Release);
    msg
}

fn set_flagged_notice(flag: &AtomicBool, notice: &Mutex<Option<String>>, msg: String) {
    *notice.lock() = Some(msg);
    flag.store(true, Ordering::Release);
}

/// Real Windows Wintun Layer-3 TUN adapter with automatic route & session cleanup.
pub struct WintunDevice {
    name: String,
    mtu: usize,
    ipv6_enabled: bool,
    api: WintunApi,
    adapter: *mut c_void,
    session: *mut c_void,
    read_event: HANDLE,
    /// Dekker-gated auto-reset event set by relay/lookup threads to end waits early.
    wake: Arc<WakeEvent>,
    guard: OutboundGuard,
    routes: Arc<Mutex<Option<RouteGuard>>>,
    egress: Option<EgressRegistration>,
    egress_notice: Arc<Mutex<Option<String>>>,
    has_egress_notice: Arc<AtomicBool>,
    displaced_flag: Arc<AtomicBool>,
    monitor_stop: Arc<(Mutex<bool>, Condvar)>,
    monitor_thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

/// Auto-reset wake event paired with a Dekker gate to avoid `SetEvent` syscalls
/// while the packet thread is actively draining packets.
struct WakeEvent {
    handle: HANDLE,
    gate: WakeControl,
}

// SAFETY: event handles may be signaled and waited on from any thread.
unsafe impl Send for WakeEvent {}
unsafe impl Sync for WakeEvent {}

impl WakeEvent {
    fn new() -> Result<Self> {
        let handle = unsafe { CreateEventW(None, false, false, PCWSTR::null()) }
            .context("创建 TUN 唤醒事件失败")?;
        Ok(Self {
            handle,
            gate: WakeControl::default(),
        })
    }

    #[inline]
    fn signal(&self) {
        self.gate.signal(|| {
            let _ = unsafe { SetEvent(self.handle) };
        });
    }
}

impl Drop for WakeEvent {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.handle) };
    }
}

// SAFETY: Wintun ring session supports concurrent single-reader / single-writer; we coordinate cleanly.
unsafe impl Send for WintunDevice {}
unsafe impl Sync for WintunDevice {}

impl WintunDevice {
    pub fn open(cfg: &TunConfig) -> Result<Self> {
        let api = WintunApi::load()?;
        let wake = Arc::new(WakeEvent::new()?);

        let wname = wide(&cfg.name);
        let wtype = wide("ProxyFilterGUI");
        let adapter =
            unsafe { (api.create_adapter)(wname.as_ptr(), wtype.as_ptr(), &WINTUN_ADAPTER_GUID) };
        ensure!(
            !adapter.is_null(),
            "创建 Wintun 虚拟网卡失败（请确认已使用管理员权限运行）"
        );

        let mut luid = 0u64;
        unsafe { (api.get_adapter_luid)(adapter, &mut luid) };

        let (routes, guard, initial_v4, initial_v6) = match RouteGuard::configure(luid, cfg) {
            Ok(configured) => configured,
            Err(err) => {
                unsafe { (api.close_adapter)(adapter) };
                return Err(err);
            }
        };

        let mut session = unsafe { (api.start_session)(adapter, WINTUN_RING_CAPACITY) };
        if session.is_null() {
            session = unsafe { (api.start_session)(adapter, WINTUN_RING_FALLBACK_CAPACITY) };
        }
        if session.is_null() {
            drop(routes);
            unsafe { (api.close_adapter)(adapter) };
            anyhow::bail!("启动 Wintun 环形缓冲会话失败");
        }
        let index = adapter_index(&NET_LUID_LH { Value: luid }).unwrap_or(0);
        // Upstream sockets are pinned to the default adapter. If Windows sends
        // them back into our tunnel anyway, every relayed connection would
        // circle forever. Asked only now: the split routes do not count until
        // the session has connected the adapter.
        if let OutboundGuard::WindowsUnicastIf { v4, .. } = guard {
            if index != 0 && loops_back_once_up(v4, index) {
                unsafe { (api.end_session)(session) };
                drop(routes);
                unsafe { (api.close_adapter)(adapter) };
                return Err(proxyfilter_core::issue::Issue::TunRival.into());
            }
        }
        let egress = EgressRegistration::register(index, luid, initial_v4, initial_v6);
        let initial_key =
            EgressKey::from_egress(initial_v4, if cfg.ipv6_enabled { initial_v6 } else { None });
        let read_event = unsafe { (api.get_read_wait_event)(session) };
        let routes = Arc::new(Mutex::new(Some(routes)));
        let egress_notice = Arc::new(Mutex::new(None));
        let has_egress_notice = Arc::new(AtomicBool::new(false));
        let displaced_flag = Arc::new(AtomicBool::new(false));
        let monitor_stop = Arc::new((Mutex::new(false), Condvar::new()));

        let monitor_thread = if let OutboundGuard::WindowsUnicastIf { v4, .. } = guard {
            let m_routes = Arc::clone(&routes);
            let mut last_egress = initial_key;
            let m_notice = Arc::clone(&egress_notice);
            let m_has_notice = Arc::clone(&has_egress_notice);
            let m_displaced = Arc::clone(&displaced_flag);
            let m_stop = Arc::clone(&monitor_stop);
            let m_wake = Arc::clone(&wake);
            let ipv6_enabled = cfg.ipv6_enabled;
            std::thread::Builder::new()
                .name("tun-egress-monitor".into())
                .spawn(move || {
                    while !wait_monitor_stop(&m_stop, RIVAL_CHECK) {
                        let live = windows_egress::refresh_if_needed();
                        if let Some(snap) = live {
                            let v6_egress = if ipv6_enabled { snap.v6 } else { None };
                            let next_key = EgressKey::from_egress(snap.v4, v6_egress);
                            if last_egress != next_key {
                                let mut retarget_ok = true;
                                if last_egress.route_changed_from(next_key) {
                                    if let Some(guard) = m_routes.lock().as_mut() {
                                        retarget_ok =
                                            guard.retarget_bypass(Some(snap.v4), v6_egress);
                                    }
                                }
                                if retarget_ok {
                                    last_egress = next_key;
                                    let src = snap
                                        .v4
                                        .source
                                        .map_or_else(|| "none".to_owned(), |ip| ip.to_string());
                                    let gw = snap
                                        .v4
                                        .next_hop
                                        .map_or_else(|| "none".to_owned(), |ip| ip.to_string());
                                    set_flagged_notice(
                                        &m_has_notice,
                                        &m_notice,
                                        format!(
                                            "Windows TUN physical egress switched to ifIndex {} ({src}, gw {gw})",
                                            snap.v4.if_index
                                        ),
                                    );
                                }
                            }
                        }
                        let live_v4 = live.map_or(v4, |snap| snap.v4.if_index);
                        // Our pinned adapter may itself be a tunnel that was there first.
                        if (!is_network_card(live_v4) && pin_ignored(live_v4, index))
                            || rival_tunnel(index, live_v4)
                        {
                            m_displaced.store(true, Ordering::Release);
                            m_wake.signal();
                            break;
                        }
                    }
                })
                .ok()
        } else {
            None
        };

        Ok(Self {
            name: cfg.name.clone(),
            mtu: usize::from(cfg.mtu),
            ipv6_enabled: cfg.ipv6_enabled,
            api,
            adapter,
            session,
            read_event,
            wake,
            guard,
            routes,
            egress: Some(egress),
            egress_notice,
            has_egress_notice,
            displaced_flag,
            monitor_stop,
            monitor_thread: Mutex::new(monitor_thread),
        })
    }

    fn allocate_send_packet(&self, size: u32) -> Result<*mut u8> {
        let dst = unsafe { (self.api.allocate_send_packet)(self.session, size) };
        if !dst.is_null() {
            return Ok(dst);
        }
        if unsafe { GetLastError() } != ERROR_BUFFER_OVERFLOW {
            anyhow::bail!("Wintun 发送环形缓冲区分配失败");
        }
        let deadline = Instant::now() + TX_RING_RETRY_LIMIT;
        let mut retries = 0u32;
        loop {
            if retries < TX_RING_SPIN_RETRIES {
                std::hint::spin_loop();
                retries += 1;
            } else {
                std::thread::yield_now();
            }
            let dst = unsafe { (self.api.allocate_send_packet)(self.session, size) };
            if !dst.is_null() {
                return Ok(dst);
            }
            if unsafe { GetLastError() } != ERROR_BUFFER_OVERFLOW {
                anyhow::bail!("Wintun 发送环形缓冲区分配失败");
            }
            if Instant::now() >= deadline {
                anyhow::bail!("Wintun 发送环形缓冲区已满");
            }
        }
    }
}

impl Drop for WintunDevice {
    fn drop(&mut self) {
        // Stop the egress monitor before touching OS callbacks, session, or routes.
        {
            let (lock, cv) = &*self.monitor_stop;
            *lock.lock() = true;
            cv.notify_all();
        }
        if let Some(handle) = self.monitor_thread.lock().take() {
            let _ = handle.join();
        }
        // Cancel OS callbacks and clear the active egress before tearing down routes.
        drop(self.egress.take());
        if !self.session.is_null() {
            unsafe { (self.api.end_session)(self.session) };
            self.session = std::ptr::null_mut();
        }
        // Delete routes and addresses while the owning adapter still exists.
        let routes = self.routes.lock().take();
        drop(routes);
        if !self.adapter.is_null() {
            unsafe { (self.api.close_adapter)(self.adapter) };
            self.adapter = std::ptr::null_mut();
        }
    }
}

impl TunDevice for WintunDevice {
    #[inline]
    fn displaced(&self) -> bool {
        self.displaced_flag.load(Ordering::Acquire)
    }

    #[inline]
    fn take_egress_notice(&self) -> Option<String> {
        take_flagged_notice(&self.has_egress_notice, &self.egress_notice)
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn mtu(&self) -> usize {
        self.mtu
    }

    fn outbound_guard(&self) -> OutboundGuard {
        self.guard
    }

    fn sync_bypass_ips(&self, ips: &[IpAddr]) {
        // Refresh egress before locking `self.routes` to match `displaced()` lock ordering.
        let snap = windows_egress::refresh_if_needed();
        if let Some(routes) = self.routes.lock().as_mut() {
            routes.sync_bypass_ips(
                ips,
                self.ipv6_enabled,
                snap.map(|s| s.v4),
                snap.and_then(|s| s.v6),
            );
        }
    }

    fn try_recv(&self) -> Result<Option<Vec<u8>>> {
        let mut size = 0u32;
        let ptr = unsafe { (self.api.receive_packet)(self.session, &mut size) };
        if ptr.is_null() {
            return Ok(None);
        }
        let packet = unsafe { std::slice::from_raw_parts(ptr, size as usize) }.to_vec();
        unsafe { (self.api.release_receive_packet)(self.session, ptr) };
        Ok(Some(packet))
    }

    fn try_recv_with(&self, f: &mut dyn FnMut(&[u8])) -> Result<bool> {
        struct PacketGuard {
            release: WintunReleaseReceivePacketFn,
            session: *mut c_void,
            ptr: *const u8,
        }
        impl Drop for PacketGuard {
            fn drop(&mut self) {
                unsafe { (self.release)(self.session, self.ptr) };
            }
        }

        let mut size = 0u32;
        let ptr = unsafe { (self.api.receive_packet)(self.session, &mut size) };
        if ptr.is_null() {
            return Ok(false);
        }
        let _guard = PacketGuard {
            release: self.api.release_receive_packet,
            session: self.session,
            ptr,
        };
        let slice = unsafe { std::slice::from_raw_parts(ptr, size as usize) };
        f(slice);
        Ok(true)
    }

    fn wait_readable(&self, timeout: Duration) {
        if self.wake.gate.begin_sleep() {
            return;
        }
        let ms = timeout.as_millis().min(u32::MAX as u128) as u32;
        unsafe {
            let _ = WaitForMultipleObjects(&[self.read_event, self.wake.handle], false, ms);
        }
        self.wake.gate.end_sleep();
    }

    fn waker(&self) -> Waker {
        let wake = Arc::clone(&self.wake);
        Arc::new(move || wake.signal())
    }

    fn send(&self, packet: &[u8]) -> Result<()> {
        let len = u32::try_from(packet.len()).context("TUN 数据包过大")?;
        let dst = self.allocate_send_packet(len)?;
        unsafe {
            std::ptr::copy_nonoverlapping(packet.as_ptr(), dst, packet.len());
            (self.api.send_packet)(self.session, dst);
        }
        Ok(())
    }

    fn send_with(&self, len: usize, f: &mut dyn FnMut(&mut [u8])) -> Result<()> {
        let size = u32::try_from(len).context("TUN 数据包过大")?;
        let dst = self.allocate_send_packet(size)?;
        let slice = unsafe { std::slice::from_raw_parts_mut(dst, len) };
        f(slice);
        unsafe { (self.api.send_packet)(self.session, dst) };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        accept_physical_route, bypass_via, compute_bypass_diff, discover_physical_default_v4,
        resolve_route_index, routed_around_tunnel, set_own_bypass_ips,
    };
    use crate::tun::device::OutboundGuard;
    use crate::tun::windows_egress::discover_live_default;
    use parking_lot::Mutex;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
    use windows::Win32::NetworkManagement::IpHelper::MIB_IPFORWARD_ROW2;
    use windows::Win32::NetworkManagement::Ndis::NET_LUID_LH;
    use windows::Win32::Networking::WinSock::AF_INET;

    static OWN_BYPASS_TEST_LOCK: Mutex<()> = Mutex::new(());

    struct OwnBypassResetGuard;
    impl Drop for OwnBypassResetGuard {
        fn drop(&mut self) {
            set_own_bypass_ips(std::iter::empty());
        }
    }

    #[test]
    fn physical_route_predicate_rejects_loopback_self_luid_and_zero_index() {
        const ADAPTER_LUID: u64 = 0x1111_2222_3333_4444;
        const PHYS_LUID: u64 = 0x5555_6666_7777_8888;

        assert_eq!(
            accept_physical_route(true, PHYS_LUID, ADAPTER_LUID, 7),
            None
        );
        assert_eq!(accept_physical_route(false, 0, ADAPTER_LUID, 7), None);
        assert_eq!(
            accept_physical_route(false, ADAPTER_LUID, ADAPTER_LUID, 7),
            None
        );
        assert_eq!(
            accept_physical_route(false, PHYS_LUID, ADAPTER_LUID, 0),
            None
        );
        assert_eq!(
            accept_physical_route(false, PHYS_LUID, ADAPTER_LUID, 7),
            Some(7)
        );
    }

    /// Reads the host's route table only.
    #[test]
    fn a_server_on_a_connected_network_needs_no_bypass_route() {
        let _lock = OWN_BYPASS_TEST_LOCK.lock();
        let default = discover_physical_default_v4(0).expect("host has an IPv4 default route");
        // Query the physical `/0` default route directly so an active TUN `/1`
        // split route (whose next hop is `0.0.0.0`) does not mask the LAN gateway.
        let Some(live) = discover_live_default(AF_INET, 0, 0) else {
            return;
        };
        let mut locals = Vec::new();
        if let Some(gateway) = live.next_hop.filter(|ip| !ip.is_unspecified()) {
            locals.push(gateway);
        }
        if let Some(own) = live.source {
            locals.push(own);
        }
        assert!(
            !locals.is_empty(),
            "live physical route must expose a gateway or source"
        );
        for local in locals {
            assert!(bypass_via(local, 0, default).is_none(), "{local}");
            assert!(routed_around_tunnel(local), "{local}");
        }
        // A public server is only covered by the default route (or another active TUN's /1 split route).
        let public = Ipv4Addr::new(1, 1, 1, 1).into();
        let via = bypass_via(public, 0, default).expect("needs a bypass route");
        match super::best_route(public) {
            Some((route, _)) if route.DestinationPrefix.PrefixLength == 1 => {
                assert_eq!(via.if_index, route.InterfaceIndex);
            }
            _ => assert_eq!(via.if_index, default.if_index),
        }
        assert!(!routed_around_tunnel(public));
    }

    #[test]
    fn own_bypass_ips_override_routed_around_tunnel_and_keep_outbound_guard_active() {
        let _lock = OWN_BYPASS_TEST_LOCK.lock();
        let _reset = OwnBypassResetGuard;
        let Some(live) = discover_live_default(AF_INET, 0, 0) else {
            return;
        };
        let Some(probe) = live
            .next_hop
            .filter(|ip| !ip.is_unspecified())
            .or(live.source)
        else {
            return;
        };
        let expected_src = live.source.expect("physical source IP");
        assert!(routed_around_tunnel(probe));

        set_own_bypass_ips([probe]);
        assert!(!routed_around_tunnel(probe));
        if let IpAddr::V4(probe_v4) = probe {
            assert!(!routed_around_tunnel(IpAddr::V6(probe_v4.to_ipv6_mapped())));
        }

        let guard = OutboundGuard::WindowsUnicastIf {
            v4: live.if_index,
            v6: None,
        };
        let target = SocketAddr::new(probe, 1080);
        assert_eq!(guard.preferred_bind_ip(target), Some(expected_src));
        let tcp = tokio::net::TcpSocket::new_v4().unwrap();
        guard
            .protect(&tcp, target)
            .expect("own bypass IP must still receive IP_UNICAST_IF and source binding");
        assert_eq!(tcp.local_addr().unwrap().ip(), expected_src);

        drop(_reset);
        assert!(routed_around_tunnel(probe));
    }

    #[test]
    fn compute_bypass_diff_handles_add_remove_canonical_and_ipv6_gate() {
        let v4_a: IpAddr = "1.1.1.1".parse().unwrap();
        let v4_b: IpAddr = "8.8.8.8".parse().unwrap();
        let v4_b_mapped: IpAddr = "::ffff:8.8.8.8".parse().unwrap();
        let v6_pub: IpAddr = "2001:4860:4860::8888".parse().unwrap();
        let loopback: IpAddr = "127.0.0.1".parse().unwrap();
        let unspec: IpAddr = Ipv6Addr::UNSPECIFIED.into();

        let (add, remove) = compute_bypass_diff(
            &[v4_a, v4_b],
            &[v4_b_mapped, v6_pub, loopback, unspec],
            false,
        );
        assert!(add.is_empty());
        assert_eq!(remove, vec![v4_a]);

        let (add, remove) = compute_bypass_diff(&[v4_a], &[v4_a, v4_b, v6_pub, v6_pub], true);
        assert_eq!(add, vec![v4_b, v6_pub]);
        assert!(remove.is_empty());
    }

    #[test]
    fn resolve_route_index_rejects_invalid_rows_without_mutating_host() {
        const ADAPTER_LUID: u64 = 0xAAAA_BBBB_CCCC_DDDD;

        let mut row = MIB_IPFORWARD_ROW2 {
            InterfaceLuid: NET_LUID_LH { Value: 0x1234_5678 },
            InterfaceIndex: 12,
            Loopback: false,
            ..Default::default()
        };
        assert_eq!(resolve_route_index(&row, ADAPTER_LUID), Some(12));

        row.Loopback = true;
        assert_eq!(resolve_route_index(&row, ADAPTER_LUID), None);

        row.Loopback = false;
        row.InterfaceLuid = NET_LUID_LH {
            Value: ADAPTER_LUID,
        };
        assert_eq!(resolve_route_index(&row, ADAPTER_LUID), None);

        row.InterfaceLuid = NET_LUID_LH { Value: 0 };
        assert_eq!(resolve_route_index(&row, ADAPTER_LUID), None);

        row.InterfaceIndex = 0;
        assert_eq!(resolve_route_index(&row, ADAPTER_LUID), None);
    }

    #[test]
    fn existing_bypass_ips_stay_protected_without_deleting_foreign_routes() {
        let _lock = OWN_BYPASS_TEST_LOCK.lock();
        let _reset = OwnBypassResetGuard;
        let existing_ip: IpAddr = "198.51.100.42".parse().unwrap();
        let initially_routed_around = routed_around_tunnel(existing_ip);
        assert!(!super::is_own_bypass_ip(existing_ip));

        let guard = super::RouteGuard {
            split_rows: Vec::new(),
            bypass_rows: Vec::new(),
            existing_bypass_ips: vec![existing_ip.to_canonical()],
            addresses: Vec::new(),
        };
        guard.sync_own_bypass_ips();
        assert!(super::is_own_bypass_ip(existing_ip));
        assert!(!routed_around_tunnel(existing_ip));
        assert!(guard.bypass_rows.is_empty());

        drop(guard);
        assert!(!super::is_own_bypass_ip(existing_ip));
        if initially_routed_around {
            assert!(routed_around_tunnel(existing_ip));
        }
    }

    #[test]
    fn retarget_bypass_and_egress_key_detect_same_nic_gateway_change() {
        let base = super::PhysicalEgress {
            if_index: 12,
            luid: 0x1234,
            source: Some(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20))),
            next_hop: Some(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1))),
            mtu: Some(1500),
        };
        assert!(!super::should_retarget_bypass(
            12,
            0x1234,
            Some(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1))),
            base
        ));
        // Same Wi-Fi adapter (if_index & luid unchanged), new SSID gateway `next_hop`.
        let new_gw = super::PhysicalEgress {
            next_hop: Some(IpAddr::V4(Ipv4Addr::new(172, 20, 10, 1))),
            ..base
        };
        assert!(super::should_retarget_bypass(
            12,
            0x1234,
            Some(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1))),
            new_gw
        ));
        let k1 = super::EgressKey::from_egress(base, None);
        let k2 = super::EgressKey::from_egress(new_gw, None);
        assert!(k1.route_changed_from(k2));

        // Same if_index/luid/gateway with only source IP change does not retarget bypass.
        let new_src = super::PhysicalEgress {
            source: Some(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 99))),
            ..base
        };
        let k3 = super::EgressKey::from_egress(new_src, None);
        assert_ne!(k1, k3);
        assert!(!k1.route_changed_from(k3));
    }

    #[test]
    fn egress_monitor_stop_wakes_promptly_and_notice_flag_preserves_messages() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        use std::time::{Duration, Instant};

        let stop = Arc::new((parking_lot::Mutex::new(false), parking_lot::Condvar::new()));
        let stop_bg = Arc::clone(&stop);
        let started = Instant::now();
        let handle = std::thread::spawn(move || {
            let mut ticks = 0u32;
            while !super::wait_monitor_stop(&stop_bg, Duration::from_secs(10)) {
                ticks += 1;
            }
            ticks
        });
        std::thread::sleep(Duration::from_millis(20));
        {
            let (lock, cv) = &*stop;
            *lock.lock() = true;
            cv.notify_all();
        }
        assert_eq!(handle.join().unwrap(), 0);
        assert!(started.elapsed() < Duration::from_secs(2));

        let flag = AtomicBool::new(false);
        let notice = parking_lot::Mutex::new(None);
        assert_eq!(super::take_flagged_notice(&flag, &notice), None);
        super::set_flagged_notice(&flag, &notice, "switched".to_owned());
        assert!(flag.load(Ordering::Acquire));
        assert_eq!(
            super::take_flagged_notice(&flag, &notice).as_deref(),
            Some("switched")
        );
        assert!(!flag.load(Ordering::Acquire));
        assert_eq!(super::take_flagged_notice(&flag, &notice), None);
    }
}
