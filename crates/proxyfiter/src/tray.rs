//! Lightweight Windows system-tray icon worker. Keeping tray I/O on a small
//! dedicated thread avoids Explorer shell pauses blocking the GPU render loop.
use std::path::Path;

pub(crate) fn instance_tag(data_dir: &Path) -> String {
    let canonical = std::fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    let text = canonical.to_string_lossy();
    // FNV-1a 64-bit hash over normalized path bytes keeps Win32 titles free of raw paths.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        let folded = if cfg!(windows) {
            byte.to_ascii_lowercase()
        } else {
            byte
        };
        hash ^= u64::from(folded);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("ProxyFiterTray-{hash:016x}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrayEvent {
    Show,
    Hide,
    Exit,
}

#[derive(Clone)]
pub(crate) struct TrayLabels {
    pub(crate) tip: &'static str,
    pub(crate) open: &'static str,
    pub(crate) hide: &'static str,
    pub(crate) exit: &'static str,
}

#[cfg(windows)]
mod imp {
    use super::{TrayEvent, TrayLabels};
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
        PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow,
        TrackPopupMenuEx, TranslateMessage, HICON, MF_SEPARATOR, MF_STRING, MSG, TPM_BOTTOMALIGN,
        TPM_LEFTALIGN, TPM_RIGHTBUTTON, WM_APP, WM_COMMAND, WM_DESTROY, WM_LBUTTONDBLCLK,
        WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSW,
    };

    const TRAY_CALLBACK: u32 = WM_APP + 1;
    const TRAY_REFRESH: u32 = WM_APP + 2;
    const TRAY_CLOSE: u32 = WM_APP + 3;
    const TRAY_WAKE: u32 = WM_APP + 4;
    const CMD_OPEN: usize = 1001;
    const CMD_HIDE: usize = 1002;
    const CMD_EXIT: usize = 1003;
    const CLASS_NAME: &str = "ProxyFiterTrayWindow";
    const APP_TITLE: &str = "ProxyFiterGUI";
    const TASKBAR_CREATED: &str = "TaskbarCreated";

    struct Context {
        events: mpsc::Sender<TrayEvent>,
        labels: Arc<Mutex<TrayLabels>>,
        icon: HICON,
        taskbar_created: u32,
    }

    thread_local! {
        static CTX: RefCell<Option<Context>> = const { RefCell::new(None) };
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn fill_tip(buf: &mut [u16; 128], text: &str) {
        buf.fill(0);
        for (dst, ch) in buf.iter_mut().take(127).zip(text.encode_utf16()) {
            *dst = ch;
        }
    }

    /// Generate a crisp 16x16 rounded-square proxy glyph without needing an `.ico` asset.
    fn build_icon() -> HICON {
        const SIZE: usize = 16;
        let mut xor_mask = [0u8; SIZE * SIZE * 4];
        let mut and_mask = [0u8; SIZE * SIZE / 8];
        for y in 0..SIZE {
            for x in 0..SIZE {
                let corner = (x == 0 || x == 15) && (y == 0 || y == 15);
                let idx = (y * SIZE + x) * 4;
                if corner {
                    let bit = y * SIZE + x;
                    and_mask[bit / 8] |= 1 << (7 - (bit % 8));
                    continue;
                }
                // Simple bright routing fork over Windows blue badge (#0078d7 BGRA).
                let is_glyph = (x == 7 || x == 8) && (3..=12).contains(&y)
                    || (y == 4 && (4..=11).contains(&x))
                    || ((y == 7 || y == 8) && (4..=11).contains(&x))
                    || (x == 4 && (4..=11).contains(&y))
                    || (x == 11 && (4..=11).contains(&y));
                let (b, g, r, a) = if is_glyph {
                    (255u8, 255u8, 255u8, 255u8)
                } else {
                    (215u8, 120u8, 0u8, 255u8)
                };
                xor_mask[idx] = b;
                xor_mask[idx + 1] = g;
                xor_mask[idx + 2] = r;
                xor_mask[idx + 3] = a;
            }
        }
        // SAFETY: 16x16 32bpp RGBA buffers match `CreateIcon` dimensions.
        unsafe {
            CreateIcon(
                std::ptr::null_mut(),
                SIZE as i32,
                SIZE as i32,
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
                            let _ = ctx.events.send(TrayEvent::Show);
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
                        let _ = ctx.events.send(TrayEvent::Show);
                    }
                });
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
                    CMD_OPEN => Some(TrayEvent::Show),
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
        ) -> Option<(Self, mpsc::Receiver<TrayEvent>)> {
            let (ev_tx, ev_rx) = mpsc::channel();
            let (ready_tx, ready_rx) = mpsc::sync_channel::<isize>(1);
            let shared_labels = Arc::new(Mutex::new(initial.clone()));
            let thread_labels = Arc::clone(&shared_labels);
            let thread = thread::Builder::new()
                .name("proxyfiter-tray".into())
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
                        let icon = build_icon();
                        let taskbar_created =
                            RegisterWindowMessageW(wide(TASKBAR_CREATED).as_ptr());
                        CTX.with(|c| {
                            *c.borrow_mut() = Some(Context {
                                events: ev_tx,
                                labels: thread_labels,
                                icon,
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
            Some((
                Self {
                    hwnd,
                    labels: shared_labels,
                    thread: Some(thread),
                },
                ev_rx,
            ))
        }

        pub(crate) fn update_labels(&self, labels: TrayLabels) {
            if let Ok(mut slot) = self.labels.lock() {
                *slot = labels;
            }
            // SAFETY: asks the tray window thread to refresh the tooltip text.
            unsafe { PostMessageW(self.hwnd as HWND, TRAY_REFRESH, 0, 0) };
        }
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
}

#[cfg(not(windows))]
mod imp {
    use super::{TrayEvent, TrayLabels};
    use std::path::Path;
    use std::sync::mpsc;

    pub(crate) struct TrayHandle;

    impl TrayHandle {
        pub(crate) fn spawn(_: TrayLabels, _: String) -> Option<(Self, mpsc::Receiver<TrayEvent>)> {
            None
        }
        pub(crate) fn update_labels(&self, _: TrayLabels) {}
    }

    pub(crate) fn wake_existing(_: &Path) -> bool {
        false
    }
}

pub(crate) use imp::{wake_existing, TrayHandle};

#[cfg(test)]
mod tests {
    use super::instance_tag;

    #[test]
    fn instance_tag_is_deterministic_and_free_of_raw_paths() {
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        let tag_a1 = instance_tag(dir_a.path());
        let tag_a2 = instance_tag(
            &dir_a
                .path()
                .join("..")
                .join(dir_a.path().file_name().unwrap()),
        );
        let tag_b = instance_tag(dir_b.path());
        assert_eq!(tag_a1, tag_a2);
        assert_ne!(tag_a1, tag_b);
        assert!(tag_a1.starts_with("ProxyFiterTray-"));
        assert!(!tag_a1.contains(dir_a.path().to_str().unwrap()));
    }
}
