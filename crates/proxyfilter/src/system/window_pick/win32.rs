//! Windows: `WindowFromPoint`, as task managers do it. GPUI captures the
//! mouse on press, so the release reaches it wherever the pointer is.
use super::{Frame, PickedWindow, Under};
use std::ptr::{null, null_mut};
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows_sys::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, HBRUSH};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON, VK_RBUTTON,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, EnumChildWindows, GetAncestor, GetClassNameW,
    GetCursorPos, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, RegisterClassW, SetLayeredWindowAttributes, SetWindowPos, ShowWindow,
    UnregisterClassW, WindowFromPoint, GA_ROOT, GWL_EXSTYLE, HWND_BOTTOM, HWND_NOTOPMOST,
    HWND_TOPMOST, LWA_ALPHA, SM_SWAPBUTTON, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
    SW_HIDE, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

pub(super) struct Finder {
    app: HWND,
    class: Vec<u16>,
    brush: HBRUSH,
    strips: [HWND; 4],
    was_topmost: bool,
    lowered: bool,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn read_text(read: impl FnOnce(*mut u16, i32) -> i32) -> String {
    let mut buffer = [0u16; 512];
    let len = read(buffer.as_mut_ptr(), buffer.len() as i32).max(0) as usize;
    String::from_utf16_lossy(&buffer[..len.min(buffer.len())])
}

fn owner(window: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: a stale window handle leaves `pid` at zero.
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
    pid
}

struct Guest {
    host: u32,
    found: u32,
}

unsafe extern "system" fn find_guest(child: HWND, state: LPARAM) -> BOOL {
    // SAFETY: `state` is the `Guest` the synchronous enumeration was given.
    let guest = unsafe { &mut *(state as *mut Guest) };
    let pid = owner(child);
    if pid != 0 && pid != guest.host {
        guest.found = pid;
        return 0;
    }
    1
}

/// Store apps are drawn inside a frame that belongs to
/// `ApplicationFrameHost.exe`; the app itself owns a child window.
fn real_owner(root: HWND, class: &str) -> u32 {
    let host = owner(root);
    if class != "ApplicationFrameWindow" {
        return host;
    }
    let mut guest = Guest { host, found: 0 };
    // SAFETY: the callback only runs during this call, while `guest` lives.
    unsafe {
        EnumChildWindows(
            root,
            Some(find_guest),
            std::ptr::addr_of_mut!(guest) as LPARAM,
        )
    };
    if guest.found == 0 {
        host
    } else {
        guest.found
    }
}

/// The visible bounds; `GetWindowRect` includes invisible resize borders.
fn frame_of(window: HWND) -> Option<Frame> {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: `rect` is a RECT of the stated size and outlives both calls.
    let ok = unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            std::ptr::addr_of_mut!(rect).cast(),
            std::mem::size_of::<RECT>() as u32,
        ) == 0
            || GetWindowRect(window, &mut rect) != 0
    };
    ok.then(|| Frame {
        x: rect.left,
        y: rect.top,
        width: rect.right - rect.left,
        height: rect.bottom - rect.top,
    })
}

impl Finder {
    pub(super) fn begin(app: isize, accent: u32) -> Option<Self> {
        let app = app as HWND;
        // SAFETY: plain window creation on the UI thread, whose message loop
        // serves these windows until `drop` destroys them.
        unsafe {
            let instance = GetModuleHandleW(null());
            // COLORREF is 0x00BBGGRR.
            let brush = CreateSolidBrush(
                ((accent & 0xff) << 16) | (accent & 0xff00) | ((accent >> 16) & 0xff),
            );
            if brush.is_null() {
                return None;
            }
            // The brush belongs to the class, so each drag registers its own.
            let class = wide(&format!("ProxyFilterWindowMark{}", brush as usize));
            let mut finder = Self {
                app,
                class,
                brush,
                strips: [null_mut(); 4],
                was_topmost: GetWindowLongPtrW(app, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0,
                lowered: false,
            };
            let mut description: WNDCLASSW = std::mem::zeroed();
            description.lpfnWndProc = Some(DefWindowProcW);
            description.hInstance = instance;
            description.hbrBackground = brush;
            description.lpszClassName = finder.class.as_ptr();
            if RegisterClassW(&description) == 0 {
                return None;
            }
            for strip in &mut finder.strips {
                // Transparent to the mouse: `WindowFromPoint` looks through it.
                *strip = CreateWindowExW(
                    WS_EX_LAYERED
                        | WS_EX_TRANSPARENT
                        | WS_EX_TOOLWINDOW
                        | WS_EX_NOACTIVATE
                        | WS_EX_TOPMOST,
                    finder.class.as_ptr(),
                    null(),
                    WS_POPUP,
                    0,
                    0,
                    1,
                    1,
                    null_mut(),
                    null_mut(),
                    instance,
                    null(),
                );
                if strip.is_null() {
                    return None;
                }
                SetLayeredWindowAttributes(*strip, 0, 255, LWA_ALPHA);
            }
            Some(finder)
        }
    }

    pub(super) fn pointer(&self) -> Option<(i32, i32)> {
        let mut at = POINT { x: 0, y: 0 };
        // SAFETY: `at` outlives the call.
        (unsafe { GetCursorPos(&mut at) } != 0).then_some((at.x, at.y))
    }

    pub(super) fn button_held(&self) -> bool {
        // SAFETY: both calls only read global input state. The key state is
        // physical, so left-handed setups press the other button.
        unsafe {
            let key = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
                VK_RBUTTON
            } else {
                VK_LBUTTON
            };
            GetAsyncKeyState(key.into()) < 0
        }
    }

    pub(super) fn escape_pressed(&self) -> bool {
        // SAFETY: only reads global input state.
        unsafe { GetAsyncKeyState(VK_ESCAPE.into()) < 0 }
    }

    pub(super) fn step_back(&mut self) {
        // SAFETY: a stale handle makes the call fail without side effects.
        unsafe {
            SetWindowPos(
                self.app,
                HWND_BOTTOM,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        };
        self.lowered = true;
    }

    pub(super) fn under_pointer(&self) -> Under {
        let Some((x, y)) = self.pointer() else {
            return Under::Nothing;
        };
        // SAFETY: these calls accept any handle, including null and stale ones.
        let root = unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) };
        if root.is_null() {
            return Under::Nothing;
        }
        // SAFETY: the buffer is valid for the length passed with it.
        let class = read_text(|buffer, len| unsafe { GetClassNameW(root, buffer, len) });
        if matches!(class.as_str(), "Progman" | "WorkerW") {
            return Under::Nothing;
        }
        let pid = real_owner(root, &class);
        if pid == 0 {
            return Under::Nothing;
        }
        if pid == std::process::id() {
            return Under::Own;
        }
        let Some(frame) = frame_of(root) else {
            return Under::Nothing;
        };
        Under::Window(PickedWindow {
            pid,
            // SAFETY: as above. For other processes this reads the stored
            // caption and never waits for a hung window.
            title: read_text(|buffer, len| unsafe { GetWindowTextW(root, buffer, len) }),
            frame,
        })
    }

    pub(super) fn draw(&mut self, strips: Option<[Frame; 4]>) {
        // SAFETY: the strips belong to this thread and live until `drop`.
        unsafe {
            match strips {
                Some(frames) => {
                    for (strip, frame) in self.strips.iter().zip(frames) {
                        SetWindowPos(
                            *strip,
                            HWND_TOPMOST,
                            frame.x,
                            frame.y,
                            frame.width,
                            frame.height,
                            SWP_NOACTIVATE | SWP_SHOWWINDOW,
                        );
                    }
                }
                None => {
                    for strip in self.strips {
                        ShowWindow(strip, SW_HIDE);
                    }
                }
            }
        }
    }
}

impl Drop for Finder {
    fn drop(&mut self) {
        // SAFETY: destroys only what `begin` created; null handles are ignored.
        unsafe {
            for strip in self.strips {
                if !strip.is_null() {
                    DestroyWindow(strip);
                }
            }
            UnregisterClassW(self.class.as_ptr(), GetModuleHandleW(null()));
            DeleteObject(self.brush);
            if self.lowered {
                // Stepping back did not take the focus, so asking for the
                // foreground alone leaves the window where it is, behind the
                // others. A pass through the topmost band raises it; a window
                // that was pinned there stays.
                let order = |after| {
                    SetWindowPos(
                        self.app,
                        after,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    )
                };
                order(HWND_TOPMOST);
                if !self.was_topmost {
                    order(HWND_NOTOPMOST);
                }
                crate::system::show_hwnd(self.app as isize);
            }
        }
    }
}
