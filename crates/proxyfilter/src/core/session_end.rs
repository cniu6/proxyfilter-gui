//! Windows ends a desktop session by sending `WM_ENDSESSION` to every
//! top-level window and then terminating the process. A hidden window of our
//! own gets that message, so engines stop and the system proxy is restored
//! before Windows logs off or powers down. Console control events cover a
//! run started from a terminal.

use super::UnifiedCore;
use std::sync::{Arc, OnceLock, Weak};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Console::{
    SetConsoleCtrlHandler, CTRL_CLOSE_EVENT, CTRL_C_EVENT, CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW,
    TranslateMessage, MSG, WM_ENDSESSION, WM_QUERYENDSESSION, WNDCLASSW, WS_OVERLAPPED,
};

static CORE: OnceLock<Weak<UnifiedCore>> = OnceLock::new();

fn stop() {
    if let Some(core) = CORE.get().and_then(Weak::upgrade) {
        let _ = core.shutdown();
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_QUERYENDSESSION => 1,
        WM_ENDSESSION => {
            if wparam != 0 {
                stop();
            }
            0
        }
        // SAFETY: forwarding the message we were given, unchanged.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn console_handler(event: u32) -> i32 {
    if matches!(
        event,
        CTRL_C_EVENT | CTRL_CLOSE_EVENT | CTRL_LOGOFF_EVENT | CTRL_SHUTDOWN_EVENT
    ) {
        stop();
    }
    // Let the default handler end the process as usual.
    0
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn pump() {
    let class = wide(crate::quit::SESSION_END_CLASS);
    // SAFETY: the class name and window procedure outlive the window, which
    // lives until the process ends; every pointer passed is valid or null.
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(window_proc);
        wc.hInstance = instance;
        wc.lpszClassName = class.as_ptr();
        if RegisterClassW(&wc) == 0 {
            return;
        }
        // Never shown; message-only windows do not receive WM_ENDSESSION.
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return;
        }
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

impl UnifiedCore {
    /// Stop engines and restore system settings when Windows logs off or
    /// shuts down, or the console window running us is closed.
    pub fn stop_on_session_end(self: &Arc<Self>) {
        if CORE.set(Arc::downgrade(self)).is_err() {
            return;
        }
        // SAFETY: registering a handler with the signature Windows expects.
        unsafe { SetConsoleCtrlHandler(Some(console_handler), 1) };
        let _ = std::thread::Builder::new()
            .name("session-end".into())
            .spawn(pump);
    }
}
