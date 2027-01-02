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

/// A launcher hands the new process a one-shot token that lets a window come
/// to the front on Wayland; pass it on to the instance that owns the window.
fn launch_token() -> String {
    ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty()))
        .unwrap_or_default()
}

/// Longest wake message read back; real tokens are far shorter.
const WAKE_LIMIT: u64 = 512;

fn wake_socket(tag: &str) -> std::io::Result<()> {
    wake_socket_with(tag, &launch_token())
}

fn wake_socket_with(tag: &str, token: &str) -> std::io::Result<()> {
    let addr = wake_addr(tag)?;
    let mut stream = UnixStream::connect_addr(&addr)?;
    if !same_user(&stream) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "wake endpoint belongs to another user",
        ));
    }
    // One write, so the listener never sees half a token.
    let mut message = vec![1u8];
    message.extend_from_slice(token.as_bytes());
    stream.write_all(&message)
}

/// The token after the leading wake byte, if the client sent one.
fn read_token(stream: &mut UnixStream) -> Option<String> {
    let mut message = Vec::new();
    // A timeout still leaves what arrived in `message`.
    let _ = stream.take(WAKE_LIMIT).read_to_end(&mut message);
    let token = String::from_utf8(message.get(1..)?.to_vec()).ok()?;
    (!token.is_empty()).then_some(token)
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
                        let token = read_token(&mut stream);
                        if events.send(TrayEvent::Show(token)).is_err() {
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

fn parse_gtk_theme_darkness(theme: &str) -> Option<bool> {
    let lower = theme.to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    Some(
        lower.ends_with(":dark")
            || lower.contains("-dark")
            || lower.contains("_dark")
            || lower.ends_with("dark"),
    )
}

fn detect_dark_bar() -> bool {
    if let Some(dark) = crate::system::portal::read_dark() {
        return dark;
    }
    std::env::var("GTK_THEME")
        .ok()
        .as_deref()
        .and_then(parse_gtk_theme_darkness)
        .unwrap_or(false)
}

fn ksni_icon(status: TrayStatus, dark_bar: bool) -> Vec<ksni::Icon> {
    const SIZE: usize = 32;
    let rgba = glyph::render_tone(SIZE, status, dark_bar);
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
    tip_override: Arc<Mutex<Option<String>>>,
    status: Arc<Mutex<TrayStatus>>,
    dark_bar: Arc<AtomicBool>,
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
                restart_gui: "",
                exit: "Exit",
            })
    }

    fn current_tip(&self) -> String {
        if let Ok(over) = self.tip_override.lock() {
            if let Some(tip) = over.as_ref() {
                return tip.clone();
            }
        }
        self.current_labels().tip.to_owned()
    }

    fn current_status(&self) -> TrayStatus {
        self.status.lock().map(|status| *status).unwrap_or_default()
    }

    fn current_dark_bar(&self) -> bool {
        self.dark_bar.load(Ordering::Relaxed)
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
        self.current_tip()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        let title = self.current_tip();
        ksni::ToolTip {
            title: title.clone(),
            description: title,
            ..Default::default()
        }
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        ksni_icon(self.current_status(), self.current_dark_bar())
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
        let mut items: Vec<ksni::MenuItem<Self>> = vec![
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
        ];
        if !labels.restart_gui.is_empty() {
            items.push(
                StandardItem {
                    label: labels.restart_gui.to_owned(),
                    icon_name: "view-refresh".into(),
                    activate: Box::new(|tray: &mut LinuxTray| {
                        let _ = tray.events.send(TrayEvent::RestartGui);
                    }),
                    ..Default::default()
                }
                .into(),
            );
        }
        items.push(ksni::MenuItem::Separator);
        items.push(
            StandardItem {
                label: labels.exit.to_owned(),
                icon_name: "application-exit".into(),
                activate: Box::new(|tray: &mut LinuxTray| {
                    let _ = tray.events.send(TrayEvent::Exit);
                }),
                ..Default::default()
            }
            .into(),
        );
        items
    }
}

pub(crate) struct TrayHandle {
    labels: Arc<Mutex<TrayLabels>>,
    tip_override: Arc<Mutex<Option<String>>>,
    status: Arc<Mutex<TrayStatus>>,
    dark_bar: Arc<AtomicBool>,
    appearance_checking: Arc<AtomicBool>,
    watcher_available: Arc<AtomicBool>,
    host_available: Arc<AtomicBool>,
    host_checking: Arc<AtomicBool>,
    host_checked_at: Mutex<Instant>,
    service: Option<ksni::blocking::Handle<LinuxTray>>,
    /// Live `SettingChanged` feed from the desktop portal; dropped with the tray.
    _portal: Option<crate::system::portal::Subscription>,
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
        let tip_override = Arc::new(Mutex::new(None));
        let status = Arc::new(Mutex::new(TrayStatus::Idle));
        let initial_dark = std::env::var("GTK_THEME")
            .ok()
            .as_deref()
            .and_then(parse_gtk_theme_darkness)
            .unwrap_or(false);
        let dark_bar = Arc::new(AtomicBool::new(initial_dark));
        let appearance_checking = Arc::new(AtomicBool::new(false));
        let watcher_available = Arc::new(AtomicBool::new(true));
        let host_available = Arc::new(AtomicBool::new(false));
        let host_checking = Arc::new(AtomicBool::new(false));
        let tray = LinuxTray {
            events,
            labels: Arc::clone(&labels),
            tip_override: Arc::clone(&tip_override),
            status: Arc::clone(&status),
            dark_bar: Arc::clone(&dark_bar),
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
        // Follow the desktop's light/dark switch the moment the portal reports
        // it, instead of waiting for the next window repaint.
        let portal = service.clone().map(|service| {
            let dark_bar = Arc::clone(&dark_bar);
            let service = Mutex::new(service);
            crate::system::portal::subscribe(move |change| {
                if !matches!(change, crate::system::portal::Change::Dark(_)) {
                    return;
                }
                let next = detect_dark_bar();
                if dark_bar.swap(next, Ordering::Relaxed) != next {
                    if let Ok(service) = service.lock() {
                        let _ = service.update(|_| {});
                    }
                }
            })
        });
        let handle = Self {
            labels,
            tip_override,
            status,
            dark_bar,
            appearance_checking,
            watcher_available,
            host_available,
            host_checking,
            host_checked_at: Mutex::new(Instant::now()),
            service,
            _portal: portal,
            stop,
            wake_tag: tag,
            wake_thread,
        };
        handle.refresh_host_async();
        handle.refresh_appearance_async();
        Some(handle)
    }

    fn refresh_host_async(&self) {
        if self.host_checking.swap(true, Ordering::AcqRel) {
            return;
        }
        let host_available = Arc::clone(&self.host_available);
        let host_checking = Arc::clone(&self.host_checking);
        let spawn = std::thread::Builder::new()
            .name("proxyfilter-sni-probe".into())
            .spawn(move || {
                let present = status_notifier_host_present();
                host_available.store(present, Ordering::Release);
                host_checking.store(false, Ordering::Release);
            });
        if spawn.is_err() {
            self.host_checking.store(false, Ordering::Release);
        }
    }

    pub(crate) fn wait_initial_visual(&self, timeout: Duration) -> bool {
        wait_flag_clear(&self.host_checking, timeout);
        self.visual()
    }

    pub(crate) fn visual(&self) -> bool {
        // Never block the GPUI render thread with a synchronous D-Bus RPC:
        // refresh the cached host availability asynchronously off-thread.
        let due = self
            .host_checked_at
            .lock()
            .map(|mut checked_at| {
                if checked_at.elapsed() >= Duration::from_millis(500) {
                    *checked_at = Instant::now();
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
        if due {
            self.refresh_host_async();
        }
        self.watcher_available.load(Ordering::Relaxed)
            && self.host_available.load(Ordering::Acquire)
            && self
                .service
                .as_ref()
                .is_some_and(|service| !service.is_closed())
    }

    pub(crate) fn update_labels(&self, labels: TrayLabels) {
        if let Ok(mut slot) = self.labels.lock() {
            *slot = labels;
        }
        self.repaint_now();
    }

    pub(crate) fn update_status(&self, next: TrayStatus) {
        if let Ok(mut status) = self.status.lock() {
            *status = next;
        }
        self.repaint_now();
    }

    pub(crate) fn set_tip(&self, tip: Option<&str>) {
        if let Ok(mut slot) = self.tip_override.lock() {
            *slot = tip.map(str::to_owned);
        }
        self.repaint_now();
    }

    pub(crate) fn notify_balloon(&self, title: &str, body: &str) {
        let title = title.to_owned();
        let body = body.to_owned();
        let _ = thread::Builder::new()
            .name("proxyfilter-notify".into())
            .spawn(move || {
                let Ok(connection) = zbus::blocking::Connection::session() else {
                    return;
                };
                let hints = std::collections::HashMap::<&str, zbus::zvariant::Value<'_>>::new();
                let _ = connection.call_method(
                    Some("org.freedesktop.Notifications"),
                    "/org/freedesktop/Notifications",
                    Some("org.freedesktop.Notifications"),
                    "Notify",
                    &(
                        "ProxyFilterGUI",
                        0u32,
                        "dialog-warning",
                        title.as_str(),
                        body.as_str(),
                        Vec::<&str>::new(),
                        hints,
                        -1i32,
                    ),
                );
            });
    }

    fn refresh_appearance_async(&self) {
        let Some(service) = self.service.clone() else {
            return;
        };
        if self.appearance_checking.swap(true, Ordering::AcqRel) {
            return;
        }
        let dark_bar = Arc::clone(&self.dark_bar);
        let checking = Arc::clone(&self.appearance_checking);
        let spawned = thread::Builder::new()
            .name("proxyfilter-tray-theme".into())
            .spawn(move || {
                let next = detect_dark_bar();
                let prev = dark_bar.swap(next, Ordering::Relaxed);
                checking.store(false, Ordering::Release);
                if prev != next {
                    let _ = service.update(|_| {});
                }
            });
        if spawned.is_err() {
            self.appearance_checking.store(false, Ordering::Release);
        }
    }

    fn repaint_now(&self) {
        self.refresh_appearance_async();
        if let Some(service) = &self.service {
            let _ = service.update(|_| {});
        }
    }

    /// Refresh the published icon after a desktop appearance change.
    pub(crate) fn repaint(&self) {
        self.refresh_appearance_async();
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

fn wait_flag_clear(flag: &AtomicBool, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while flag.load(Ordering::Acquire) {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        if remaining.is_zero() {
            break;
        }
        thread::sleep(remaining.min(Duration::from_millis(20)));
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
    fn a_wake_carries_the_launch_token() {
        use std::time::Duration;

        let tag = format!("test-token-{}", std::process::id());
        let (events, rx) = std::sync::mpsc::channel();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let thread = super::spawn_wake_listener(tag.clone(), events, stop.clone()).unwrap();
        for (sent, expected) in [("launch-1", Some("launch-1".to_owned())), ("", None)] {
            super::wake_socket_with(&tag, sent).unwrap();
            assert_eq!(
                rx.recv_timeout(Duration::from_secs(2)).unwrap(),
                crate::tray::TrayEvent::Show(expected)
            );
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = thread.join();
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
                restart_gui: "",
                exit: "exit",
            })),
            tip_override: std::sync::Arc::new(std::sync::Mutex::new(None)),
            status: std::sync::Arc::new(std::sync::Mutex::new(crate::tray::TrayStatus::Idle)),
            dark_bar: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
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
        let light_bar = super::ksni_icon(crate::tray::TrayStatus::Running, false);
        let dark_bar = super::ksni_icon(crate::tray::TrayStatus::Running, true);
        assert_eq!(light_bar.len(), 1);
        assert_eq!((light_bar[0].width, light_bar[0].height), (32, 32));
        assert_eq!(light_bar[0].data.len(), 32 * 32 * 4);
        assert!(light_bar[0].data.chunks(4).any(|px| px[0] != 0));
        assert_ne!(light_bar[0].data, dark_bar[0].data);
    }

    #[test]
    fn parse_gtk_theme_darkness_matches_common_suffixes() {
        assert_eq!(super::parse_gtk_theme_darkness("Adwaita:dark"), Some(true));
        assert_eq!(super::parse_gtk_theme_darkness("Breeze-Dark"), Some(true));
        assert_eq!(super::parse_gtk_theme_darkness("BreezeDark"), Some(true));
        assert_eq!(super::parse_gtk_theme_darkness("Arc_Dark"), Some(true));
        assert_eq!(super::parse_gtk_theme_darkness("Adwaita"), Some(false));
        assert_eq!(super::parse_gtk_theme_darkness(""), None);
    }

    #[test]
    fn wait_flag_clear_handles_immediate_async_and_timeout() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        use std::time::{Duration, Instant};

        // Already clear: returns immediately.
        let clear = AtomicBool::new(false);
        let started = Instant::now();
        super::wait_flag_clear(&clear, Duration::from_millis(300));
        assert!(started.elapsed() < Duration::from_millis(100));

        // Cleared asynchronously before deadline.
        let pending = Arc::new(AtomicBool::new(true));
        let worker_flag = Arc::clone(&pending);
        let worker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            worker_flag.store(false, Ordering::Release);
        });
        super::wait_flag_clear(&pending, Duration::from_millis(500));
        worker.join().unwrap();
        assert!(!pending.load(Ordering::Acquire));

        // Never cleared: stops at timeout instead of spinning forever.
        let stuck = AtomicBool::new(true);
        let started = Instant::now();
        super::wait_flag_clear(&stuck, Duration::from_millis(60));
        assert!(started.elapsed() >= Duration::from_millis(50));
        assert!(stuck.load(Ordering::Acquire));
    }
}
