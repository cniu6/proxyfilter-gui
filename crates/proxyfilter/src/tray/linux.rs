//! Linux StatusNotifier tray plus a per-profile abstract-socket wake endpoint.
//! The socket never creates a filesystem node, so stale or replaced files cannot
//! hijack single-instance activation.
use super::{glyph, TrayEvent, TrayLabels, TrayStatus};
use ksni::blocking::TrayMethods;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

fn wake_addr(tag: &str) -> std::io::Result<std::os::unix::net::SocketAddr> {
    std::os::unix::net::SocketAddr::from_abstract_name(format!("proxyfilter-{tag}"))
}

fn peer_uid(stream: &UnixStream) -> std::io::Result<u32> {
    // SAFETY: all-zero is a valid representation for libc::ucred's integer fields.
    let mut cred = unsafe { std::mem::zeroed::<libc::ucred>() };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `cred` and `len` point at writable memory of the exact size
    // required by SO_PEERCRED, and the socket fd stays owned by `stream`.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut cred).cast(),
            &raw mut len,
        )
    };
    if rc == 0 {
        Ok(cred.uid)
    } else {
        Err(std::io::Error::last_os_error())
    }
}

fn same_user(stream: &UnixStream) -> bool {
    // SAFETY: geteuid has no failure mode or memory safety requirement.
    peer_uid(stream).is_ok_and(|uid| uid == unsafe { libc::geteuid() })
}

fn wake_socket(tag: &str) -> std::io::Result<()> {
    let addr = wake_addr(tag)?;
    let mut stream = UnixStream::connect_addr(&addr)?;
    if !same_user(&stream) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "wake endpoint belongs to another user",
        ));
    }
    stream.write_all(&[1])
}

fn spawn_wake_listener(
    tag: String,
    events: mpsc::Sender<TrayEvent>,
    stop: Arc<AtomicBool>,
) -> std::io::Result<JoinHandle<()>> {
    let listener = UnixListener::bind_addr(&wake_addr(&tag)?)?;
    listener.set_nonblocking(true)?;
    thread::Builder::new()
        .name("proxyfilter-wake".into())
        .spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        if !same_user(&stream) {
                            continue;
                        }
                        // A client that connects but never writes must not starve
                        // later wake requests or block tray shutdown forever.
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(120)));
                        let mut byte = [0u8; 1];
                        let _ = stream.read(&mut byte);
                        if events.send(TrayEvent::Show(None)).is_err() {
                            break;
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(30));
                    }
                    Err(_) => thread::sleep(Duration::from_millis(100)),
                }
            }
        })
}

fn status_notifier_host_present() -> bool {
    let Ok(connection) = zbus::blocking::Connection::session() else {
        return false;
    };
    let Ok(dbus) = zbus::blocking::fdo::DBusProxy::new(&connection) else {
        return false;
    };
    let Ok(names) = dbus.list_names() else {
        return false;
    };
    names.iter().any(|name| {
        let name = name.as_str();
        name.starts_with("org.kde.StatusNotifierHost")
            || name.starts_with("org.ayatana.StatusNotifierHost")
    })
}

fn ksni_icon(status: TrayStatus) -> Vec<ksni::Icon> {
    const SIZE: usize = 32;
    let rgba = glyph::render(SIZE, status);
    let mut data = Vec::with_capacity(rgba.len());
    // `chunks(4)` equals `chunks_exact` here: the RGBA buffer is size*size*4.
    for pixel in rgba.chunks(4) {
        // StatusNotifierIcon uses ARGB32 in network byte order; the shared
        // glyph is row-major RGBA.
        data.extend_from_slice(&[pixel[3], pixel[0], pixel[1], pixel[2]]);
    }
    vec![ksni::Icon {
        width: SIZE as i32,
        height: SIZE as i32,
        data,
    }]
}

struct LinuxTray {
    events: mpsc::Sender<TrayEvent>,
    labels: Arc<Mutex<TrayLabels>>,
    status: Arc<Mutex<TrayStatus>>,
    watcher_available: Arc<AtomicBool>,
}

impl LinuxTray {
    fn current_labels(&self) -> TrayLabels {
        self.labels
            .lock()
            .map(|labels| labels.clone())
            .unwrap_or_else(|_| TrayLabels {
                tip: "ProxyFilterGUI",
                open: "Open",
                hide: "Hide to tray",
                exit: "Exit",
            })
    }

    fn current_status(&self) -> TrayStatus {
        self.status.lock().map(|status| *status).unwrap_or_default()
    }
}

fn activation_token_for_event() -> Option<String> {
    // KDE may deliver the token a few milliseconds after the menu activation.
    // ksni keeps a 20ms grace window for exactly this ordering; waiting only
    // inside that window avoids treating the next click's token as ours.
    for _ in 0..20 {
        if let Some(token) = ksni::current_xdg_activation_token() {
            return Some(token);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    ksni::current_xdg_activation_token()
}

impl ksni::Tray for LinuxTray {
    fn id(&self) -> String {
        "proxyfiltergui".into()
    }

    fn title(&self) -> String {
        self.current_labels().tip.to_owned()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        let title = self.current_labels().tip.to_owned();
        ksni::ToolTip {
            title: title.clone(),
            description: title,
            ..Default::default()
        }
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        ksni_icon(self.current_status())
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let token = activation_token_for_event();
        let _ = self.events.send(TrayEvent::Show(token));
    }

    fn watcher_online(&self) {
        self.watcher_available.store(true, Ordering::Relaxed);
    }

    fn watcher_offline(&self, _reason: ksni::OfflineReason) -> bool {
        // Keep the service alive so it can register again when the desktop's
        // tray host returns, but do not treat the tray as a visible restore
        // path while no host owns the watcher name.
        self.watcher_available.store(false, Ordering::Relaxed);
        true
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;
        let labels = self.current_labels();
        vec![
            StandardItem {
                label: labels.open.to_owned(),
                icon_name: "window-new".into(),
                activate: Box::new(|tray: &mut LinuxTray| {
                    let token = activation_token_for_event();
                    let _ = tray.events.send(TrayEvent::Show(token));
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: labels.hide.to_owned(),
                icon_name: "window-minimize".into(),
                activate: Box::new(|tray: &mut LinuxTray| {
                    let _ = tray.events.send(TrayEvent::Hide);
                }),
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            StandardItem {
                label: labels.exit.to_owned(),
                icon_name: "application-exit".into(),
                activate: Box::new(|tray: &mut LinuxTray| {
                    let _ = tray.events.send(TrayEvent::Exit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

pub(crate) struct TrayHandle {
    labels: Arc<Mutex<TrayLabels>>,
    status: Arc<Mutex<TrayStatus>>,
    watcher_available: Arc<AtomicBool>,
    host_available: Arc<AtomicBool>,
    host_checking: Arc<AtomicBool>,
    host_checked_at: Mutex<Instant>,
    service: Option<ksni::blocking::Handle<LinuxTray>>,
    stop: Arc<AtomicBool>,
    wake_tag: String,
    wake_thread: Option<JoinHandle<()>>,
}

impl TrayHandle {
    pub(crate) fn spawn(
        initial: TrayLabels,
        tag: String,
        events: mpsc::Sender<TrayEvent>,
    ) -> Option<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let wake_thread = spawn_wake_listener(tag.clone(), events.clone(), Arc::clone(&stop)).ok();
        let labels = Arc::new(Mutex::new(initial));
        let status = Arc::new(Mutex::new(TrayStatus::Idle));
        let watcher_available = Arc::new(AtomicBool::new(true));
        let host_available = Arc::new(AtomicBool::new(status_notifier_host_present()));
        let tray = LinuxTray {
            events,
            labels: Arc::clone(&labels),
            status: Arc::clone(&status),
            watcher_available: Arc::clone(&watcher_available),
        };
        // A missing StatusNotifierWatcher is not fatal: the handle still owns
        // the single-instance wake endpoint, while `visual()` lets the shell
        // fall back to normal minimization instead of hiding the only window.
        // Plasma 5.24 (Ubuntu 22.04) keeps `IsStatusNotifierHostRegistered`
        // false even after a host such as Waybar registered; `visual()` checks
        // host well-known names directly so a hostless watcher is not treated
        // as a visible tray either.
        let service = tray.assume_sni_available(true).spawn().ok();
        if service.is_none() && wake_thread.is_none() {
            return None;
        }
        Some(Self {
            labels,
            status,
            watcher_available,
            host_available,
            host_checking: Arc::new(AtomicBool::new(false)),
            host_checked_at: Mutex::new(Instant::now()),
            service,
            stop,
            wake_tag: tag,
            wake_thread,
        })
    }

    pub(crate) fn visual(&self) -> bool {
        // Never block the GPUI render thread with a synchronous D-Bus RPC:
        // refresh the cached host availability asynchronously off-thread.
        if let Ok(mut checked_at) = self.host_checked_at.lock() {
            if checked_at.elapsed() >= Duration::from_millis(500)
                && !self.host_checking.swap(true, Ordering::AcqRel)
            {
                *checked_at = Instant::now();
                let host_available = Arc::clone(&self.host_available);
                let host_checking = Arc::clone(&self.host_checking);
                let spawn = std::thread::Builder::new()
                    .name("proxyfilter-sni-probe".into())
                    .spawn(move || {
                        let present = status_notifier_host_present();
                        host_available.store(present, Ordering::Relaxed);
                        host_checking.store(false, Ordering::Release);
                    });
                if spawn.is_err() {
                    self.host_checking.store(false, Ordering::Release);
                }
            }
        }
        self.watcher_available.load(Ordering::Relaxed)
            && self.host_available.load(Ordering::Relaxed)
            && self
                .service
                .as_ref()
                .is_some_and(|service| !service.is_closed())
    }

    pub(crate) fn update_labels(&self, labels: TrayLabels) {
        if let Ok(mut slot) = self.labels.lock() {
            *slot = labels;
        }
        self.repaint();
    }

    pub(crate) fn update_status(&self, next: TrayStatus) {
        if let Ok(mut status) = self.status.lock() {
            *status = next;
        }
        self.repaint();
    }

    /// Refresh the published icon after a desktop appearance change.
    pub(crate) fn repaint(&self) {
        if let Some(service) = &self.service {
            let _ = service.update(|_| {});
        }
    }
}

impl Drop for TrayHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = wake_socket(&self.wake_tag);
        if let Some(thread) = self.wake_thread.take() {
            let _ = thread.join();
        }
        if let Some(service) = &self.service {
            service.shutdown().wait();
        }
    }
}

pub(crate) fn wake_existing(data_dir: &Path) -> bool {
    wake_socket(&super::instance_tag(data_dir)).is_ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_silent_wake_client_does_not_block_later_wakes() {
        use std::sync::mpsc;
        use std::time::{Duration, Instant};

        let tag = format!(
            "test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let (events, rx) = mpsc::channel();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let thread = super::spawn_wake_listener(tag.clone(), events, stop.clone()).unwrap();
        let silent = super::UnixStream::connect_addr(&super::wake_addr(&tag).unwrap()).unwrap();
        super::wake_socket(&tag).unwrap();
        let deadline = Instant::now() + Duration::from_secs(1);
        let woke = loop {
            if rx.try_recv().is_ok() {
                break true;
            }
            if Instant::now() > deadline {
                break false;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        drop(silent);
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = super::wake_socket(&tag);
        let _ = thread.join();
        assert!(woke, "a silent client starved the wake listener");
    }

    #[test]
    fn unix_peer_credentials_identify_the_current_user() {
        let (stream, _peer) = super::UnixStream::pair().unwrap();
        // SAFETY: geteuid has no failure mode or memory safety requirement.
        let expected = unsafe { libc::geteuid() };
        assert_eq!(super::peer_uid(&stream).unwrap(), expected);
        assert!(super::same_user(&stream));
    }

    #[test]
    fn watcher_state_controls_whether_tray_is_a_visual_restore_path() {
        let (events, _rx) = std::sync::mpsc::channel();
        let available = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let tray = super::LinuxTray {
            events,
            labels: std::sync::Arc::new(std::sync::Mutex::new(crate::tray::TrayLabels {
                tip: "tip",
                open: "open",
                hide: "hide",
                exit: "exit",
            })),
            status: std::sync::Arc::new(std::sync::Mutex::new(crate::tray::TrayStatus::Idle)),
            watcher_available: available.clone(),
        };
        assert!(available.load(std::sync::atomic::Ordering::Relaxed));
        assert!(ksni::Tray::watcher_offline(&tray, ksni::OfflineReason::No));
        assert!(!available.load(std::sync::atomic::Ordering::Relaxed));
        ksni::Tray::watcher_online(&tray);
        assert!(available.load(std::sync::atomic::Ordering::Relaxed));
    }

    #[test]
    fn notifier_icon_is_argb_network_order() {
        let icons = super::ksni_icon(crate::tray::TrayStatus::Running);
        assert_eq!(icons.len(), 1);
        let icon = &icons[0];
        assert_eq!((icon.width, icon.height), (32, 32));
        assert_eq!(icon.data.len(), 32 * 32 * 4);
        assert!(icon.data.chunks(4).any(|px| px[0] != 0));
    }
}
