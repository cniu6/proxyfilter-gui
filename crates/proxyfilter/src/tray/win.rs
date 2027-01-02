//! Win32 tray worker: a hidden message window owns the notification icon on a
//! dedicated thread, so shell stalls never reach the GPUI render loop.
use super::{glyph, TrayEvent, TrayLabels, TrayStatus};
use std::cell::RefCell;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE,
    REG_DWORD,
};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_WARNING, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, AppendMenuW, ChangeWindowMessageFilterEx, CreateIcon,
    CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow,
    DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW, GetSystemMetrics,
    GetWindowThreadProcessId, PostMessageW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SetForegroundWindow, TrackPopupMenuEx, TranslateMessage, HICON,
    MF_SEPARATOR, MF_STRING, MSG, MSGFLT_ALLOW, SM_CXSMICON, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    TPM_RIGHTBUTTON, WM_APP, WM_CANCELMODE, WM_COMMAND, WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONUP,
    WM_NULL, WM_RBUTTONUP, WM_SETTINGCHANGE, WNDCLASSW,
};

const TRAY_CALLBACK: u32 = WM_APP + 1;
const TRAY_REFRESH: u32 = WM_APP + 2;
const TRAY_CLOSE: u32 = WM_APP + 3;
const TRAY_WAKE: u32 = WM_APP + 4;
const TRAY_STATUS: u32 = WM_APP + 5;
const TRAY_BALLOON: u32 = WM_APP + 7;
const CMD_OPEN: usize = 1001;
const CMD_HIDE: usize = 1002;
const CMD_EXIT: usize = 1003;
const CMD_RESTART_GUI: usize = 1004;
use crate::quit::{TRAY_CLASS as CLASS_NAME, TRAY_QUIT};
const APP_TITLE: &str = "ProxyFilterGUI";
const TASKBAR_CREATED: &str = "TaskbarCreated";
const PERSONALIZE_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
const SYSTEM_USES_LIGHT_THEME: &str = "SystemUsesLightTheme";
const APPS_USE_LIGHT_THEME: &str = "AppsUseLightTheme";

struct Context {
    events: mpsc::Sender<TrayEvent>,
    labels: Arc<Mutex<TrayLabels>>,
    tip_override: Arc<Mutex<Option<String>>>,
    balloon: Arc<Mutex<Option<(String, String)>>>,
    icon_added: Arc<AtomicBool>,
    status: TrayStatus,
    dark_bar: bool,
    icon: HICON,
    size: usize,
    taskbar_created: u32,
}

fn current_tip(ctx: &Context) -> String {
    if let Ok(over) = ctx.tip_override.lock() {
        if let Some(tip) = over.as_ref() {
            return tip.clone();
        }
    }
    ctx.labels
        .lock()
        .map(|l| l.tip.to_owned())
        .unwrap_or_else(|_| APP_TITLE.to_owned())
}

fn parse_system_uses_light_theme(reg_type: u32, bytes: &[u8]) -> Option<bool> {
    if reg_type != REG_DWORD || bytes.len() != 4 {
        return None;
    }
    let light = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    Some(light == 0)
}

/// Detect whether the Windows taskbar uses a dark theme (`SystemUsesLightTheme == 0`).
/// Defaults to `true` on older Windows builds without the value (dark taskbar).
fn system_taskbar_is_dark() -> bool {
    personalize_is_dark(SYSTEM_USES_LIGHT_THEME, true)
}

fn personalize_is_dark(value: &str, default: bool) -> bool {
    let mut key: HKEY = std::ptr::null_mut();
    let path = wide(PERSONALIZE_KEY);
    // SAFETY: `path` is NUL-terminated and `key` is a valid out pointer.
    let opened = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            path.as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut key,
        )
    };
    if opened != 0 || key.is_null() {
        return default;
    }
    let name = wide(value);
    let mut reg_type = 0u32;
    let mut buf = [0u8; 4];
    let mut size = buf.len() as u32;
    // SAFETY: `key` came from `RegOpenKeyExW`, `name` is NUL-terminated, and
    // `buf`/`size` match the 4-byte DWORD output buffer.
    let status = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null(),
            &mut reg_type,
            buf.as_mut_ptr(),
            &mut size,
        )
    };
    // SAFETY: `key` is closed exactly once before returning.
    unsafe { RegCloseKey(key) };
    if status != 0 {
        return default;
    }
    parse_system_uses_light_theme(reg_type, &buf[..(size as usize).min(buf.len())])
        .unwrap_or(default)
}

/// Win32 popup menus stay light unless the process opts in through two
/// `uxtheme.dll` exports that have ordinals but no names (Windows 10 1903+).
/// `dark` is forced either way, because the tray sits on the taskbar, whose
/// theme Windows lets differ from the app theme the default mode would follow.
fn load_uxtheme_menu_fns() -> Option<(
    unsafe extern "system" fn(i32) -> i32,
    unsafe extern "system" fn(),
)> {
    const SET_PREFERRED_APP_MODE: usize = 135;
    const FLUSH_MENU_THEMES: usize = 136;
    let mut out = None;
    let library = wide("uxtheme.dll");
    // SAFETY: loads a system library from System32 once per process.
    let module = unsafe {
        LoadLibraryExW(
            library.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    };
    if !module.is_null() {
        // SAFETY: from build 18362 these ordinals are `SetPreferredAppMode(i32) -> i32`
        // and `FlushMenuThemes()`; both take plain values and keep no pointers.
        unsafe {
            let set = GetProcAddress(module, SET_PREFERRED_APP_MODE as *const u8);
            let flush = GetProcAddress(module, FLUSH_MENU_THEMES as *const u8);
            if let (Some(set), Some(flush)) = (set, flush) {
                let set: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set);
                let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
                out = Some((set, flush));
            }
        }
    }
    out
}

fn theme_popup_menus(dark: bool) {
    const FORCE_DARK: i32 = 2;
    const FORCE_LIGHT: i32 = 3;
    type ThemeFns = (
        unsafe extern "system" fn(i32) -> i32,
        unsafe extern "system" fn(),
    );
    static FNS: std::sync::OnceLock<Option<ThemeFns>> = std::sync::OnceLock::new();
    // The browser-window version only runs on Windows too old for dark menus.
    #[cfg(not(feature = "desktop"))]
    let build: Option<u32> = None;
    #[cfg(feature = "desktop")]
    let build = crate::ui::appearance::os_build();
    if build.is_none_or(|build| build < 18362) {
        return;
    }
    if let Some((set, flush)) = FNS.get_or_init(load_uxtheme_menu_fns) {
        // SAFETY: validated build >= 18362 System32 uxtheme ordinal exports.
        unsafe {
            set(if dark { FORCE_DARK } else { FORCE_LIGHT });
            flush();
        }
    }
}

fn is_immersive_color_set(lparam: LPARAM) -> bool {
    if lparam == 0 {
        return true;
    }
    if !(lparam as usize).is_multiple_of(std::mem::align_of::<u16>()) {
        return false;
    }
    let ptr = lparam as *const u16;
    let mut len = 0usize;
    while len < 64 {
        // SAFETY: `WM_SETTINGCHANGE` delivers a NUL-terminated UTF-16 string in `lparam`.
        if unsafe { *ptr.add(len) } == 0 {
            break;
        }
        len += 1;
    }
    // SAFETY: slice covers only characters before the terminating NUL (bounded to 64).
    let name = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(ptr, len) });
    name.eq_ignore_ascii_case("ImmersiveColorSet")
}

fn sync_context_icon(ctx: &mut Context, status: TrayStatus, dark_bar: bool) -> bool {
    let sm = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16) as usize;
    if ctx.status == status && ctx.dark_bar == dark_bar && ctx.size == sm {
        return false;
    }
    ctx.status = status;
    ctx.dark_bar = dark_bar;
    ctx.size = sm;
    let old = ctx.icon;
    let new_icon = build_icon(ctx.size, status, dark_bar);
    if !new_icon.is_null() {
        ctx.icon = new_icon;
        if !old.is_null() {
            unsafe { DestroyIcon(old) };
        }
    }
    true
}

thread_local! {
    static CTX: RefCell<Option<Context>> = const { RefCell::new(None) };
}

use crate::wide;

fn fill_utf16_z(buf: &mut [u16], text: &str) {
    buf.fill(0);
    let max_units = buf.len().saturating_sub(1);
    for (dst, ch) in buf.iter_mut().take(max_units).zip(text.encode_utf16()) {
        *dst = ch;
    }
    // Never leave an unpaired UTF-16 high surrogate at the truncation boundary.
    if max_units > 0 && (0xD800..=0xDBFF).contains(&buf[max_units - 1]) {
        buf[max_units - 1] = 0;
    }
}

fn fill_tip(buf: &mut [u16; 128], text: &str) {
    fill_utf16_z(buf, text);
}

fn info_title_of(text: &str) -> [u16; 64] {
    let mut buf = [0u16; 64];
    fill_utf16_z(&mut buf, text);
    buf
}

fn info_body_of(text: &str) -> [u16; 256] {
    let mut buf = [0u16; 256];
    fill_utf16_z(&mut buf, text);
    buf
}

/// The tip as the structure holds it. On 32-bit Windows the structure is packed,
/// so its field is assigned rather than borrowed.
fn tip_of(text: &str) -> [u16; 128] {
    let mut tip = [0u16; 128];
    fill_tip(&mut tip, text);
    tip
}

unsafe fn push_balloon(hwnd: HWND, title: &str, body: &str, icon_added: &AtomicBool) {
    if !icon_added.load(Ordering::Acquire) {
        return;
    }
    let mut notify = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_WARNING,
        ..Default::default()
    };
    notify.szInfoTitle = info_title_of(title);
    notify.szInfo = info_body_of(body);
    let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &notify) };
}

unsafe fn push_notify_icon(hwnd: HWND, tip: &str, icon: HICON, icon_added: &AtomicBool) {
    if icon_added.load(Ordering::Acquire) {
        let mut modify = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_TIP | NIF_ICON,
            hIcon: icon,
            ..Default::default()
        };
        modify.szTip = tip_of(tip);
        if unsafe { Shell_NotifyIconW(NIM_MODIFY, &modify) } != 0 {
            return;
        }
    }
    let mut add = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: TRAY_CALLBACK,
        hIcon: icon,
        ..Default::default()
    };
    add.szTip = tip_of(tip);
    let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &add) } != 0;
    icon_added.store(ok, Ordering::Release);
}

/// Wrap the shared glyph bitmap as a Win32 `HICON` at the shell's small-icon size.
fn build_icon(size: usize, status: TrayStatus, dark_bar: bool) -> HICON {
    let size = size.clamp(16, 48);
    let rgba = glyph::render_tone(size, status, dark_bar);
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
    // Read on every open, so a theme switch needs no restart. Dark when either
    // the taskbar or apps are dark.
    theme_popup_menus(system_taskbar_is_dark() || personalize_is_dark(APPS_USE_LIGHT_THEME, false));
    // SAFETY: `hwnd` belongs to the tray thread; cursor position guides popup anchor.
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        let open = wide(labels.open);
        let hide = wide(labels.hide);
        let restart_gui = wide(labels.restart_gui);
        let exit = wide(labels.exit);
        AppendMenuW(menu, MF_STRING, CMD_OPEN, open.as_ptr());
        if !labels.hide.is_empty() {
            AppendMenuW(menu, MF_STRING, CMD_HIDE, hide.as_ptr());
        }
        if !labels.restart_gui.is_empty() {
            AppendMenuW(menu, MF_STRING, CMD_RESTART_GUI, restart_gui.as_ptr());
        }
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
            let dark_bar = system_taskbar_is_dark();
            let state = CTX.with(|c| {
                let mut guard = c.borrow_mut();
                guard.as_mut().map(|ctx| {
                    sync_context_icon(ctx, ctx.status, dark_bar);
                    (current_tip(ctx), ctx.icon, Arc::clone(&ctx.icon_added))
                })
            });
            if let Some((tip, icon, icon_added)) = state {
                unsafe { push_notify_icon(hwnd, &tip, icon, &icon_added) };
            }
            0
        }
        TRAY_BALLOON => {
            let payload = CTX.with(|c| {
                c.borrow().as_ref().and_then(|ctx| {
                    let item = ctx.balloon.lock().ok()?.take()?;
                    Some((item.0, item.1, Arc::clone(&ctx.icon_added)))
                })
            });
            if let Some((title, body, icon_added)) = payload {
                unsafe { push_balloon(hwnd, &title, &body, &icon_added) };
            }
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
            let dark_bar = system_taskbar_is_dark();
            let updated = CTX.with(|c| {
                let mut guard = c.borrow_mut();
                let ctx = guard.as_mut()?;
                let changed = sync_context_icon(ctx, next, dark_bar);
                if !changed && ctx.icon_added.load(Ordering::Acquire) {
                    return None;
                }
                Some((current_tip(ctx), ctx.icon, Arc::clone(&ctx.icon_added)))
            });
            if let Some((tip, icon, icon_added)) = updated {
                unsafe { push_notify_icon(hwnd, &tip, icon, &icon_added) };
            }
            0
        }
        WM_SETTINGCHANGE => {
            if is_immersive_color_set(lparam) {
                let dark_bar = system_taskbar_is_dark();
                let updated = CTX.with(|c| {
                    let mut guard = c.borrow_mut();
                    let ctx = guard.as_mut()?;
                    let changed = sync_context_icon(ctx, ctx.status, dark_bar);
                    if !changed && ctx.icon_added.load(Ordering::Acquire) {
                        return None;
                    }
                    Some((current_tip(ctx), ctx.icon, Arc::clone(&ctx.icon_added)))
                });
                if let Some((tip, icon, icon_added)) = updated {
                    unsafe { push_notify_icon(hwnd, &tip, icon, &icon_added) };
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        TRAY_QUIT => {
            CTX.with(|c| {
                if let Some(ctx) = c.borrow().as_ref() {
                    let _ = ctx.events.send(TrayEvent::Exit);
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
                CMD_OPEN => Some(TrayEvent::Show(None)),
                CMD_HIDE => Some(TrayEvent::Hide),
                CMD_RESTART_GUI => Some(TrayEvent::RestartGui),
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
                let mut guard = c.borrow_mut();
                guard.as_mut().and_then(|ctx| {
                    (ctx.taskbar_created != 0 && msg == ctx.taskbar_created).then(|| {
                        let dark_bar = system_taskbar_is_dark();
                        sync_context_icon(ctx, ctx.status, dark_bar);
                        ctx.icon_added.store(false, Ordering::Release);
                        (current_tip(ctx), ctx.icon, Arc::clone(&ctx.icon_added))
                    })
                })
            });
            if let Some((tip, icon, icon_added)) = restore {
                unsafe { push_notify_icon(hwnd, &tip, icon, &icon_added) };
                return 0;
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

pub(crate) struct TrayHandle {
    hwnd: isize,
    labels: Arc<Mutex<TrayLabels>>,
    tip_override: Arc<Mutex<Option<String>>>,
    balloon: Arc<Mutex<Option<(String, String)>>>,
    icon_added: Arc<AtomicBool>,
    done: Arc<(Mutex<bool>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

struct DoneSignal(Arc<(Mutex<bool>, Condvar)>);

impl Drop for DoneSignal {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.0;
        if let Ok(mut done) = lock.lock() {
            *done = true;
            cvar.notify_all();
        }
    }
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
        let tip_override = Arc::new(Mutex::new(None));
        let thread_tip_override = Arc::clone(&tip_override);
        let balloon = Arc::new(Mutex::new(None));
        let thread_balloon = Arc::clone(&balloon);
        let icon_added = Arc::new(AtomicBool::new(false));
        let thread_icon_added = Arc::clone(&icon_added);
        let done = Arc::new((Mutex::new(false), Condvar::new()));
        let thread_done = Arc::clone(&done);
        let thread = thread::Builder::new()
            .name("proxyfilter-tray".into())
            .spawn(move || {
                let _signal = DoneSignal(thread_done);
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
                    // An elevated instance would otherwise never hear a
                    // relaunch started without elevation (UIPI drops it).
                    ChangeWindowMessageFilterEx(
                        hwnd,
                        TRAY_WAKE,
                        MSGFLT_ALLOW,
                        std::ptr::null_mut(),
                    );
                    let sm = GetSystemMetrics(SM_CXSMICON).max(16) as usize;
                    let dark_bar = system_taskbar_is_dark();
                    let icon = build_icon(sm, TrayStatus::Idle, dark_bar);
                    let taskbar_created = RegisterWindowMessageW(wide(TASKBAR_CREATED).as_ptr());
                    if taskbar_created != 0 {
                        // Explorer runs at Medium integrity; allow its TaskbarCreated
                        // broadcast into an elevated High-integrity tray window.
                        ChangeWindowMessageFilterEx(
                            hwnd,
                            taskbar_created,
                            MSGFLT_ALLOW,
                            std::ptr::null_mut(),
                        );
                    }
                    CTX.with(|c| {
                        *c.borrow_mut() = Some(Context {
                            events: ev_tx,
                            labels: thread_labels,
                            tip_override: thread_tip_override,
                            balloon: thread_balloon,
                            icon_added: Arc::clone(&thread_icon_added),
                            status: TrayStatus::Idle,
                            dark_bar,
                            icon,
                            size: sm,
                            taskbar_created,
                        });
                    });
                    push_notify_icon(hwnd, initial.tip, icon, &thread_icon_added);
                    let _ = ready_tx.send(hwnd as isize);

                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                    // Defensive teardown if the message loop exited via WM_QUIT or error
                    // without running TRAY_CLOSE / WM_DESTROY.
                    let leftover = CTX.with(|c| c.borrow_mut().take());
                    if let Some(ctx) = leftover {
                        if ctx.icon_added.swap(false, Ordering::AcqRel) {
                            let data = NOTIFYICONDATAW {
                                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                                hWnd: hwnd,
                                uID: 1,
                                ..Default::default()
                            };
                            Shell_NotifyIconW(NIM_DELETE, &data);
                        }
                        if !ctx.icon.is_null() {
                            DestroyIcon(ctx.icon);
                        }
                        DestroyWindow(hwnd);
                    }
                }
            })
            .ok()?;
        let hwnd = ready_rx.recv().ok().filter(|h| *h != 0)?;
        Some(Self {
            hwnd,
            labels: shared_labels,
            tip_override,
            balloon,
            icon_added,
            done,
            thread: Some(thread),
        })
    }

    pub(crate) fn visual(&self) -> bool {
        self.icon_added.load(Ordering::Acquire)
    }

    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    pub(crate) fn wait_initial_visual(&self, _timeout: std::time::Duration) -> bool {
        self.visual()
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

    /// Override the tray tooltip temporarily (e.g. when the GUI hangs), or pass
    /// `None` to restore the default tooltip from `TrayLabels`.
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    pub(crate) fn set_tip(&self, tip: Option<&str>) {
        if let Ok(mut slot) = self.tip_override.lock() {
            *slot = tip.map(str::to_owned);
        }
        if self.hwnd != 0 {
            // SAFETY: asks the tray worker thread to refresh tooltip text.
            unsafe { PostMessageW(self.hwnd as HWND, TRAY_REFRESH, 0, 0) };
        }
    }

    /// Show a non-blocking warning notification balloon from the tray thread.
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    pub(crate) fn notify_balloon(&self, title: &str, body: &str) {
        if let Ok(mut slot) = self.balloon.lock() {
            *slot = Some((title.to_owned(), body.to_owned()));
        }
        if self.hwnd != 0 {
            // SAFETY: triggers balloon notification on the tray thread.
            unsafe { PostMessageW(self.hwnd as HWND, TRAY_BALLOON, 0, 0) };
        }
    }

    /// Re-sample `SystemUsesLightTheme` and redraw the tray glyph if the
    /// taskbar tone flipped (even when the engine status stayed the same).
    pub(crate) fn repaint(&self) {
        if self.hwnd != 0 {
            // SAFETY: asks the tray worker thread to re-evaluate taskbar tone and refresh the icon.
            unsafe { PostMessageW(self.hwnd as HWND, TRAY_REFRESH, 0, 0) };
        }
    }
}

fn finish_worker_thread(
    done: &(Mutex<bool>, Condvar),
    thread: &mut Option<JoinHandle<()>>,
    timeout: std::time::Duration,
) -> bool {
    let finished = {
        let (lock, cvar) = done;
        let deadline = std::time::Instant::now() + timeout;
        let mut guard = match lock.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        while !*guard {
            let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) else {
                break;
            };
            if left.is_zero() {
                break;
            }
            let (next, timed_out) = match cvar.wait_timeout(guard, left) {
                Ok(pair) => pair,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard = next;
            if timed_out.timed_out() {
                break;
            }
        }
        *guard
    };
    if finished {
        if let Some(worker) = thread.take() {
            let _ = worker.join();
        }
    }
    finished
}

impl Drop for TrayHandle {
    fn drop(&mut self) {
        if self.hwnd == 0 {
            return;
        }
        // Dismiss any open modal TrackPopupMenuEx before asking the thread to
        // close, then wait at most 2s so a stalled shell never deadlocks exit.
        let posted = unsafe {
            PostMessageW(self.hwnd as HWND, WM_CANCELMODE, 0, 0);
            PostMessageW(self.hwnd as HWND, TRAY_CLOSE, 0, 0) != 0
        };
        if !posted {
            return;
        }
        finish_worker_thread(
            &self.done,
            &mut self.thread,
            std::time::Duration::from_secs(2),
        );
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
        // The user just launched this process, so it may take the foreground;
        // hand that right to the instance that is about to show its window.
        let mut owner = 0u32;
        GetWindowThreadProcessId(hwnd, &mut owner);
        if owner != 0 {
            AllowSetForegroundWindow(owner);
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
                for dark_bar in [false, true] {
                    let icon = super::build_icon(size, status, dark_bar);
                    assert!(!icon.is_null(), "size={size} dark_bar={dark_bar}");
                    unsafe {
                        windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon(icon);
                    }
                }
            }
        }
    }

    #[test]
    fn parse_system_uses_light_theme_maps_dword_to_dark_bar() {
        use windows_sys::Win32::System::Registry::{REG_DWORD, REG_SZ};
        assert_eq!(
            super::parse_system_uses_light_theme(REG_DWORD, &0u32.to_le_bytes()),
            Some(true)
        );
        assert_eq!(
            super::parse_system_uses_light_theme(REG_DWORD, &1u32.to_le_bytes()),
            Some(false)
        );
        assert_eq!(
            super::parse_system_uses_light_theme(REG_SZ, &0u32.to_le_bytes()),
            None
        );
        assert_eq!(
            super::parse_system_uses_light_theme(REG_DWORD, &[0, 0]),
            None
        );
    }

    #[test]
    fn fill_tip_never_leaves_unpaired_utf16_high_surrogate() {
        let mut buf = [0u16; 128];
        // 126 BMP characters + 1 astral emoji (2 UTF-16 code units = 128 units total).
        // Because `szTip` reserves index 127 for trailing NUL, index 126 would otherwise
        // receive an unpaired high surrogate `0xD83C`.
        let text = format!("{}🌐", "a".repeat(126));
        super::fill_tip(&mut buf, &text);
        assert_eq!(buf[127], 0);
        let len = buf.iter().position(|&u| u == 0).unwrap_or(buf.len());
        let decoded = String::from_utf16(&buf[..len]).expect("szTip must remain valid UTF-16");
        assert_eq!(decoded, "a".repeat(126));
    }

    #[test]
    fn info_title_and_body_truncate_cleanly_at_surrogate_boundaries() {
        let title_text = format!("{}🌐", "t".repeat(62));
        let title = super::info_title_of(&title_text);
        assert_eq!(title[63], 0);
        let tlen = title.iter().position(|&u| u == 0).unwrap_or(title.len());
        assert_eq!(
            String::from_utf16(&title[..tlen]).expect("szInfoTitle must be valid UTF-16"),
            "t".repeat(62)
        );

        let body_text = format!("{}🌐", "b".repeat(254));
        let body = super::info_body_of(&body_text);
        assert_eq!(body[255], 0);
        let blen = body.iter().position(|&u| u == 0).unwrap_or(body.len());
        assert_eq!(
            String::from_utf16(&body[..blen]).expect("szInfo must be valid UTF-16"),
            "b".repeat(254)
        );
    }

    #[test]
    fn finish_worker_thread_joins_promptly_and_bounds_stalled_worker() {
        // (a) Worker sets DoneSignal promptly -> returns true and joins.
        let done = std::sync::Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
        let worker_done = std::sync::Arc::clone(&done);
        let mut worker = Some(std::thread::spawn(move || {
            let _signal = super::DoneSignal(worker_done);
        }));
        let started = std::time::Instant::now();
        assert!(super::finish_worker_thread(
            &done,
            &mut worker,
            std::time::Duration::from_secs(2),
        ));
        assert!(worker.is_none());
        assert!(started.elapsed() < std::time::Duration::from_millis(500));

        // (b) Stalled worker never sets DoneSignal -> returns false promptly after timeout.
        let stalled_done =
            std::sync::Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
        let release =
            std::sync::Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
        let release_worker = std::sync::Arc::clone(&release);
        let mut stalled = Some(std::thread::spawn(move || {
            let (lock, cvar) = &*release_worker;
            let mut guard = lock.lock().unwrap();
            while !*guard {
                guard = cvar.wait(guard).unwrap();
            }
        }));
        let stall_start = std::time::Instant::now();
        assert!(!super::finish_worker_thread(
            &stalled_done,
            &mut stalled,
            std::time::Duration::from_millis(100),
        ));
        assert!(stalled.is_some());
        assert!(stall_start.elapsed() < std::time::Duration::from_millis(500));
        // Clean up the test worker thread.
        {
            let (lock, cvar) = &*release;
            *lock.lock().unwrap() = true;
            cvar.notify_all();
        }
        stalled.take().unwrap().join().unwrap();
    }
}
