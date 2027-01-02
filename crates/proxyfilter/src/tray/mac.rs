//! macOS tray: a menu-bar status item owned by the AppKit main thread. Menu
//! actions and cross-process wake pings hop through one `mpsc` channel into
//! the same drain loop the Windows tray feeds. Relaunch wake uses a tiny unix
//! socket named by the per-data-dir instance tag: connecting to it means a
//! live GUI instance holds it, so the answer is never a guess.
use super::{glyph, TrayEvent, TrayLabels, TrayStatus};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{
    define_class, msg_send, sel, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly,
};
use objc2_app_kit::{
    NSImage, NSMenu, NSMenuItem, NSStatusBar, NSStatusItem, NSVariableStatusItemLength,
};
use objc2_foundation::{NSData, NSObject, NSString};
use std::cell::Cell;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;

const CMD_SHOW: isize = 1001;
const CMD_HIDE: isize = 1002;
const CMD_EXIT: isize = 1003;
/// Menu-bar icons read crispest a few points below the bar thickness.
const ICON_POINTS: usize = 18;

struct TrayIvars {
    events: mpsc::Sender<TrayEvent>,
}

define_class!(
    // SAFETY: `NSObject` has no subclassing requirements and `TrayTarget` does
    // not implement `Drop`; `define_class!` manages destruction of its ivars.
    #[unsafe(super(NSObject))]
    #[name = "ProxyFilterTrayTarget"]
    #[ivars = TrayIvars]
    struct TrayTarget;

    unsafe impl NSObjectProtocol for TrayTarget {}

    impl TrayTarget {
        #[unsafe(method(trayAction:))]
        fn tray_action(&self, sender: &NSMenuItem) {
            let event = match sender.tag() {
                CMD_SHOW => TrayEvent::Show(None),
                CMD_HIDE => TrayEvent::Hide,
                CMD_EXIT => TrayEvent::Exit,
                _ => return,
            };
            let _ = self.ivars().events.send(event);
        }
    }
);

impl TrayTarget {
    fn new(events: mpsc::Sender<TrayEvent>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(TrayIvars { events });
        // SAFETY: `NSObject`'s `init` is its designated initializer.
        unsafe { msg_send![super(this), init] }
    }
}

/// Object references for AppKit target/action, whose typed setters expect the
/// type-erased `AnyObject`.
fn as_any<T>(object: &T) -> &AnyObject {
    // SAFETY: every `NSObject` subclass instance is layout-compatible with the
    // transparent `AnyObject` wrapper around the same object pointer.
    unsafe { &*(object as *const T).cast::<AnyObject>() }
}

fn png_bytes(rgba: Vec<u8>, size: usize) -> Option<Vec<u8>> {
    let image = image::RgbaImage::from_vec(size as u32, size as u32, rgba)?;
    let mut buf = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut buf, image::ImageFormat::Png)
        .ok()
        .map(|_| buf.into_inner())
}

fn status_icon(status: TrayStatus, mtm: MainThreadMarker) -> Option<Retained<NSImage>> {
    // The menu bar inverts with the system appearance; pick the tile tone
    // that keeps contrast instead of trusting the app theme.
    let _ = mtm;
    // `AppleInterfaceStyle` is nil-safe, unlike `effectiveAppearance().name()`
    // on dynamic appearances.
    let dark_bar = objc2_foundation::NSUserDefaults::standardUserDefaults()
        .stringForKey(&NSString::from_str("AppleInterfaceStyle"))
        .is_some_and(|style| style.to_string() == "Dark");
    // Render at 3x so the menu bar stays crisp on Retina displays.
    let rgba = glyph::render_tone(ICON_POINTS * 3, status, dark_bar);
    let png = png_bytes(rgba, ICON_POINTS * 3)?;
    let data = NSData::from_vec(png);
    let image = NSImage::initWithData(NSImage::alloc(), &data)?;
    image.setSize(objc2_foundation::NSSize {
        width: ICON_POINTS as f64,
        height: ICON_POINTS as f64,
    });
    Some(image)
}

fn action_item(
    title: &str,
    tag: isize,
    target: &TrayTarget,
    mtm: MainThreadMarker,
) -> Retained<NSMenuItem> {
    // SAFETY: `initWithTitle_action_keyEquivalent` and `setTarget` are used as
    // documented; the target outlives the menu because both live in `TrayHandle`.
    unsafe {
        let item = NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            Some(sel!(trayAction:)),
            &NSString::from_str(""),
        );
        item.setTag(tag);
        item.setTarget(Some(as_any(target)));
        item
    }
}

/// Keep the wake socket short enough for the 104-byte `sockaddr_un` limit and
/// Per-user private directory under `/tmp` with owner-only `0700` permissions,
/// avoiding cross-user socket squatting while staying well within `sockaddr_un`.
fn socket_dir() -> PathBuf {
    let uid = unsafe { libc::geteuid() };
    PathBuf::from("/tmp").join(format!("pf-uid-{uid}"))
}

fn ensure_private_socket_dir() -> Option<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    let dir = socket_dir();
    let uid = unsafe { libc::geteuid() };
    if !dir.exists() {
        let _ = std::fs::DirBuilder::new().mode(0o700).create(&dir);
    }
    let meta = std::fs::symlink_metadata(&dir).ok()?;
    if !meta.file_type().is_dir() || meta.uid() != uid {
        return None;
    }
    if meta.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).ok()?;
    }
    Some(dir)
}

fn same_user(stream: &std::os::unix::net::UnixStream) -> bool {
    use std::os::unix::io::AsRawFd;
    let mut peer_uid: libc::uid_t = 0;
    let mut peer_gid: libc::gid_t = 0;
    let ok = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut peer_uid, &mut peer_gid) } == 0;
    ok && peer_uid == unsafe { libc::geteuid() }
}

/// free of raw profile paths.
#[cfg_attr(not(test), allow(dead_code))]
fn socket_path_for(tag: &str) -> PathBuf {
    socket_dir().join(format!("{tag}.sock"))
}

/// One blocking accept loop on the instance socket; every connection is a
/// relaunch wake ping.
struct WakeListener {
    path: PathBuf,
    running: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl WakeListener {
    fn bind(tag: &str, events: mpsc::Sender<TrayEvent>) -> Option<Self> {
        use std::os::unix::fs::PermissionsExt;
        let dir = ensure_private_socket_dir()?;
        let path = dir.join(format!("{tag}.sock"));
        // A stale socket left by a crashed instance refuses connections; only
        // then is it safe to replace.
        if path.exists() && std::os::unix::net::UnixStream::connect(&path).is_err() {
            std::fs::remove_file(&path).ok();
        }
        let listener = UnixListener::bind(&path).ok()?;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        let running = Arc::new(AtomicBool::new(true));
        let flag = Arc::clone(&running);
        let thread = std::thread::Builder::new()
            .name("proxyfilter-tray-wake".into())
            .spawn(move || {
                while flag.load(Ordering::Relaxed) {
                    // The shutdown self-connect also lands here; the flipped
                    // flag ends the loop before another ping can be sent.
                    if let Ok((stream, _)) = listener.accept() {
                        if flag.load(Ordering::Relaxed) && same_user(&stream) {
                            let _ = events.send(TrayEvent::Show(None));
                        }
                    }
                }
            })
            .ok()?;
        Some(Self {
            path,
            running,
            thread: Some(thread),
        })
    }
}

impl Drop for WakeListener {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
        // Unblock `accept` so the thread can observe the flipped flag.
        let _ = std::os::unix::net::UnixStream::connect(&self.path);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        std::fs::remove_file(&self.path).ok();
    }
}

pub(crate) struct TrayHandle {
    item: Retained<NSStatusItem>,
    _target: Retained<TrayTarget>,
    open_item: Retained<NSMenuItem>,
    hide_item: Retained<NSMenuItem>,
    exit_item: Retained<NSMenuItem>,
    status: Cell<TrayStatus>,
    mtm: MainThreadMarker,
    // Optional: tray still works when the wake socket cannot bind.
    _wake: Option<WakeListener>,
}

impl TrayHandle {
    pub(crate) fn spawn(
        initial: TrayLabels,
        instance_title: String,
        events: mpsc::Sender<TrayEvent>,
    ) -> Option<Self> {
        // `ProxyFilterApp::new` runs inside GPUI's `open_window` callback, which
        // AppKit guarantees is the main thread; refuse the tray anywhere else.
        let mtm = MainThreadMarker::new()?;
        let ev_tx = events;
        let target = TrayTarget::new(ev_tx.clone());

        let menu = NSMenu::new(mtm);
        let open_item = action_item(initial.open, CMD_SHOW, &target, mtm);
        let hide_item = action_item(initial.hide, CMD_HIDE, &target, mtm);
        let exit_item = action_item(initial.exit, CMD_EXIT, &target, mtm);
        menu.addItem(&open_item);
        menu.addItem(&hide_item);
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        menu.addItem(&exit_item);

        let bar = NSStatusBar::systemStatusBar();
        let item = bar.statusItemWithLength(NSVariableStatusItemLength);
        if let Some(button) = item.button(mtm) {
            if let Some(icon) = status_icon(TrayStatus::Idle, mtm) {
                button.setImage(Some(&icon));
            }
            button.setToolTip(Some(&NSString::from_str(initial.tip)));
        }
        item.setMenu(Some(&menu));

        // The instance title is the per-data-dir tag; the wake socket carries it.
        // A bind failure (race, read-only /tmp) must not cost the whole tray.
        let wake = WakeListener::bind(&instance_title, ev_tx);

        Some(Self {
            item,
            _target: target,
            open_item,
            hide_item,
            exit_item,
            status: Cell::new(TrayStatus::Idle),
            mtm,
            _wake: wake,
        })
    }

    pub(crate) fn visual(&self) -> bool {
        true
    }

    pub(crate) fn update_labels(&self, labels: TrayLabels) {
        self.open_item.setTitle(&NSString::from_str(labels.open));
        self.hide_item.setTitle(&NSString::from_str(labels.hide));
        self.exit_item.setTitle(&NSString::from_str(labels.exit));
        if let Some(button) = self.item.button(self.mtm) {
            button.setToolTip(Some(&NSString::from_str(labels.tip)));
        }
    }

    pub(crate) fn update_status(&self, status: TrayStatus) {
        if self.status.get() == status {
            return;
        }
        self.status.set(status);
        self.repaint();
    }

    #[allow(dead_code)]
    pub(crate) fn set_tip(&self, _tip: Option<&str>) {}

    #[allow(dead_code)]
    pub(crate) fn notify_balloon(&self, _title: &str, _body: &str) {}

    /// Re-render the glyph at the current status; the menu bar tone tracks
    /// the system appearance even when the engine status does not move.
    pub(crate) fn repaint(&self) {
        if let Some(button) = self.item.button(self.mtm) {
            if let Some(icon) = status_icon(self.status.get(), self.mtm) {
                button.setImage(Some(&icon));
            }
        }
    }
}

impl Drop for TrayHandle {
    fn drop(&mut self) {
        NSStatusBar::systemStatusBar().removeStatusItem(&self.item);
    }
}

/// `true` when a live GUI instance owned by the same user holds this data
/// directory's wake socket; connecting is itself the wake ping.
pub(crate) fn wake_existing(data_dir: &Path) -> bool {
    let Some(dir) = ensure_private_socket_dir() else {
        return false;
    };
    let path = dir.join(format!("{}.sock", super::instance_tag(data_dir)));
    std::os::unix::net::UnixStream::connect(&path)
        .map(|stream| same_user(&stream))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    #[test]
    fn glyph_png_encodes_at_every_state() {
        for status in [
            super::TrayStatus::Running,
            super::TrayStatus::Idle,
            super::TrayStatus::Degraded,
        ] {
            let rgba = super::glyph::render(24, status);
            let png = super::png_bytes(rgba, 24).expect("png encode");
            assert!(png.starts_with(b"\x89PNG"), "valid png stream");
        }
    }

    #[test]
    fn wake_socket_path_stays_short_and_path_free() {
        let dir = tempfile::tempdir().unwrap();
        let path = super::socket_path_for(&crate::tray::instance_tag(dir.path()));
        let text = path.to_string_lossy();
        assert!(text.len() < 100, "sockaddr_un limit");
        assert!(!text.contains(dir.path().to_str().unwrap()));
    }
}
