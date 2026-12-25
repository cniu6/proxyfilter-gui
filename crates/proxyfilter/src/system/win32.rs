//! Windows: `Run` key autostart, token elevation, working-set trim and
//! HWND show/hide for tray residence.
use super::entries::{autostart_command, custom_data_dir, AUTOSTART_VALUE};
use crate::wide;
use std::io;
use std::path::Path;
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HANDLE};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows_sys::Win32::System::Memory::{
    GetProcessHeap, HeapCompact, HeapOptimizeResources, HeapSetInformation,
};
use windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE,
    REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
#[cfg(feature = "desktop")]
use windows_sys::Win32::UI::WindowsAndMessaging::{
    IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow, SW_HIDE, SW_RESTORE, SW_SHOW,
};

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

struct Key(HKEY);

impl Key {
    fn open(access: u32) -> io::Result<Self> {
        let mut key: HKEY = std::ptr::null_mut();
        let path = wide(RUN_KEY);
        // SAFETY: `path` is NUL-terminated and `key` is a valid out pointer.
        let status =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, access, &mut key) };
        if status == ERROR_SUCCESS {
            Ok(Self(key))
        } else {
            Err(io::Error::from_raw_os_error(status as i32))
        }
    }

    fn create(access: u32) -> io::Result<Self> {
        let mut key: HKEY = std::ptr::null_mut();
        let path = wide(RUN_KEY);
        // SAFETY: `path` is NUL-terminated and `key` is a valid out pointer.
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                path.as_ptr(),
                0,
                std::ptr::null(),
                REG_OPTION_NON_VOLATILE,
                access,
                std::ptr::null(),
                &mut key,
                std::ptr::null_mut(),
            )
        };
        if status == ERROR_SUCCESS {
            Ok(Self(key))
        } else {
            Err(io::Error::from_raw_os_error(status as i32))
        }
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful `RegOpenKeyExW`.
        unsafe { RegCloseKey(self.0) };
    }
}

pub(crate) fn autostart_enabled() -> bool {
    let Ok(key) = Key::open(KEY_QUERY_VALUE) else {
        return false;
    };
    let name = wide(AUTOSTART_VALUE);
    let mut size = 0u32;
    // SAFETY: a null data pointer queries existence and size only.
    let status = unsafe {
        RegQueryValueExW(
            key.0,
            name.as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        )
    };
    status == ERROR_SUCCESS
}

pub(crate) fn set_autostart(enabled: bool, data_dir: &Path) -> io::Result<()> {
    let key = if enabled {
        Key::create(KEY_SET_VALUE)?
    } else {
        match Key::open(KEY_SET_VALUE) {
            Ok(key) => key,
            Err(err) if err.raw_os_error() == Some(ERROR_FILE_NOT_FOUND as i32) => return Ok(()),
            Err(err) => return Err(err),
        }
    };
    let name = wide(AUTOSTART_VALUE);
    if enabled {
        let exe = std::env::current_exe()?;
        let command = wide(&autostart_command(&exe, custom_data_dir(data_dir)));
        // SAFETY: `command` ends with NUL and counts UTF-16 code units.
        let status = unsafe {
            RegSetValueExW(
                key.0,
                name.as_ptr(),
                0,
                REG_SZ,
                command.as_ptr().cast(),
                (command.len() * 2) as u32,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        return Ok(());
    }
    // SAFETY: deleting an absent value keeps the desired off state.
    let status = unsafe { RegDeleteValueW(key.0, name.as_ptr()) };
    match status {
        ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
        other => Err(io::Error::from_raw_os_error(other as i32)),
    }
}

pub(crate) fn is_elevated() -> bool {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: current process handle is valid and `token` receives an owned token handle.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return false;
    }
    let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut len = 0u32;
    // SAFETY: buffer matches `TOKEN_ELEVATION` size and token handle is closed right after.
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
    };
    unsafe { CloseHandle(token) };
    ok != 0 && elevation.TokenIsElevated != 0
}

pub(crate) fn supports_memory_trim() -> bool {
    true
}

/// Ask Windows to coalesce free heap blocks and page out unused pages.
pub(crate) fn trim_working_set() {
    // SAFETY: process pseudo handle and default heap handle are valid for the caller.
    unsafe {
        let heap = GetProcessHeap();
        if !heap.is_null() {
            HeapCompact(heap, 0);
        }
        // Decommits what the heaps cache for reuse; compaction alone leaves it
        // charged to the process.
        // HEAP_OPTIMIZE_RESOURCES_INFORMATION, version 1.
        let optimize: [u32; 2] = [1, 0];
        HeapSetInformation(
            std::ptr::null_mut(),
            HeapOptimizeResources,
            optimize.as_ptr().cast(),
            std::mem::size_of_val(&optimize),
        );
        K32EmptyWorkingSet(GetCurrentProcess());
    }
}

#[cfg(feature = "desktop")]
pub(crate) fn hwnd_of(window: &gpui_kit::Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

#[cfg(feature = "desktop")]
pub(crate) fn hide_hwnd(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    // SAFETY: `hwnd` was read from `raw_window_handle`.
    unsafe { ShowWindow(hwnd as _, SW_HIDE) };
}

#[cfg(feature = "desktop")]
pub(crate) fn show_hwnd(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    // SAFETY: restore if minimized, then unhide and bring to the front.
    unsafe {
        if IsIconic(hwnd as _) != 0 {
            ShowWindow(hwnd as _, SW_RESTORE);
        } else {
            ShowWindow(hwnd as _, SW_SHOW);
        }
        SetForegroundWindow(hwnd as _);
    }
}

#[cfg(feature = "desktop")]
pub(crate) fn is_window_hidden_or_minimized(window: &gpui_kit::Window) -> bool {
    let Some(hwnd) = hwnd_of(window) else {
        return false;
    };
    // SAFETY: `IsWindowVisible` / `IsIconic` accept any valid or stale HWND safely.
    unsafe { IsWindowVisible(hwnd as _) == 0 || IsIconic(hwnd as _) != 0 }
}

/// Read the string `"Value"` under a Windows CapabilityAccessManager registry key.
/// Returns `None` if the key or value is missing or unreadable (never writes anything).
fn read_consent_value(root: HKEY, subkey: &str) -> Option<String> {
    let mut key: HKEY = std::ptr::null_mut();
    let path = wide(subkey);
    // SAFETY: `path` is NUL-terminated and `key` is a valid out pointer.
    let status = unsafe { RegOpenKeyExW(root, path.as_ptr(), 0, KEY_QUERY_VALUE, &mut key) };
    if status != ERROR_SUCCESS {
        return None;
    }
    let _guard = Key(key);
    let name = wide("Value");
    let mut buf = [0u16; 32];
    let mut size = (buf.len() * 2) as u32;
    let mut kind = 0u32;
    // SAFETY: `buf` fits `size` bytes and `name` is NUL-terminated.
    let status = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null(),
            &mut kind,
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != ERROR_SUCCESS || kind != REG_SZ {
        return None;
    }
    let units = (size as usize / 2).min(buf.len());
    let len = buf[..units].iter().position(|&c| c == 0).unwrap_or(units);
    Some(String::from_utf16_lossy(&buf[..len]))
}

/// Strictly read-only diagnostic of which Windows 11 24H2 location switch is
/// currently set to `Deny`, in top-down order.
pub(crate) fn location_blocker() -> Option<super::LocationAccessOutcome> {
    const LOCATION_KEY: &str =
        "Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\location";
    const NON_PACKAGED_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\location\\NonPackaged";
    if read_consent_value(HKEY_LOCAL_MACHINE, LOCATION_KEY)
        .is_some_and(|v| v.eq_ignore_ascii_case("Deny"))
    {
        return Some(super::LocationAccessOutcome::SystemLocationOff);
    }
    if read_consent_value(HKEY_CURRENT_USER, LOCATION_KEY)
        .is_some_and(|v| v.eq_ignore_ascii_case("Deny"))
    {
        return Some(super::LocationAccessOutcome::AppLocationOff);
    }
    if read_consent_value(HKEY_CURRENT_USER, NON_PACKAGED_KEY)
        .is_some_and(|v| v.eq_ignore_ascii_case("Deny"))
    {
        return Some(super::LocationAccessOutcome::DesktopAppLocationOff);
    }
    None
}

/// Request WinRT geolocation access on a dedicated MTA background thread so the
/// UI thread's COM apartment is never touched. First performs a read-only check
/// of the 3 Windows 11 24H2 switches so the user knows the exact toggle to flip
/// when Windows suppresses permission dialogs.
pub(crate) fn request_location_access() -> super::LocationAccessOutcome {
    use windows::Devices::Geolocation::{GeolocationAccessStatus, Geolocator};
    use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};

    if let Some(blocker) = location_blocker() {
        let _ = super::open_location_privacy();
        return blocker;
    }

    const RPC_E_CHANGED_MODE: i32 = 0x8001_0106u32 as i32;

    let result = std::thread::Builder::new()
        .name("wifi-location-request".into())
        .spawn(|| {
            struct RoGuard;
            impl Drop for RoGuard {
                fn drop(&mut self) {
                    // SAFETY: constructed only after `RoInitialize` returned `Ok(())` on this thread.
                    unsafe { RoUninitialize() };
                }
            }

            // SAFETY: fresh worker thread with no UI/STA requirement.
            let _guard = match unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
                Ok(()) => Some(RoGuard),
                Err(err) if err.code().0 == RPC_E_CHANGED_MODE => None,
                Err(_) => return Err(()),
            };

            let status = Geolocator::RequestAccessAsync()
                .and_then(|op| op.get())
                .map_err(|_| ())?;
            Ok(status == GeolocationAccessStatus::Allowed)
        });

    let granted = result
        .ok()
        .and_then(|handle| handle.join().ok())
        .and_then(Result::ok)
        .unwrap_or(false);

    if granted {
        super::LocationAccessOutcome::Granted
    } else {
        let _ = super::open_location_privacy();
        super::LocationAccessOutcome::DeniedOpenSettings
    }
}
