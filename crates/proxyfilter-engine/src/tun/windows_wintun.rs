//! Dynamic `wintun.dll` loader and Windows IP Helper route/interface manager
//! supporting Windows 7 SP1+, 8.1, 10, and 11 (x64, ARM64, x86) with Secure Boot
//! and HVCI enabled.

use super::device::{
    active_tun_ipv4, beats_split_routes, OutboundGuard, TunConfig, TunDevice, WakeControl, Waker,
};
use super::windows_egress::{self, EgressRegistration, EgressSnapshot, PhysicalEgress};
use crate::embedded_drivers::DriverLibrary;
use anyhow::{ensure, Context, Result};
use parking_lot::Mutex;
use std::ffi::{c_void, OsStr};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::windows::ffi::OsStrExt;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::{GUID, PCSTR, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_NOT_FOUND, ERROR_OBJECT_ALREADY_EXISTS, ERROR_SUCCESS, HANDLE, HMODULE,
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

const WINTUN_RING_CAPACITY: u32 = 0x0080_0000; // 8 MiB ring buffer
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
}

impl PhysicalRoute {
    fn egress(self) -> PhysicalEgress {
        PhysicalEgress {
            if_index: self.if_index,
            luid: unsafe { self.luid.Value },
            source: self.source,
            next_hop: sockaddr_ip(&self.next_hop).filter(|ip| !ip.is_unspecified()),
        }
    }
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

/// Next hop a bypass route to `ip` takes through `egress`.
fn bypass_next_hop(ip: IpAddr, egress: PhysicalEgress) -> IpAddr {
    match (ip, egress.next_hop) {
        (IpAddr::V4(_), Some(hop @ IpAddr::V4(_))) | (IpAddr::V6(_), Some(hop @ IpAddr::V6(_))) => {
            hop
        }
        (IpAddr::V4(_), _) => Ipv4Addr::UNSPECIFIED.into(),
        (IpAddr::V6(_), _) => Ipv6Addr::UNSPECIFIED.into(),
    }
}

/// Whether a bypass row already leaves the way `egress` does. A card that joins
/// another network keeps its LUID but gets a new gateway.
fn bypass_is_current(row: &MIB_IPFORWARD_ROW2, ip: IpAddr, egress: PhysicalEgress) -> bool {
    // SAFETY: every member of the LUID union is the same 64 bits.
    let luid = unsafe { row.InterfaceLuid.Value };
    luid == egress.luid && sockaddr_ip(&row.NextHop) == Some(bypass_next_hop(ip, egress))
}

struct RouteGuard {
    split_rows: Vec<MIB_IPFORWARD_ROW2>,
    bypass_rows: Vec<(IpAddr, MIB_IPFORWARD_ROW2)>,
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
                        guard.record_bypass();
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
                        guard.record_bypass();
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

    fn retarget_bypass(&mut self, new_v4: Option<PhysicalEgress>, new_v6: Option<PhysicalEgress>) {
        if self.bypass_rows.is_empty() {
            return;
        }
        let mut next = Vec::with_capacity(self.bypass_rows.len());
        let mut changed = false;
        for (ip, old_row) in std::mem::take(&mut self.bypass_rows) {
            let target = match ip {
                IpAddr::V4(_) => new_v4,
                IpAddr::V6(_) => new_v6,
            };
            let Some(egress) = target else {
                next.push((ip, old_row));
                continue;
            };
            if bypass_is_current(&old_row, ip, egress) {
                next.push((ip, old_row));
                continue;
            }
            let mut new_row = MIB_IPFORWARD_ROW2::default();
            unsafe { InitializeIpForwardEntry(&mut new_row) };
            new_row.InterfaceLuid = NET_LUID_LH { Value: egress.luid };
            match ip {
                IpAddr::V4(v4) => {
                    new_row.DestinationPrefix.Prefix = sockaddr_v4(v4);
                    new_row.DestinationPrefix.PrefixLength = 32;
                }
                IpAddr::V6(v6) => {
                    new_row.DestinationPrefix.Prefix = sockaddr_v6(v6);
                    new_row.DestinationPrefix.PrefixLength = 128;
                }
            }
            new_row.NextHop = match bypass_next_hop(ip, egress) {
                IpAddr::V4(hop) => sockaddr_v4(hop),
                IpAddr::V6(hop) => sockaddr_v6(hop),
            };
            new_row.Metric = 1;
            let rc = unsafe { CreateIpForwardEntry2(&new_row) };
            if rc == ERROR_SUCCESS {
                next.push((ip, new_row));
                changed = true;
                let del_rc = unsafe { DeleteIpForwardEntry2(&old_row) };
                if del_rc != ERROR_SUCCESS && del_rc != ERROR_NOT_FOUND {
                    tracing::warn!(
                        code = del_rc.0,
                        "old bypass route cleanup failed; keeping record"
                    );
                    next.push((ip, old_row));
                }
            } else {
                tracing::warn!(
                    code = rc.0,
                    "bypass route retarget failed; keeping previous route"
                );
                next.push((ip, old_row));
            }
        }
        self.bypass_rows = next;
        if changed {
            self.record_bypass();
        }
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
    // Another VPN's /1 routes, or the default route: keep leaving that way.
    let if_index = resolve_route_index(&route, adapter_luid)?;
    Some(PhysicalRoute {
        luid: route.InterfaceLuid,
        if_index,
        next_hop: route.NextHop,
        source,
    })
}

/// Whether the system sends `ip` past the tunnel without any help: a directly
/// connected network, a static route or a VPN. Such a socket must not be
/// pinned to the default interface, which may not reach that network at all.
pub(super) fn routed_around_tunnel(ip: IpAddr) -> bool {
    let tunnel_v6 = TunConfig::default().ipv6_addr;
    best_route(ip).is_some_and(|(route, source)| {
        beats_split_routes(route.DestinationPrefix.PrefixLength)
            && source != Some(IpAddr::V4(active_tun_ipv4()))
            && source != Some(IpAddr::V6(tunnel_v6))
    })
}

fn discover_physical_default(probe: IpAddr, adapter_luid: u64) -> Option<PhysicalRoute> {
    let (route, source) = best_route(probe)?;
    let if_index = resolve_route_index(&route, adapter_luid)?;
    Some(PhysicalRoute {
        luid: route.InterfaceLuid,
        if_index,
        next_hop: route.NextHop,
        source,
    })
}

fn discover_physical_default_v4(adapter_luid: u64) -> Option<PhysicalRoute> {
    discover_physical_default(Ipv4Addr::new(8, 8, 8, 8).into(), adapter_luid)
}

fn discover_physical_default_v6(adapter_luid: u64) -> Option<PhysicalRoute> {
    let probe = Ipv6Addr::new(0x2001, 0x4860, 0x4860, 0, 0, 0, 0, 0x8888);
    discover_physical_default(probe.into(), adapter_luid)
}

/// Real Windows Wintun Layer-3 TUN adapter with automatic route & session cleanup.
pub struct WintunDevice {
    name: String,
    mtu: usize,
    api: WintunApi,
    adapter: *mut c_void,
    session: *mut c_void,
    read_event: HANDLE,
    /// Dekker-gated auto-reset event set by relay/lookup threads to end waits early.
    wake: Arc<WakeEvent>,
    guard: OutboundGuard,
    routes: Mutex<Option<RouteGuard>>,
    egress: Option<EgressRegistration>,
    last_egress: Mutex<EgressSnapshot>,
    egress_notice: Mutex<Option<String>>,
    /// This adapter's interface index, and when a rival was last looked for.
    index: u32,
    looked: Mutex<Instant>,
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

        let session = unsafe { (api.start_session)(adapter, WINTUN_RING_CAPACITY) };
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
        let last_egress = EgressSnapshot {
            v4: initial_v4,
            v6: initial_v6,
        };
        let read_event = unsafe { (api.get_read_wait_event)(session) };

        Ok(Self {
            index,
            looked: Mutex::new(Instant::now()),
            name: cfg.name.clone(),
            mtu: usize::from(cfg.mtu),
            api,
            adapter,
            session,
            read_event,
            wake,
            guard,
            routes: Mutex::new(Some(routes)),
            egress: Some(egress),
            last_egress: Mutex::new(last_egress),
            egress_notice: Mutex::new(None),
        })
    }
}

impl Drop for WintunDevice {
    fn drop(&mut self) {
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
    fn displaced(&self) -> bool {
        let OutboundGuard::WindowsUnicastIf { v4, .. } = self.guard else {
            return false;
        };
        let mut looked = self.looked.lock();
        if looked.elapsed() < RIVAL_CHECK {
            return false;
        }
        *looked = Instant::now();
        drop(looked);

        let live = windows_egress::refresh_if_needed();
        if let Some(snap) = live {
            let changed = {
                let mut last = self.last_egress.lock();
                std::mem::replace(&mut *last, snap) != snap
            };
            if changed {
                // Rows that already match are left alone.
                if let Some(routes) = self.routes.lock().as_mut() {
                    routes.retarget_bypass(Some(snap.v4), snap.v6);
                }
                let src = snap
                    .v4
                    .source
                    .map_or_else(|| "none".to_owned(), |ip| ip.to_string());
                *self.egress_notice.lock() = Some(format!(
                    "Windows TUN physical egress switched to ifIndex {} ({src})",
                    snap.v4.if_index
                ));
            }
        }
        let live_v4 = live.map_or(v4, |snap| snap.v4.if_index);
        // Our pinned adapter may itself be a tunnel that was there first.
        (!is_network_card(live_v4) && pin_ignored(live_v4, self.index))
            || rival_tunnel(self.index, live_v4)
    }

    fn take_egress_notice(&self) -> Option<String> {
        self.egress_notice.lock().take()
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
        let mut size = 0u32;
        let ptr = unsafe { (self.api.receive_packet)(self.session, &mut size) };
        if ptr.is_null() {
            return Ok(false);
        }
        let slice = unsafe { std::slice::from_raw_parts(ptr, size as usize) };
        f(slice);
        unsafe { (self.api.release_receive_packet)(self.session, ptr) };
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
        let dst = unsafe { (self.api.allocate_send_packet)(self.session, len) };
        ensure!(!dst.is_null(), "Wintun 发送环形缓冲区已满");
        unsafe {
            std::ptr::copy_nonoverlapping(packet.as_ptr(), dst, packet.len());
            (self.api.send_packet)(self.session, dst);
        }
        Ok(())
    }

    fn send_with(&self, len: usize, f: &mut dyn FnMut(&mut [u8])) -> Result<()> {
        let size = u32::try_from(len).context("TUN 数据包过大")?;
        let dst = unsafe { (self.api.allocate_send_packet)(self.session, size) };
        ensure!(!dst.is_null(), "Wintun 发送环形缓冲区已满");
        let slice = unsafe { std::slice::from_raw_parts_mut(dst, len) };
        f(slice);
        unsafe { (self.api.send_packet)(self.session, dst) };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        accept_physical_route, best_route, bypass_is_current, bypass_via,
        discover_physical_default_v4, resolve_route_index, routed_around_tunnel, sockaddr_ip,
        sockaddr_v4, PhysicalEgress,
    };
    use std::net::{IpAddr, Ipv4Addr};
    use windows::Win32::NetworkManagement::IpHelper::MIB_IPFORWARD_ROW2;
    use windows::Win32::NetworkManagement::Ndis::NET_LUID_LH;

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
        let default = discover_physical_default_v4(0).expect("host has an IPv4 default route");
        // The gateway is a neighbor on a connected network, like a proxy on
        // the LAN. This machine's own address is one too.
        let gateway = sockaddr_ip(&default.next_hop).expect("an IPv4 gateway");
        let (_, source) = best_route(Ipv4Addr::new(8, 8, 8, 8).into()).unwrap();
        let own = source.expect("a source address");
        for local in [gateway, own] {
            assert!(bypass_via(local, 0, default).is_none(), "{local}");
            assert!(routed_around_tunnel(local), "{local}");
        }
        // A public server is only covered by the default route.
        let public = Ipv4Addr::new(1, 1, 1, 1).into();
        let via = bypass_via(public, 0, default).expect("needs a bypass route");
        assert_eq!(via.if_index, default.if_index);
        assert!(!routed_around_tunnel(public));
    }

    #[test]
    fn a_bypass_route_follows_a_new_gateway_on_the_same_card() {
        let server = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7));
        let old_gateway = Ipv4Addr::new(192, 0, 2, 1);
        let mut row = MIB_IPFORWARD_ROW2 {
            InterfaceLuid: NET_LUID_LH { Value: 7 },
            ..Default::default()
        };
        row.NextHop = sockaddr_v4(old_gateway);
        let egress = PhysicalEgress {
            if_index: 3,
            luid: 7,
            source: None,
            next_hop: Some(IpAddr::V4(old_gateway)),
        };
        assert!(bypass_is_current(&row, server, egress));

        let roamed = PhysicalEgress {
            next_hop: Some(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 1))),
            ..egress
        };
        assert!(!bypass_is_current(&row, server, roamed));
        assert!(!bypass_is_current(
            &row,
            server,
            PhysicalEgress { luid: 8, ..egress }
        ));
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
}
