//! Win32 tray worker: a hidden message window owns the notification icon on a
//! dedicated thread, so shell stalls never reach the GPUI render loop.
use super::{glyph, TrayEvent, TrayLabels, TrayStatus};
use std::cell::RefCell;
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIcon, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW,
    GetSystemMetrics, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SetForegroundWindow, TrackPopupMenuEx, TranslateMessage, HICON, MF_SEPARATOR, MF_STRING, MSG,
    SM_CXSMICON, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON, WM_APP, WM_COMMAND, WM_DESTROY,
    WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSW,
};

const TRAY_CALLBACK: u32 = WM_APP + 1;
const TRAY_REFRESH: u32 = WM_APP + 2;
const TRAY_CLOSE: u32 = WM_APP + 3;
const TRAY_WAKE: u32 = WM_APP + 4;
const TRAY_STATUS: u32 = WM_APP + 5;
const CMD_OPEN: usize = 1001;
const CMD_HIDE: usize = 1002;
const CMD_EXIT: usize = 1003;
const CLASS_NAME: &str = "ProxyFilterTrayWindow";
const APP_TITLE: &str = "ProxyFilterGUI";
const TASKBAR_CREATED: &str = "TaskbarCreated";

struct Context {
    events: mpsc::Sender<TrayEvent>,
    labels: Arc<Mutex<TrayLabels>>,
    status: TrayStatus,
    icon: HICON,
    size: usize,
    taskbar_created: u32,
}

thread_local! {
    static CTX: RefCell<Option<Context>> = const { RefCell::new(None) };
}

use crate::wide;

fn fill_tip(buf: &mut [u16; 128], text: &str) {
    buf.fill(0);
    for (dst, ch) in buf.iter_mut().take(127).zip(text.encode_utf16()) {
        *dst = ch;
    }
}

/// Wrap the shared glyph bitmap as a Win32 `HICON` at the shell's small-icon size.
fn build_icon(size: usize, status: TrayStatus) -> HICON {
    let size = size.clamp(16, 48);
    let rgba = glyph::render(size, status);
    let mut xor_mask = vec![0u8; size * size * 4];
    let stride = size.div_ceil(8);
    let mut and_mask = vec![0u8; stride * size];
    for y in 0..size {
        for x in 0..size {
            let src = (y * size + x) * 4;
            let dst = src;
            // CreateIcon expects BGRA; the shared glyph is RGBA.
            xor_mask[dst] = rgba[src + 2];
            xor_mask[dst + 1] = rgba[src + 1];
            xor_mask[dst + 2] = rgba[src];
            xor_mask[dst + 3] = rgba[src + 3];
            if rgba[src + 3] < 16 {
                and_mask[y * stride + (x / 8)] |= 1 << (7 - (x % 8));
            }
        }
    }
    // SAFETY: `size x size` 32bpp BGRA + 1bpp AND buffers match `CreateIcon`.
    unsafe {
        CreateIcon(
            std::ptr::null_mut(),
            size as i32,
            size as i32,
            1,
            32,
            and_mask.as_ptr(),
            xor_mask.as_ptr(),
        )
    }
}

fn show_menu(hwnd: HWND, labels: &TrayLabels) {
    // SAFETY: `hwnd` belongs to the tray thread; cursor position guides popup anchor.
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        let open = wide(labels.open);
        let hide = wide(labels.hide);
        let exit = wide(labels.exit);
        AppendMenuW(menu, MF_STRING, CMD_OPEN, open.as_ptr());
        AppendMenuW(menu, MF_STRING, CMD_HIDE, hide.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(menu, MF_STRING, CMD_EXIT, exit.as_ptr());
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        TrackPopupMenuEx(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            hwnd,
            std::ptr::null(),
        );
        // Required by Shell docs so clicking outside dismisses the tray menu cleanly.
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        TRAY_CALLBACK => {
            let kind = (lparam as u32) & 0xffff;
            if matches!(kind, WM_LBUTTONUP | WM_LBUTTONDBLCLK) {
                CTX.with(|c| {
                    if let Some(ctx) = c.borrow().as_ref() {
                        let _ = ctx.events.send(TrayEvent::Show(None));
                    }
                });
            } else if kind == WM_RBUTTONUP {
                let labels = CTX.with(|c| {
                    c.borrow()
                        .as_ref()
                        .and_then(|ctx| ctx.labels.lock().ok().map(|l| l.clone()))
                });
                if let Some(labels) = labels {
                    show_menu(hwnd, &labels);
                }
            }
            0
        }
        TRAY_REFRESH => {
            let (tip, icon) = CTX.with(|c| {
                let guard = c.borrow();
                guard
                    .as_ref()
                    .map(|ctx| {
                        let tip = ctx.labels.lock().map(|l| l.tip).unwrap_or(APP_TITLE);
                        (tip, ctx.icon)
                    })
                    .unwrap_or((APP_TITLE, std::ptr::null_mut()))
            });
            let mut data = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: 1,
                uFlags: NIF_TIP | NIF_ICON,
                hIcon: icon,
                ..Default::default()
            };
            fill_tip(&mut data.szTip, tip);
            unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
            0
        }
        TRAY_WAKE => {
            CTX.with(|c| {
                if let Some(ctx) = c.borrow().as_ref() {
                    let _ = ctx.events.send(TrayEvent::Show(None));
                }
            });
            0
        }
        TRAY_STATUS => {
            let next = match wparam {
                1 => TrayStatus::Running,
                2 => TrayStatus::Degraded,
                _ => TrayStatus::Idle,
            };
            let updated = CTX.with(|c| {
                let mut guard = c.borrow_mut();
                let ctx = guard.as_mut()?;
                if ctx.status == next {
                    return None;
                }
                ctx.status = next;
                let old = ctx.icon;
                let new_icon = build_icon(ctx.size, next);
                if !new_icon.is_null() {
                    ctx.icon = new_icon;
                    if !old.is_null() {
                        unsafe { DestroyIcon(old) };
                    }
                }
                let tip = ctx.labels.lock().map(|l| l.tip).unwrap_or(APP_TITLE);
                Some((tip, ctx.icon))
            });
            if let Some((tip, icon)) = updated {
                let mut data = NOTIFYICONDATAW {
                    cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: hwnd,
                    uID: 1,
                    uFlags: NIF_TIP | NIF_ICON,
                    hIcon: icon,
                    ..Default::default()
                };
                fill_tip(&mut data.szTip, tip);
                unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
            }
            0
        }
        TRAY_CLOSE => {
            let mut data = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: 1,
                ..Default::default()
            };
            data.uFlags = 0;
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &data);
                DestroyWindow(hwnd);
            }
            0
        }
        WM_COMMAND => {
            let event = match wparam & 0xffff {
                CMD_OPEN => Some(TrayEvent::Show(None)),
                CMD_HIDE => Some(TrayEvent::Hide),
                CMD_EXIT => Some(TrayEvent::Exit),
                _ => None,
            };
            if let Some(event) = event {
                CTX.with(|c| {
                    if let Some(ctx) = c.borrow().as_ref() {
                        let _ = ctx.events.send(event);
                    }
                });
            }
            0
        }
        WM_DESTROY => {
            CTX.with(|c| {
                if let Some(ctx) = c.borrow_mut().take() {
                    if !ctx.icon.is_null() {
                        unsafe { DestroyIcon(ctx.icon) };
                    }
                }
            });
            unsafe { PostQuitMessage(0) };
            0
        }
        _ => {
            let restore = CTX.with(|c| {
                let guard = c.borrow();
                guard.as_ref().and_then(|ctx| {
                    (ctx.taskbar_created != 0 && msg == ctx.taskbar_created).then(|| {
                        let tip = ctx.labels.lock().map(|l| l.tip).unwrap_or(APP_TITLE);
                        (tip, ctx.icon)
                    })
                })
            });
            if let Some((tip, icon)) = restore {
                let mut data = NOTIFYICONDATAW {
                    cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: hwnd,
                    uID: 1,
                    uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
                    uCallbackMessage: TRAY_CALLBACK,
                    hIcon: icon,
                    ..Default::default()
                };
                fill_tip(&mut data.szTip, tip);
                unsafe { Shell_NotifyIconW(NIM_ADD, &data) };
                return 0;
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

pub(crate) struct TrayHandle {
    hwnd: isize,
    labels: Arc<Mutex<TrayLabels>>,
    thread: Option<JoinHandle<()>>,
}

impl TrayHandle {
    pub(crate) fn spawn(
        initial: TrayLabels,
        instance_title: String,
        events: mpsc::Sender<TrayEvent>,
    ) -> Option<Self> {
        let ev_tx = events;
        let (ready_tx, ready_rx) = mpsc::sync_channel::<isize>(1);
        let shared_labels = Arc::new(Mutex::new(initial.clone()));
        let thread_labels = Arc::clone(&shared_labels);
        let thread = thread::Builder::new()
            .name("proxyfilter-tray".into())
            .spawn(move || {
                let class = wide(CLASS_NAME);
                let title = wide(&instance_title);
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(wnd_proc),
                    lpszClassName: class.as_ptr(),
                    ..Default::default()
                };
                // SAFETY: thread-owned hidden message window + tray icon lifecycle.
                unsafe {
                    RegisterClassW(&wc);
                    let hwnd = CreateWindowExW(
                        0,
                        class.as_ptr(),
                        title.as_ptr(),
                        0,
                        0,
                        0,
                        0,
                        0,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null(),
                    );
                    if hwnd.is_null() {
                        let _ = ready_tx.send(0);
                        return;
                    }
                    let sm = GetSystemMetrics(SM_CXSMICON).max(16) as usize;
                    let icon = build_icon(sm, TrayStatus::Idle);
                    let taskbar_created = RegisterWindowMessageW(wide(TASKBAR_CREATED).as_ptr());
                    CTX.with(|c| {
                        *c.borrow_mut() = Some(Context {
                            events: ev_tx,
                            labels: thread_labels,
                            status: TrayStatus::Idle,
                            icon,
                            size: sm,
                            taskbar_created,
                        });
                    });
                    let mut data = NOTIFYICONDATAW {
                        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                        hWnd: hwnd,
                        uID: 1,
                        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
                        uCallbackMessage: TRAY_CALLBACK,
                        hIcon: icon,
                        ..Default::default()
                    };
                    fill_tip(&mut data.szTip, initial.tip);
                    Shell_NotifyIconW(NIM_ADD, &data);
                    let _ = ready_tx.send(hwnd as isize);

                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            })
            .ok()?;
        let hwnd = ready_rx.recv().ok().filter(|h| *h != 0)?;
        Some(Self {
            hwnd,
            labels: shared_labels,
            thread: Some(thread),
        })
    }

    pub(crate) fn visual(&self) -> bool {
        true
    }

    pub(crate) fn update_labels(&self, labels: TrayLabels) {
        if let Ok(mut slot) = self.labels.lock() {
            *slot = labels;
        }
        // SAFETY: asks the tray window thread to refresh the tooltip text.
        unsafe { PostMessageW(self.hwnd as HWND, TRAY_REFRESH, 0, 0) };
    }

    pub(crate) fn update_status(&self, status: TrayStatus) {
        let code = match status {
            TrayStatus::Running => 1,
            TrayStatus::Degraded => 2,
            TrayStatus::Idle => 0,
        };
        // SAFETY: updates the tray glyph indicator badge on the tray worker thread.
        unsafe { PostMessageW(self.hwnd as HWND, TRAY_STATUS, code, 0) };
    }

    /// No-op on Windows: the taskbar glyph keeps its fixed tile tone and does
    /// not invert with the system appearance the way the macOS menu bar does.
    pub(crate) fn repaint(&self) {}
}

impl Drop for TrayHandle {
    fn drop(&mut self) {
        if self.hwnd != 0 {
            // SAFETY: asks tray thread to remove icon, destroy window and exit loop.
            unsafe { PostMessageW(self.hwnd as HWND, TRAY_CLOSE, 0, 0) };
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub(crate) fn wake_existing(data_dir: &Path) -> bool {
    let class = wide(CLASS_NAME);
    let title = wide(&super::instance_tag(data_dir));
    // SAFETY: `FindWindowW` and `PostMessageW` safely probe our per-data-dir tray message window.
    unsafe {
        let hwnd = FindWindowW(class.as_ptr(), title.as_ptr());
        if hwnd.is_null() {
            return false;
        }
        PostMessageW(hwnd, TRAY_WAKE, 0, 0) != 0
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn tray_icon_renders_valid_hicons_across_dpi_sizes() {
        for size in [16usize, 20, 24, 32] {
            for status in [
                super::TrayStatus::Running,
                super::TrayStatus::Idle,
                super::TrayStatus::Degraded,
            ] {
                let icon = super::build_icon(size, status);
                assert!(!icon.is_null(), "size={size}");
                unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon(icon);
                }
            }
        }
    }
}
