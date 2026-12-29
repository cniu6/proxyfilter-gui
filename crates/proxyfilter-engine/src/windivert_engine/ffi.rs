//! Dynamic `WinDivert.dll` 2.2 FFI loader with exact 64-byte `WINDIVERT_ADDRESS`
//! ABI layout, sibling `.sys` verification, and Win32 error code translation.

use super::io::{Outbox, PacketAddr, PacketIo, PacketStop};
use crate::embedded_drivers::DriverLibrary;
use anyhow::{Context, Result};
use proxyfilter_core::EngineMode;
use std::ffi::{c_char, c_void, CString};
use std::sync::Arc;
use windows::core::PCSTR;
use windows::Win32::Foundation::{GetLastError, HANDLE, HMODULE, INVALID_HANDLE_VALUE};
use windows::Win32::System::LibraryLoader::GetProcAddress;

pub const WINDIVERT_LAYER_NETWORK: u32 = 0;
pub const WINDIVERT_SHUTDOWN_BOTH: u32 = 3;
/// Most packets one `WinDivertRecvEx` call can return.
pub const WINDIVERT_BATCH_MAX: usize = 255;
pub const WINDIVERT_PARAM_QUEUE_LENGTH: u32 = 0;
pub const WINDIVERT_PARAM_QUEUE_TIME: u32 = 1;
pub const WINDIVERT_PARAM_QUEUE_SIZE: u32 = 2;

/// Exact WinDivert 2.2 `WINDIVERT_ADDRESS` structure (80 bytes): the trailing
/// union is `UINT8 Reserved3[64]`. The driver writes and reads all of it, and
/// steps through a batch of addresses at this stride.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct WinDivertAddress {
    pub timestamp: i64,
    /// Bitfield layout in WinDivert 2.2 (little-endian):
    /// bits 0..8: Layer, 8..16: Event, 16: Sniffed, 17: Outbound,
    /// 18: Loopback, 19: Impostor, 20: IPv6, 21: IPChecksum, 22: TCPChecksum, 23: UDPChecksum.
    pub flags: u32,
    pub reserved2: u32,
    pub data: [u8; 64],
}

const _: () = assert!(std::mem::size_of::<WinDivertAddress>() == 80);

impl Default for WinDivertAddress {
    fn default() -> Self {
        Self {
            timestamp: 0,
            flags: 0,
            reserved2: 0,
            data: [0; 64],
        }
    }
}

impl WinDivertAddress {
    pub fn set_outbound(&mut self, outbound: bool) {
        if outbound {
            self.flags |= 1 << 17;
        } else {
            self.flags &= !(1 << 17);
        }
    }

    pub fn set_impostor(&mut self, impostor: bool) {
        if impostor {
            self.flags |= 1 << 19;
        } else {
            self.flags &= !(1 << 19);
        }
    }

    pub fn mark_checksums_valid(&mut self) {
        self.flags |= (1 << 21) | (1 << 22) | (1 << 23);
    }

    pub fn checksums_valid(&self, proto: u8, is_ipv6: bool) -> bool {
        let ip_ok = is_ipv6 || (self.flags & (1 << 21)) != 0;
        let l4_ok = match proto {
            6 => (self.flags & (1 << 22)) != 0,
            17 => (self.flags & (1 << 23)) != 0,
            _ => false,
        };
        ip_ok && l4_ok
    }
}

type WinDivertOpenFn =
    unsafe extern "C" fn(filter: *const c_char, layer: u32, priority: i16, flags: u64) -> HANDLE;
type WinDivertRecvFn = unsafe extern "C" fn(
    handle: HANDLE,
    packet: *mut c_void,
    packet_len: u32,
    recv_len: *mut u32,
    addr: *mut WinDivertAddress,
) -> i32;
type WinDivertSendFn = unsafe extern "C" fn(
    handle: HANDLE,
    packet: *const c_void,
    packet_len: u32,
    send_len: *mut u32,
    addr: *const WinDivertAddress,
) -> i32;
type WinDivertRecvExFn = unsafe extern "C" fn(
    handle: HANDLE,
    packet: *mut c_void,
    packet_len: u32,
    recv_len: *mut u32,
    flags: u64,
    addr: *mut WinDivertAddress,
    addr_len: *mut u32,
    overlapped: *mut c_void,
) -> i32;
type WinDivertSendExFn = unsafe extern "C" fn(
    handle: HANDLE,
    packet: *const c_void,
    packet_len: u32,
    send_len: *mut u32,
    flags: u64,
    addr: *const WinDivertAddress,
    addr_len: u32,
    overlapped: *mut c_void,
) -> i32;
type WinDivertShutdownFn = unsafe extern "C" fn(handle: HANDLE, how: u32) -> i32;
type WinDivertCloseFn = unsafe extern "C" fn(handle: HANDLE) -> i32;
type WinDivertSetParamFn = unsafe extern "C" fn(handle: HANDLE, param: u32, value: u64) -> i32;
type WinDivertHelperCalcChecksumsFn = unsafe extern "C" fn(
    packet: *mut c_void,
    packet_len: u32,
    addr: *mut WinDivertAddress,
    flags: u64,
) -> i32;

struct WinDivertApi {
    _library: Arc<DriverLibrary>,
    open: WinDivertOpenFn,
    recv: WinDivertRecvFn,
    send: WinDivertSendFn,
    recv_ex: WinDivertRecvExFn,
    send_ex: WinDivertSendExFn,
    shutdown: WinDivertShutdownFn,
    close: WinDivertCloseFn,
    set_param: WinDivertSetParamFn,
    calc_checksums: WinDivertHelperCalcChecksumsFn,
}

unsafe impl Send for WinDivertApi {}
unsafe impl Sync for WinDivertApi {}

unsafe fn load_sym<T>(module: HMODULE, name: &[u8]) -> Result<T> {
    let ptr = GetProcAddress(module, PCSTR(name.as_ptr())).with_context(|| {
        format!(
            "WinDivert.dll 缺少导出符号 {}",
            String::from_utf8_lossy(name).trim_end_matches('\0')
        )
    })?;
    Ok(std::mem::transmute_copy(&ptr))
}

impl WinDivertApi {
    fn load() -> Result<Self> {
        let library = DriverLibrary::load("WinDivert.dll")?;
        let module = library.module;
        unsafe {
            Ok(Self {
                _library: library,
                open: load_sym(module, b"WinDivertOpen\0")?,
                recv: load_sym(module, b"WinDivertRecv\0")?,
                send: load_sym(module, b"WinDivertSend\0")?,
                recv_ex: load_sym(module, b"WinDivertRecvEx\0")?,
                send_ex: load_sym(module, b"WinDivertSendEx\0")?,
                shutdown: load_sym(module, b"WinDivertShutdown\0")?,
                close: load_sym(module, b"WinDivertClose\0")?,
                set_param: load_sym(module, b"WinDivertSetParam\0")?,
                calc_checksums: load_sym(module, b"WinDivertHelperCalcChecksums\0")?,
            })
        }
    }
}

/// Map raw Win32 `WinDivertOpen` error codes into concrete Chinese operator explanations.
pub fn describe_open_error(code: u32) -> String {
    match code {
        2 => "找不到内核驱动文件 WinDivert64.sys / WinDivert32.sys，请确认其与 WinDivert.dll 位于同一目录".into(),
        5 => "拒绝访问 (ERROR_ACCESS_DENIED)：需要以管理员权限运行才能打开 WinDivert 驱动".into(),
        577 => "驱动签名校验被拒 (ERROR_INVALID_IMAGE_HASH)：可能受 Secure Boot / 驱动签名强制或 Windows 11 24H2 HVCI 策略拦截，建议改用 L5 TUN (wintun.dll)".into(),
        1058 => "WinDivert 内核服务已被系统禁用 (ERROR_SERVICE_DISABLED)".into(),
        1275 => "驱动加载被内核安全策略阻止 (ERROR_DRIVER_BLOCKED / HVCI 内存完整性)，建议改用 L5 TUN 或 L7 WFP 无驱动防火墙".into(),
        other => format!("WinDivertOpen 失败 (Win32 error {other})"),
    }
}

/// Live WinDivert 2.2 capture handle with safe `shutdown()` wake-up and RAII `WinDivertClose`.
pub struct WinDivertHandle {
    api: WinDivertApi,
    handle: HANDLE,
}

unsafe impl Send for WinDivertHandle {}
unsafe impl Sync for WinDivertHandle {}

impl WinDivertHandle {
    pub fn open(filter: &str, priority: i16) -> Result<Self> {
        let api = WinDivertApi::load()?;

        let c_filter = CString::new(filter).context("WinDivert 过滤表达式包含非法空字节")?;
        let handle = unsafe { (api.open)(c_filter.as_ptr(), WINDIVERT_LAYER_NETWORK, priority, 0) };
        if handle == INVALID_HANDLE_VALUE || handle.is_invalid() {
            let err = unsafe { GetLastError().0 };
            // Typed, so the page can say why and offer what can be done.
            if let Some(refused) = crate::driver_policy::DriverRefused::from_code(err) {
                return Err(anyhow::Error::new(refused).context(describe_open_error(err)));
            }
            return Err(
                anyhow::Error::new(crate::driver_policy::DriverOpenError::new(err))
                    .context(describe_open_error(err)),
            );
        }

        // Tune capture ring queue to avoid packet drops under burst load.
        unsafe {
            let _ = (api.set_param)(handle, WINDIVERT_PARAM_QUEUE_LENGTH, 16_384);
            let _ = (api.set_param)(handle, WINDIVERT_PARAM_QUEUE_TIME, 2000);
            let _ = (api.set_param)(handle, WINDIVERT_PARAM_QUEUE_SIZE, 32 * 1024 * 1024);
        }

        Ok(Self { api, handle })
    }

    pub fn recv(&self, buf: &mut [u8], addr: &mut WinDivertAddress) -> Result<usize> {
        let mut recv_len = 0u32;
        let ok = unsafe {
            (self.api.recv)(
                self.handle,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut recv_len,
                addr,
            )
        };
        if ok == 0 {
            let code = unsafe { GetLastError().0 };
            return Err(std::io::Error::from_raw_os_error(code as i32).into());
        }
        Ok(recv_len as usize)
    }

    pub fn send(&self, packet: &mut [u8], addr: &mut WinDivertAddress, recalc: bool) -> Result<()> {
        if recalc {
            unsafe {
                let _ = (self.api.calc_checksums)(
                    packet.as_mut_ptr().cast(),
                    packet.len() as u32,
                    addr,
                    0,
                );
            }
        }
        let mut sent = 0u32;
        let ok = unsafe {
            (self.api.send)(
                self.handle,
                packet.as_ptr().cast(),
                packet.len() as u32,
                &mut sent,
                addr,
            )
        };
        if ok == 0 {
            let code = unsafe { GetLastError().0 };
            return Err(std::io::Error::from_raw_os_error(code as i32).into());
        }
        Ok(())
    }

    pub fn shutdown(&self) {
        if !self.handle.is_invalid() && self.handle != INVALID_HANDLE_VALUE {
            unsafe {
                let _ = (self.api.shutdown)(self.handle, WINDIVERT_SHUTDOWN_BOTH);
            }
        }
    }
}

impl Drop for WinDivertHandle {
    fn drop(&mut self) {
        if !self.handle.is_invalid() && self.handle != INVALID_HANDLE_VALUE {
            unsafe {
                let _ = (self.api.shutdown)(self.handle, WINDIVERT_SHUTDOWN_BOTH);
                let _ = (self.api.close)(self.handle);
            }
            self.handle = INVALID_HANDLE_VALUE;
        }
    }
}

impl PacketAddr for WinDivertAddress {
    fn set_outbound(&mut self, outbound: bool) {
        WinDivertAddress::set_outbound(self, outbound);
    }

    fn set_impostor(&mut self, impostor: bool) {
        WinDivertAddress::set_impostor(self, impostor);
    }

    fn mark_checksums_valid(&mut self) {
        WinDivertAddress::mark_checksums_valid(self);
    }

    fn checksums_valid(&self, proto: u8, is_ipv6: bool) -> bool {
        WinDivertAddress::checksums_valid(self, proto, is_ipv6)
    }
}

impl PacketStop for WinDivertHandle {
    fn shutdown(&self) {
        WinDivertHandle::shutdown(self);
    }
}

impl PacketIo for WinDivertHandle {
    type Addr = WinDivertAddress;
    const MODE: EngineMode = EngineMode::WinDivert;
    const REFLECTS: bool = false;
    const NAME: &'static str = "windivert";

    fn recv(&self, buf: &mut [u8], addr: &mut WinDivertAddress) -> Result<usize> {
        WinDivertHandle::recv(self, buf, addr)
    }

    fn send(&self, packet: &mut [u8], addr: &mut WinDivertAddress, recalc: bool) -> Result<()> {
        WinDivertHandle::send(self, packet, addr, recalc)
    }

    /// Take whatever is already queued, up to 255 packets, in one call.
    fn recv_batch(&self, buf: &mut [u8], addrs: &mut Vec<WinDivertAddress>) -> Result<usize> {
        let max = if std::env::var_os("PF_BENCH_WD_SINGLE").is_some()
            || std::env::var_os("PF_WD_ALL").is_some()
        {
            1
        } else {
            WINDIVERT_BATCH_MAX
        };
        addrs.clear();
        addrs.resize(max, WinDivertAddress::default());
        let size = std::mem::size_of::<WinDivertAddress>();
        let mut recv_len = 0u32;
        let mut addr_len = (max * size) as u32;
        // SAFETY: both buffers match the passed lengths and the call is synchronous.
        let ok = unsafe {
            (self.api.recv_ex)(
                self.handle,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut recv_len,
                0,
                addrs.as_mut_ptr(),
                &mut addr_len,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            let code = unsafe { GetLastError().0 };
            addrs.clear();
            return Err(std::io::Error::from_raw_os_error(code as i32).into());
        }
        addrs.truncate(addr_len as usize / size);
        Ok(recv_len as usize)
    }

    /// Every rewritten packet already updated its checksums in Rust (RFC 1624 or
    /// fast 64-bit RFC 1071); untouched packets retain their original flags.
    fn flush(&self, out: &mut Outbox<WinDivertAddress>) {
        if out.parts.is_empty() {
            return;
        }
        if out.parts.iter().any(|part| part.1) || !self.send_batch_inplace(&out.bytes, &out.addrs) {
            // Fall back to one packet at a time so one rejected packet costs only itself.
            let mut at = 0;
            for (&(len, recalc), addr) in out.parts.iter().zip(&mut out.addrs) {
                let _ = WinDivertHandle::send(self, &mut out.bytes[at..at + len], addr, recalc);
                at += len;
            }
        }
        out.clear();
    }

    fn send_batch_inplace(&self, bytes: &[u8], addrs: &[WinDivertAddress]) -> bool {
        if addrs.is_empty() {
            return true;
        }
        let mut sent = 0u32;
        // SAFETY: `bytes` and `addrs` match the passed lengths and the call is synchronous.
        unsafe {
            (self.api.send_ex)(
                self.handle,
                bytes.as_ptr().cast(),
                bytes.len() as u32,
                &mut sent,
                0,
                addrs.as_ptr(),
                std::mem::size_of_val(addrs) as u32,
                std::ptr::null_mut(),
            ) != 0
        }
    }
}
