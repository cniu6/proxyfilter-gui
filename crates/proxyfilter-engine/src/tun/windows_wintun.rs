//! Dynamic `wintun.dll` loader and Windows IP Helper route/interface manager
//! supporting Windows 7 SP1+, 8.1, 10, and 11 (x64, ARM64, x86) with Secure Boot
//! and HVCI enabled.

use super::device::{OutboundGuard, TunConfig, TunDevice};
use crate::os_compat::{driver_arch_dir, locate_runtime_binary};
use anyhow::{ensure, Context, Result};
use std::ffi::{c_void, OsStr};
use std::net::{IpAddr, Ipv4Addr};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;
use windows::core::{GUID, PCSTR, PCWSTR};
use windows::Win32::Foundation::{
    FreeLibrary, ERROR_OBJECT_ALREADY_EXISTS, ERROR_SUCCESS, HANDLE, HMODULE,
};
use windows::Win32::NetworkManagement::IpHelper::{
    CreateIpForwardEntry2, CreateUnicastIpAddressEntry, DeleteIpForwardEntry2, GetBestRoute2,
    InitializeIpForwardEntry, InitializeUnicastIpAddressEntry, MIB_IPFORWARD_ROW2,
    MIB_UNICASTIPADDRESS_ROW,
};
use windows::Win32::NetworkManagement::Ndis::NET_LUID_LH;
use windows::Win32::Networking::WinSock::{
    AF_INET, IN_ADDR, IN_ADDR_0, SOCKADDR_IN, SOCKADDR_INET,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Threading::WaitForSingleObject;

const WINTUN_RING_CAPACITY: u32 = 0x0040_0000; // 4 MiB ring buffer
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
    module: HMODULE,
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

impl Drop for WintunApi {
    fn drop(&mut self) {
        if !self.module.is_invalid() {
            unsafe {
                let _ = FreeLibrary(self.module);
            }
        }
    }
}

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
    fn load(dll_path: &Path) -> Result<Self> {
        let wpath = wide(&dll_path.to_string_lossy());
        let module = unsafe { LoadLibraryW(PCWSTR(wpath.as_ptr())) }.with_context(|| {
            format!(
                "加载 {} 失败（请确认架构与本机 {} 匹配）",
                dll_path.display(),
                driver_arch_dir()
            )
        })?;
        unsafe {
            Ok(Self {
                module,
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

fn sockaddr_v4(ip: Ipv4Addr) -> SOCKADDR_INET {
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

struct RouteGuard {
    installed: Vec<MIB_IPFORWARD_ROW2>,
    /// Interface index of the physical default route found before the TUN
    /// routes went in; the stack pins its own sockets to it.
    physical_index: Option<u32>,
}

unsafe impl Send for RouteGuard {}
unsafe impl Sync for RouteGuard {}

impl RouteGuard {
    fn configure(adapter_luid: u64, cfg: &TunConfig) -> Result<Self> {
        let luid = NET_LUID_LH {
            Value: adapter_luid,
        };

        // 1. Discover the current physical default IPv4 route BEFORE installing TUN split routes.
        let physical_default = discover_physical_default_v4();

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

        let mut guard = Self {
            installed: Vec::new(),
            physical_index: physical_default.as_ref().map(|(_, _, index)| *index),
        };

        // 3. Pin upstream proxy IPs to the physical gateway (/32 bypass) to guarantee zero routing loop.
        if let Some((phys_luid, phys_nexthop, _)) = physical_default {
            for &ip in &cfg.bypass_ips {
                if let IpAddr::V4(v4) = ip {
                    if v4.is_loopback() || v4.is_unspecified() {
                        continue;
                    }
                    let mut row = MIB_IPFORWARD_ROW2::default();
                    unsafe { InitializeIpForwardEntry(&mut row) };
                    row.InterfaceLuid = phys_luid;
                    row.DestinationPrefix.Prefix = sockaddr_v4(v4);
                    row.DestinationPrefix.PrefixLength = 32;
                    row.NextHop = phys_nexthop;
                    row.Metric = 1;
                    let rc = unsafe { CreateIpForwardEntry2(&row) };
                    if rc == ERROR_SUCCESS {
                        guard.installed.push(row);
                    }
                }
            }
        }

        // 4. Install split-default routes (0.0.0.0/1 + 128.0.0.0/1) so original 0.0.0.0/0 is untouched.
        for base in [Ipv4Addr::new(0, 0, 0, 0), Ipv4Addr::new(128, 0, 0, 0)] {
            let mut row = MIB_IPFORWARD_ROW2::default();
            unsafe { InitializeIpForwardEntry(&mut row) };
            row.InterfaceLuid = luid;
            row.DestinationPrefix.Prefix = sockaddr_v4(base);
            row.DestinationPrefix.PrefixLength = 1;
            row.NextHop = sockaddr_v4(Ipv4Addr::UNSPECIFIED);
            row.Metric = 5;
            let rc = unsafe { CreateIpForwardEntry2(&row) };
            if rc == ERROR_SUCCESS {
                guard.installed.push(row);
            } else if rc != ERROR_OBJECT_ALREADY_EXISTS {
                return Err(anyhow::anyhow!(
                    "安装 TUN 分裂默认路由 {base}/1 失败 (code {})",
                    rc.0
                ));
            }
        }

        Ok(guard)
    }
}

impl Drop for RouteGuard {
    fn drop(&mut self) {
        for row in self.installed.drain(..).rev() {
            unsafe {
                let _ = DeleteIpForwardEntry2(&row);
            }
        }
    }
}

fn discover_physical_default_v4() -> Option<(NET_LUID_LH, SOCKADDR_INET, u32)> {
    let dest = sockaddr_v4(Ipv4Addr::new(8, 8, 8, 8));
    let mut best_route = MIB_IPFORWARD_ROW2::default();
    let mut best_src = SOCKADDR_INET::default();
    let rc = unsafe { GetBestRoute2(None, 0, None, &dest, 0, &mut best_route, &mut best_src) };
    (rc == ERROR_SUCCESS).then_some((
        best_route.InterfaceLuid,
        best_route.NextHop,
        best_route.InterfaceIndex,
    ))
}

/// Real Windows Wintun Layer-3 TUN adapter with automatic route & session cleanup.
pub struct WintunDevice {
    name: String,
    mtu: usize,
    api: WintunApi,
    adapter: *mut c_void,
    session: *mut c_void,
    read_event: HANDLE,
    _routes: RouteGuard,
}

// SAFETY: Wintun ring session supports concurrent single-reader / single-writer; we coordinate cleanly.
unsafe impl Send for WintunDevice {}
unsafe impl Sync for WintunDevice {}

impl WintunDevice {
    pub fn open(cfg: &TunConfig) -> Result<Self> {
        let dll = locate_runtime_binary("wintun.dll", None).with_context(|| {
            format!(
                "未找到微软签名驱动 wintun.dll，请将其放置到程序目录或 drivers/{}/wintun.dll",
                driver_arch_dir()
            )
        })?;
        let api = WintunApi::load(&dll)?;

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

        let routes = match RouteGuard::configure(luid, cfg) {
            Ok(r) => r,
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
        let read_event = unsafe { (api.get_read_wait_event)(session) };

        Ok(Self {
            name: cfg.name.clone(),
            mtu: usize::from(cfg.mtu),
            api,
            adapter,
            session,
            read_event,
            _routes: routes,
        })
    }
}

impl Drop for WintunDevice {
    fn drop(&mut self) {
        if !self.session.is_null() {
            unsafe { (self.api.end_session)(self.session) };
            self.session = std::ptr::null_mut();
        }
        if !self.adapter.is_null() {
            unsafe { (self.api.close_adapter)(self.adapter) };
            self.adapter = std::ptr::null_mut();
        }
    }
}

impl TunDevice for WintunDevice {
    fn name(&self) -> &str {
        &self.name
    }

    fn mtu(&self) -> usize {
        self.mtu
    }

    fn outbound_guard(&self) -> OutboundGuard {
        // Without a pinned interface, direct flows from the stack would follow
        // the 0/1 and 128/1 routes straight back into this adapter.
        self._routes
            .physical_index
            .map_or(OutboundGuard::None, OutboundGuard::BoundInterface)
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

    fn wait_readable(&self, timeout: Duration) {
        let ms = timeout.as_millis().min(u32::MAX as u128) as u32;
        unsafe {
            let _ = WaitForSingleObject(self.read_event, ms);
        }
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
}
