//! Loading `proxyfilter_redirect.sys` and talking to its device.

use super::abi;
use crate::os_compat::{locate_runtime_binary, WFP_REDIRECT_DRIVER};
use anyhow::{bail, Context as _, Result};
use std::io;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_EXISTS, GENERIC_READ,
    GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Networking::WinSock::{
    WSAGetLastError, WSAIoctl, SIO_QUERY_WFP_CONNECTION_REDIRECT_CONTEXT, SOCKET, SOCKET_ERROR,
};
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, OPEN_EXISTING};
use windows_sys::Win32::System::Services::{
    ChangeServiceConfigW, CloseServiceHandle, CreateServiceW, OpenSCManagerW, OpenServiceW,
    QueryServiceConfigW, StartServiceW, QUERY_SERVICE_CONFIGW, SC_HANDLE, SC_MANAGER_CONNECT,
    SC_MANAGER_CREATE_SERVICE, SERVICE_CHANGE_CONFIG, SERVICE_DEMAND_START, SERVICE_ERROR_NORMAL,
    SERVICE_KERNEL_DRIVER, SERVICE_NO_CHANGE, SERVICE_QUERY_CONFIG, SERVICE_QUERY_STATUS,
    SERVICE_START,
};
use windows_sys::Win32::System::IO::DeviceIoControl;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

struct Sc(SC_HANDLE);

impl Drop for Sc {
    fn drop(&mut self) {
        // SAFETY: opened by OpenSCManagerW / OpenServiceW / CreateServiceW.
        unsafe { CloseServiceHandle(self.0) };
    }
}

fn last_error() -> io::Error {
    io::Error::last_os_error()
}

fn query_service_image_path(svc: SC_HANDLE) -> Option<String> {
    let mut needed = 0u32;
    // SAFETY: probing required buffer size with null output pointer.
    unsafe {
        QueryServiceConfigW(svc, std::ptr::null_mut(), 0, &mut needed);
    }
    if needed == 0 || needed > 64 * 1024 {
        return None;
    }
    let mut buf = vec![0u64; (needed as usize).div_ceil(std::mem::size_of::<u64>())];
    // SAFETY: buffer is 8-byte aligned and at least `needed` bytes for QUERY_SERVICE_CONFIGW.
    let ok = unsafe {
        QueryServiceConfigW(
            svc,
            buf.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>(),
            needed,
            &mut needed,
        )
    };
    if ok == 0 {
        return None;
    }
    // SAFETY: QueryServiceConfigW succeeded and populated lpBinaryPathName.
    let cfg = unsafe { &*(buf.as_ptr().cast::<QUERY_SERVICE_CONFIGW>()) };
    if cfg.lpBinaryPathName.is_null() {
        return None;
    }
    let mut len = 0usize;
    unsafe {
        while *cfg.lpBinaryPathName.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(cfg.lpBinaryPathName, len);
        Some(String::from_utf16_lossy(slice))
    }
}

fn normalize_driver_image_path(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"').trim();
    let stripped = trimmed
        .strip_prefix(r"\??\")
        .or_else(|| trimmed.strip_prefix(r"\\?\"))
        .unwrap_or(trimmed);
    stripped.replace('/', r"\")
}

fn same_driver_image_path(old: &str, new: &str) -> bool {
    normalize_driver_image_path(old).eq_ignore_ascii_case(&normalize_driver_image_path(new))
}

/// Register the driver as a demand-start kernel service pointing at the
/// signed `.sys` next to the app, then start it. Idempotent.
pub(super) fn ensure_service() -> Result<()> {
    let Some(sys) = locate_runtime_binary(WFP_REDIRECT_DRIVER, None) else {
        bail!("找不到 {WFP_REDIRECT_DRIVER}，请把签名后的驱动放在程序目录的 drivers 文件夹里");
    };
    let sys_text = sys.to_string_lossy();
    let path = wide(&sys_text);
    let name = wide(abi::SERVICE_NAME);
    let display = wide("ProxyFilter Connect Redirect");
    // SAFETY: null strings open the local SCM database.
    let scm = unsafe {
        OpenSCManagerW(
            std::ptr::null(),
            std::ptr::null(),
            SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE,
        )
    };
    if scm.is_null() {
        return Err(last_error()).context("无法打开服务管理器（需要管理员权限）");
    }
    let scm = Sc(scm);
    let access =
        SERVICE_START | SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG | SERVICE_CHANGE_CONFIG;
    let mut image_changed = false;
    // SAFETY: NUL-terminated UTF-16 strings and an open SCM handle.
    let mut svc = unsafe {
        CreateServiceW(
            scm.0,
            name.as_ptr(),
            display.as_ptr(),
            access,
            SERVICE_KERNEL_DRIVER,
            SERVICE_DEMAND_START,
            SERVICE_ERROR_NORMAL,
            path.as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    if svc.is_null() {
        // SAFETY: reads this thread's last error.
        if unsafe { GetLastError() } != ERROR_SERVICE_EXISTS {
            return Err(last_error()).context("无法注册驱动服务");
        }
        // SAFETY: as above.
        svc = unsafe { OpenServiceW(scm.0, name.as_ptr(), access) };
        if svc.is_null() {
            return Err(last_error()).context("无法打开驱动服务");
        }
        // Point an existing registration at this copy of the driver.
        let prev = query_service_image_path(svc);
        image_changed = prev
            .as_deref()
            .is_some_and(|old| !same_driver_image_path(old, sys_text.as_ref()));
        // SAFETY: open service handle; null pointers leave other settings alone.
        let changed = unsafe {
            ChangeServiceConfigW(
                svc,
                SERVICE_NO_CHANGE,
                SERVICE_NO_CHANGE,
                SERVICE_NO_CHANGE,
                path.as_ptr(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        if changed == 0 {
            let err = last_error();
            let _ = Sc(svc);
            return Err(err).context("无法更新驱动服务路径");
        }
    }
    let svc = Sc(svc);
    // SAFETY: open service handle, no arguments.
    if unsafe { StartServiceW(svc.0, 0, std::ptr::null()) } == 0 {
        // SAFETY: reads this thread's last error.
        let code = unsafe { GetLastError() };
        if code != ERROR_SERVICE_ALREADY_RUNNING {
            return Err(io::Error::from_raw_os_error(code as i32)).context(
                "驱动加载失败。常见原因是驱动没有经过微软签名，或开启了内存完整性而驱动不兼容",
            );
        }
        if image_changed {
            bail!("驱动服务路径已更新，但旧版驱动仍在内存中运行；请先停止或重启系统后再启用");
        }
    }
    Ok(())
}

/// An open handle to the driver. Closing it stops redirection in the kernel.
pub(super) struct Device(HANDLE);

// SAFETY: a device handle may be used and closed from any thread.
unsafe impl Send for Device {}

impl Device {
    pub(super) fn open() -> Result<Self> {
        let path = wide(abi::DEVICE_PATH);
        // SAFETY: NUL-terminated path; no security attributes or template.
        let handle = unsafe {
            CreateFileW(
                path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            return Err(last_error().into());
        }
        Ok(Self(handle))
    }

    fn control(&self, code: u32, input: &[u8]) -> io::Result<()> {
        let mut returned = 0u32;
        // SAFETY: `input` outlives the synchronous call; no output buffer.
        let ok = unsafe {
            DeviceIoControl(
                self.0,
                code,
                input.as_ptr().cast(),
                input.len() as u32,
                std::ptr::null_mut(),
                0,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            Err(last_error())
        } else {
            Ok(())
        }
    }

    pub(super) fn start(&self, port4: u16, port6: u16) -> Result<()> {
        Ok(self.control(abi::IOCTL_START, &abi::start_request(port4, port6))?)
    }

    pub(super) fn stop(&self) {
        let _ = self.control(abi::IOCTL_STOP, &[]);
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: handle from CreateFileW, closed once.
        unsafe { CloseHandle(self.0) };
    }
}

/// The driver's `PFR_CONTEXT` for an accepted connection, or `None` for a
/// connection the driver did not redirect.
pub(super) fn redirect_context(
    socket: std::os::windows::io::RawSocket,
) -> Option<[u8; abi::CONTEXT_LEN]> {
    let mut buf = [0u8; abi::CONTEXT_LEN];
    let mut returned = 0u32;
    // SAFETY: valid socket from an accepted stream; `buf` is writable for its length.
    let rc = unsafe {
        WSAIoctl(
            socket as SOCKET,
            SIO_QUERY_WFP_CONNECTION_REDIRECT_CONTEXT,
            std::ptr::null(),
            0,
            buf.as_mut_ptr().cast(),
            buf.len() as u32,
            &mut returned,
            std::ptr::null_mut(),
            None,
        )
    };
    if rc == SOCKET_ERROR {
        // SAFETY: reads this thread's WinSock error.
        let _ = unsafe { WSAGetLastError() };
        return None;
    }
    (returned as usize >= abi::CONTEXT_LEN).then_some(buf)
}

#[cfg(test)]
mod tests {
    use super::same_driver_image_path;

    #[test]
    fn scm_nt_namespace_and_quoted_driver_paths_compare_equal() {
        let win32 = r"C:\Program Files\ProxyFilterGUI\drivers\proxyfilter_redirect.sys";
        assert!(same_driver_image_path(
            r"\??\C:\Program Files\ProxyFilterGUI\drivers\proxyfilter_redirect.sys",
            win32
        ));
        assert!(same_driver_image_path(
            r"\\?\c:\program files\proxyfiltergui\drivers\proxyfilter_redirect.sys",
            win32
        ));
        assert!(same_driver_image_path(
            r#""C:/Program Files/ProxyFilterGUI/drivers/proxyfilter_redirect.sys""#,
            win32
        ));
        assert!(!same_driver_image_path(
            r"\??\C:\Old\drivers\proxyfilter_redirect.sys",
            win32
        ));
    }
}
