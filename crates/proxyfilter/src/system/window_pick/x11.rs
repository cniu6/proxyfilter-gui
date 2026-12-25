//! X11: walk down from the root to the client window under the pointer.
//!
//! GPUI's window keeps the implicit pointer grab of the pressed button, so
//! motion and release still reach it; `QueryPointer` reports the real window.
use super::{Frame, PickedWindow, Under};
use x11rb::connection::Connection;
use x11rb::protocol::res::{ClientIdMask, ClientIdSpec, ConnectionExt as _};
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ClipOrdering, ConfigureWindowAux, ConnectionExt, CreateWindowAux, KeyButMask,
    StackMode, Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;

/// How deep to look below a window manager's frame for the client window.
const MAX_DEPTH: usize = 5;

struct Atoms {
    wm_state: Atom,
    net_wm_pid: Atom,
    net_wm_name: Atom,
    utf8: Atom,
    window_type: Atom,
    type_desktop: Atom,
    gtk_extents: Atom,
}

pub(super) struct Finder {
    conn: RustConnection,
    root: Window,
    atoms: Atoms,
    app: Window,
    strips: [Window; 4],
    shown: bool,
    lowered: bool,
    escape: Option<u8>,
}

const XK_ESCAPE: u32 = 0xff1b;

/// The physical key that types Escape in the current keyboard layout.
fn escape_key(conn: &RustConnection) -> Option<u8> {
    let (first, last) = (conn.setup().min_keycode, conn.setup().max_keycode);
    let map = conn
        .get_keyboard_mapping(first, last.checked_sub(first)?.saturating_add(1))
        .ok()?
        .reply()
        .ok()?;
    let row = map
        .keysyms
        .chunks(usize::from(map.keysyms_per_keycode).max(1))
        .position(|syms| syms.contains(&XK_ESCAPE))?;
    first.checked_add(u8::try_from(row).ok()?)
}

fn atom(conn: &RustConnection, name: &str) -> Option<Atom> {
    Some(
        conn.intern_atom(false, name.as_bytes())
            .ok()?
            .reply()
            .ok()?
            .atom,
    )
}

impl Finder {
    pub(super) fn begin(app: isize, accent: u32) -> Option<Self> {
        let (conn, screen) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots.get(screen)?.root;
        let atoms = Atoms {
            wm_state: atom(&conn, "WM_STATE")?,
            net_wm_pid: atom(&conn, "_NET_WM_PID")?,
            net_wm_name: atom(&conn, "_NET_WM_NAME")?,
            utf8: atom(&conn, "UTF8_STRING")?,
            window_type: atom(&conn, "_NET_WM_WINDOW_TYPE")?,
            type_desktop: atom(&conn, "_NET_WM_WINDOW_TYPE_DESKTOP")?,
            gtk_extents: atom(&conn, "_GTK_FRAME_EXTENTS")?,
        };
        let mut strips = [0; 4];
        for strip in &mut strips {
            let id = conn.generate_id().ok()?;
            // Override-redirect: no window manager frame, focus or taskbar entry.
            conn.create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                id,
                root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_OUTPUT,
                x11rb::COPY_FROM_PARENT,
                &CreateWindowAux::new()
                    .override_redirect(1)
                    .background_pixel(accent & 0x00ff_ffff),
            )
            .ok()?;
            // An empty input shape: the pointer sees through the strip.
            let _ = conn.shape_rectangles(
                shape::SO::SET,
                shape::SK::INPUT,
                ClipOrdering::UNSORTED,
                id,
                0,
                0,
                &[],
            );
            *strip = id;
        }
        let _ = conn.res_query_version(1, 2);
        conn.flush().ok()?;
        let escape = escape_key(&conn);
        Some(Self {
            conn,
            root,
            atoms,
            app: app as Window,
            strips,
            shown: false,
            lowered: false,
            escape,
        })
    }

    pub(super) fn pointer(&self) -> Option<(i32, i32)> {
        let at = self.conn.query_pointer(self.root).ok()?.reply().ok()?;
        Some((at.root_x.into(), at.root_y.into()))
    }

    pub(super) fn button_held(&self) -> bool {
        self.conn
            .query_pointer(self.root)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|at| at.mask.contains(KeyButMask::BUTTON1))
    }

    pub(super) fn escape_pressed(&self) -> bool {
        let Some(key) = self.escape else { return false };
        self.conn
            .query_keymap()
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|keys| keys.keys[usize::from(key / 8)] & (1 << (key % 8)) != 0)
    }

    pub(super) fn step_back(&mut self) {
        let _ = self.conn.configure_window(
            self.app,
            &ConfigureWindowAux::new().stack_mode(StackMode::BELOW),
        );
        let _ = self.conn.flush();
        self.lowered = true;
    }

    fn child_under_pointer(&self, window: Window) -> Option<Window> {
        let child = self.conn.query_pointer(window).ok()?.reply().ok()?.child;
        (child != x11rb::NONE).then_some(child)
    }

    fn has_property(&self, window: Window, name: Atom) -> bool {
        self.conn
            .get_property(false, window, name, AtomEnum::ANY, 0, 0)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|reply| reply.type_ != x11rb::NONE)
    }

    fn words(&self, window: Window, name: Atom) -> Vec<u32> {
        self.conn
            .get_property(false, window, name, AtomEnum::ANY, 0, 16)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .and_then(|reply| reply.value32().map(Iterator::collect))
            .unwrap_or_default()
    }

    /// The window an application created, below the frame its window manager
    /// put around it. Window managers mark it with `WM_STATE` (ICCCM 4.1.3.1).
    fn client_of(&self, top: Window) -> Option<Window> {
        let mut at = Some(top);
        for _ in 0..MAX_DEPTH {
            let Some(window) = at else { break };
            if self.has_property(window, self.atoms.wm_state) {
                return Some(window);
            }
            at = self.child_under_pointer(window);
        }
        // The pointer may be on the frame itself, beside the client.
        let mut level = vec![top];
        for _ in 0..MAX_DEPTH {
            let mut next = Vec::new();
            for window in level {
                if self.has_property(window, self.atoms.wm_state) {
                    return Some(window);
                }
                if let Some(tree) = self
                    .conn
                    .query_tree(window)
                    .ok()
                    .and_then(|cookie| cookie.reply().ok())
                {
                    next.extend(tree.children);
                }
            }
            level = next;
        }
        None
    }

    /// The X server knows which local process is on the other end of a
    /// client's connection. `_NET_WM_PID` is only what the client claims, and
    /// a sandboxed one claims its number inside the sandbox.
    fn owner(&self, window: Window) -> Option<u32> {
        let from_server = self
            .conn
            .res_query_client_ids(&[ClientIdSpec {
                client: window,
                mask: ClientIdMask::LOCAL_CLIENT_PID,
            }])
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .and_then(|reply| reply.ids.iter().find_map(|id| id.value.first().copied()));
        from_server
            .or_else(|| {
                self.is_local(window)
                    .then(|| self.words(window, self.atoms.net_wm_pid).first().copied())
                    .flatten()
            })
            .filter(|pid| *pid != 0)
    }

    /// A PID from another machine (`ssh -X`) would name an unrelated process.
    fn is_local(&self, window: Window) -> bool {
        let machine = self.text(
            window,
            AtomEnum::WM_CLIENT_MACHINE.into(),
            AtomEnum::ANY.into(),
        );
        let host = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
        !machine.is_empty() && machine == host.trim()
    }

    fn text(&self, window: Window, name: Atom, kind: Atom) -> String {
        self.conn
            .get_property(false, window, name, kind, 0, 256)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map(|reply| String::from_utf8_lossy(&reply.value).trim().to_owned())
            .unwrap_or_default()
    }

    fn title(&self, window: Window) -> String {
        let title = self.text(window, self.atoms.net_wm_name, self.atoms.utf8);
        if title.is_empty() {
            self.text(window, AtomEnum::WM_NAME.into(), AtomEnum::ANY.into())
        } else {
            title
        }
    }

    fn frame(&self, top: Window, client: Window) -> Option<Frame> {
        let at = self.conn.get_geometry(top).ok()?.reply().ok()?;
        let border = i32::from(at.border_width) * 2;
        let mut frame = Frame {
            x: at.x.into(),
            y: at.y.into(),
            width: i32::from(at.width) + border,
            height: i32::from(at.height) + border,
        };
        // Client-side decorated windows include their shadow.
        if let [left, right, above, below] = self.words(client, self.atoms.gtk_extents)[..] {
            let [left, right, above, below] = [left, right, above, below].map(|v| v as i32);
            if left + right < frame.width && above + below < frame.height {
                frame.x += left;
                frame.y += above;
                frame.width -= left + right;
                frame.height -= above + below;
            }
        }
        Some(frame)
    }

    pub(super) fn under_pointer(&self) -> Under {
        let Some(top) = self.child_under_pointer(self.root) else {
            return Under::Nothing;
        };
        // Menus and tooltips have no client window below them; use their own.
        let client = self.client_of(top).unwrap_or(top);
        if self
            .words(client, self.atoms.window_type)
            .contains(&self.atoms.type_desktop)
        {
            return Under::Nothing;
        }
        let Some(pid) = self.owner(client) else {
            return Under::Nothing;
        };
        if pid == std::process::id() {
            return Under::Own;
        }
        let Some(frame) = self.frame(top, client) else {
            return Under::Nothing;
        };
        Under::Window(PickedWindow {
            pid,
            title: self.title(client),
            frame,
        })
    }

    pub(super) fn draw(&mut self, strips: Option<[Frame; 4]>) {
        match strips {
            Some(frames) => {
                for (id, frame) in self.strips.iter().zip(frames) {
                    let _ = self.conn.configure_window(
                        *id,
                        &ConfigureWindowAux::new()
                            .x(frame.x)
                            .y(frame.y)
                            .width(frame.width.max(1) as u32)
                            .height(frame.height.max(1) as u32)
                            .stack_mode(StackMode::ABOVE),
                    );
                    let _ = self.conn.map_window(*id);
                }
                self.shown = true;
            }
            None if self.shown => {
                for id in self.strips {
                    let _ = self.conn.unmap_window(id);
                }
                self.shown = false;
            }
            None => {}
        }
        let _ = self.conn.flush();
    }
}

impl Drop for Finder {
    fn drop(&mut self) {
        for id in self.strips {
            let _ = self.conn.destroy_window(id);
        }
        // Wait for the server before this short-lived connection closes.
        if let Ok(cookie) = self.conn.get_input_focus() {
            let _ = cookie.reply();
        }
        if self.lowered {
            // Stepping back kept the focus, and a window manager may ignore a
            // request to activate the window that already has it.
            let _ = self.conn.configure_window(
                self.app,
                &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
            );
            let _ = self.conn.flush();
            crate::system::show_hwnd(self.app as isize);
        }
    }
}
