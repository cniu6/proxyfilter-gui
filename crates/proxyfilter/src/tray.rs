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
    format!("ProxyFilterTray-{hash:016x}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrayEvent {
    Show,
    Hide,
    Exit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum TrayStatus {
    Running,
    #[default]
    Idle,
    Degraded,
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
    use super::{TrayEvent, TrayLabels, TrayStatus};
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
        SetForegroundWindow, TrackPopupMenuEx, TranslateMessage, HICON, MF_SEPARATOR, MF_STRING,
        MSG, SM_CXSMICON, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON, WM_APP, WM_COMMAND,
        WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSW,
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

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn fill_tip(buf: &mut [u16; 128], text: &str) {
        buf.fill(0);
        for (dst, ch) in buf.iter_mut().take(127).zip(text.encode_utf16()) {
            *dst = ch;
        }
    }

    fn dist_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
        let vx = bx - ax;
        let vy = by - ay;
        let wx = px - ax;
        let wy = py - ay;
        let len_sq = vx * vx + vy * vy;
        let t = if len_sq > 1e-6 {
            ((wx * vx + wy * vy) / len_sq).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (px - (ax + t * vx)).hypot(py - (ay + t * vy))
    }

    fn rounded_box_sdf(px: f32, py: f32, half: f32, r: f32) -> f32 {
        let qx = (px - 0.5).abs() - half + r;
        let qy = (py - 0.5).abs() - half + r;
        qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
    }

    fn blend(dst: [f32; 4], src: [f32; 4], coverage: f32) -> [f32; 4] {
        let sa = (src[3] * coverage).clamp(0.0, 1.0);
        if sa <= 0.001 {
            return dst;
        }
        let inv = 1.0 - sa;
        [
            src[0] * sa + dst[0] * inv,
            src[1] * sa + dst[1] * inv,
            src[2] * sa + dst[2] * inv,
            (sa + dst[3] * inv).clamp(0.0, 1.0),
        ]
    }

    /// Generate an anti-aliased DPI-aware squircle tray icon with routing prism & live status dot.
    pub(super) fn build_icon(size: usize, status: TrayStatus) -> HICON {
        let size = size.clamp(16, 48);
        let ss: usize = 3;
        let aa = 1.1 / (size as f32);
        let mut xor_mask = vec![0u8; size * size * 4];
        let stride = size.div_ceil(8);
        let mut and_mask = vec![0u8; stride * size];

        let status_color = match status {
            TrayStatus::Running => [79. / 255., 209. / 255., 139. / 255., 1.0],
            TrayStatus::Degraded => [1.0, 106. / 255., 92. / 255., 1.0],
            TrayStatus::Idle => [142. / 255., 146. / 255., 160. / 255., 1.0],
        };

        let samples = (ss * ss) as f32;
        for y in 0..size {
            for x in 0..size {
                let mut acc = [0.0f32; 4];
                for sy in 0..ss {
                    for sx in 0..ss {
                        let u = (x as f32 + (sx as f32 + 0.5) / ss as f32) / size as f32;
                        let v = (y as f32 + (sy as f32 + 0.5) / ss as f32) / size as f32;

                        // Squircle base tile
                        let sd_tile = rounded_box_sdf(u, v, 0.45, 0.11);
                        let tile_cov = ((aa * 0.5 - sd_tile) / aa).clamp(0.0, 1.0);
                        let grad = v.clamp(0.0, 1.0);
                        let mut col = [
                            (44.0 * (1.0 - grad) + 21.0 * grad) / 255.0,
                            (50.0 * (1.0 - grad) + 24.0 * grad) / 255.0,
                            (59.0 * (1.0 - grad) + 30.0 * grad) / 255.0,
                            1.0,
                        ];
                        // Crisp inner rim highlight
                        let rim_band = 1.0 - ((sd_tile + 0.025).abs() / (aa * 1.1)).clamp(0.0, 1.0);
                        col = blend(col, [1.0, 1.0, 1.0, 0.24], rim_band);
                        let mut px_col = [col[0], col[1], col[2], tile_cov];

                        // Routing branches: upper proxy cyan (#4cc2ff), lower direct teal (#45c8b4), stem (#f1f2f6)
                        let r_line = 0.058;
                        let d_proxy = dist_to_segment(u, v, 0.44, 0.50, 0.60, 0.30)
                            .min(dist_to_segment(u, v, 0.60, 0.30, 0.78, 0.30));
                        let cov_p = ((r_line + aa * 0.5 - d_proxy) / aa).clamp(0.0, 1.0);
                        px_col = blend(
                            px_col,
                            [76. / 255., 194. / 255., 1.0, 1.0],
                            cov_p * tile_cov,
                        );

                        let d_direct = dist_to_segment(u, v, 0.44, 0.50, 0.60, 0.70)
                            .min(dist_to_segment(u, v, 0.60, 0.70, 0.78, 0.70));
                        let cov_d = ((r_line + aa * 0.5 - d_direct) / aa).clamp(0.0, 1.0);
                        px_col = blend(
                            px_col,
                            [69. / 255., 200. / 255., 180. / 255., 1.0],
                            cov_d * tile_cov,
                        );

                        let d_stem = dist_to_segment(u, v, 0.24, 0.50, 0.44, 0.50);
                        let cov_s = ((r_line + aa * 0.5 - d_stem) / aa).clamp(0.0, 1.0);
                        px_col = blend(
                            px_col,
                            [241. / 255., 242. / 255., 246. / 255., 1.0],
                            cov_s * tile_cov,
                        );

                        // Endpoint dots
                        let d_end_p = (u - 0.78).hypot(v - 0.30) - 0.085;
                        px_col = blend(
                            px_col,
                            [76. / 255., 194. / 255., 1.0, 1.0],
                            ((aa * 0.5 - d_end_p) / aa).clamp(0.0, 1.0) * tile_cov,
                        );
                        let d_hub = (u - 0.44).hypot(v - 0.50) - 0.082;
                        px_col = blend(
                            px_col,
                            [76. / 255., 194. / 255., 1.0, 1.0],
                            ((aa * 0.5 - d_hub) / aa).clamp(0.0, 1.0) * tile_cov,
                        );

                        // Bottom-right live status indicator dot with dark halo cutout
                        let d_badge = (u - 0.80).hypot(v - 0.80);
                        let halo_cov = ((0.18 + aa * 0.5 - d_badge) / aa).clamp(0.0, 1.0);
                        px_col = blend(px_col, [21. / 255., 24. / 255., 30. / 255., 1.0], halo_cov);
                        let dot_cov = ((0.125 + aa * 0.5 - d_badge) / aa).clamp(0.0, 1.0);
                        px_col = blend(px_col, status_color, dot_cov);

                        acc[0] += px_col[0];
                        acc[1] += px_col[1];
                        acc[2] += px_col[2];
                        acc[3] += px_col[3];
                    }
                }
                let r = ((acc[0] / samples) * 255.0).round().clamp(0.0, 255.0) as u8;
                let g = ((acc[1] / samples) * 255.0).round().clamp(0.0, 255.0) as u8;
                let b = ((acc[2] / samples) * 255.0).round().clamp(0.0, 255.0) as u8;
                let a = ((acc[3] / samples) * 255.0).round().clamp(0.0, 255.0) as u8;
                let idx = (y * size + x) * 4;
                xor_mask[idx] = b;
                xor_mask[idx + 1] = g;
                xor_mask[idx + 2] = r;
                xor_mask[idx + 3] = a;
                if a < 16 {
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
                        let taskbar_created =
                            RegisterWindowMessageW(wide(TASKBAR_CREATED).as_ptr());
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

        pub(crate) fn update_status(&self, status: TrayStatus) {
            let code = match status {
                TrayStatus::Running => 1,
                TrayStatus::Degraded => 2,
                TrayStatus::Idle => 0,
            };
            // SAFETY: updates the tray glyph indicator badge on the tray worker thread.
            unsafe { PostMessageW(self.hwnd as HWND, TRAY_STATUS, code, 0) };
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
    use super::{TrayEvent, TrayLabels, TrayStatus};
    use std::path::Path;
    use std::sync::mpsc;

    pub(crate) struct TrayHandle;

    impl TrayHandle {
        pub(crate) fn spawn(_: TrayLabels, _: String) -> Option<(Self, mpsc::Receiver<TrayEvent>)> {
            None
        }
        pub(crate) fn update_labels(&self, _: TrayLabels) {}
        pub(crate) fn update_status(&self, _: TrayStatus) {}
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
        assert!(tag_a1.starts_with("ProxyFilterTray-"));
        assert!(!tag_a1.contains(dir_a.path().to_str().unwrap()));
    }

    #[cfg(windows)]
    #[test]
    fn tray_icon_renders_valid_hicons_across_dpi_sizes() {
        for size in [16usize, 20, 24, 32] {
            for status in [
                super::TrayStatus::Running,
                super::TrayStatus::Idle,
                super::TrayStatus::Degraded,
            ] {
                let icon = super::imp::build_icon(size, status);
                assert!(!icon.is_null(), "size={size}");
                unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon(icon);
                }
            }
        }
    }
}
