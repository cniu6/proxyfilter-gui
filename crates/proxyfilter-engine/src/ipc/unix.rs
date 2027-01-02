//! Unix domain socket transport (Linux, macOS, BSD).

use super::{busy_response, serve_connection, ClientError, Endpoint, Handler, Limits, WorkerSlot};
use parking_lot::{Condvar, Mutex};
use proxyfilter_core::ipc::{self as proto, ProtocolError};
use std::ffi::CString;
use std::fs;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub(super) struct Conn {
    stream: UnixStream,
    deadline: Option<Instant>,
}

impl Conn {
    fn new(stream: UnixStream) -> io::Result<Self> {
        stream.set_nonblocking(true)?;
        Ok(Self {
            stream,
            deadline: None,
        })
    }

    pub(super) fn arm(&mut self, duration: Duration) {
        self.deadline = Some(Instant::now() + duration);
    }

    pub(super) fn disarm(&mut self) {
        self.deadline = None;
    }

    /// Nothing to wait for: the kernel keeps unread data after close.
    pub(super) fn finish(&mut self) {}

    /// Wait with `poll` rather than calling `setsockopt(SO_RCVTIMEO)` before
    /// every read: macOS/XNU rejects `SO_RCVTIMEO` with `EINVAL` on a Unix
    /// socket once the peer has closed, even while response bytes are queued.
    fn wait(&self, events: libc::c_short) -> io::Result<()> {
        loop {
            let timeout_ms = match self.deadline {
                None => -1,
                Some(deadline) => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Err(io::ErrorKind::TimedOut.into());
                    }
                    left.as_millis().clamp(1, i32::MAX as u128) as libc::c_int
                }
            };
            let mut pfd = libc::pollfd {
                fd: self.stream.as_raw_fd(),
                events,
                revents: 0,
            };
            // SAFETY: `pfd` is valid for one entry for the duration of the call.
            let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
            if rc > 0 {
                return Ok(());
            }
            if rc == 0 {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }
}

impl Read for Conn {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            match self.stream.read(buf) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    self.wait(libc::POLLIN)?
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                other => return other,
            }
        }
    }
}

impl Write for Conn {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        loop {
            match self.stream.write(buf) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    self.wait(libc::POLLOUT)?
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                other => return other,
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

fn own_uid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn peer_uid(stream: &UnixStream) -> io::Result<u32> {
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `cred` and `len` are valid for the duration of the call and
    // `len` holds the size of `cred`.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(cred.uid)
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn peer_uid(stream: &UnixStream) -> io::Result<u32> {
    let mut uid: libc::uid_t = 0;
    let mut gid: libc::gid_t = 0;
    // SAFETY: both out-pointers are valid for the call.
    let rc = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(uid)
}

fn peer_ok(stream: &UnixStream) -> bool {
    peer_uid(stream).is_ok_and(|uid| proto::peer_uid_allowed(uid, own_uid()))
}

/// The user a server with more rights also serves.
pub(super) type Owner = u32;

pub(super) fn folder_owner(data_dir: &Path) -> Option<Owner> {
    fs::metadata(data_dir).ok().map(|meta| meta.uid())
}

fn client_allowed(peer: u32, own: u32, owner: Option<Owner>) -> bool {
    proto::peer_uid_allowed(peer, own) || owner == Some(peer)
}

fn is_system_compat_symlink(path: &Path, meta: &fs::Metadata) -> bool {
    if meta.uid() != 0 {
        return false;
    }
    #[cfg(target_os = "macos")]
    {
        matches!(path.to_str(), Some("/tmp" | "/var" | "/var/run"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        matches!(path.to_str(), Some("/var/run"))
    }
}

/// Verify that no intermediate ancestor component of the un-canonicalized path
/// is a user-controlled symlink, and no ancestor is world-writable without the
/// sticky bit.
fn check_ancestors_no_symlinks(dir: &Path) -> io::Result<()> {
    let abs = std::path::absolute(dir)?;
    for ancestor in abs.ancestors().skip(1) {
        let ameta = fs::symlink_metadata(ancestor)?;
        if ameta.file_type().is_symlink() {
            if is_system_compat_symlink(ancestor, &ameta) {
                continue;
            }
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "socket ancestor path contains a symbolic link",
            ));
        }
        let mode = ameta.mode();
        if mode & 0o002 != 0 && mode & 0o1000 == 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "socket ancestor directory is writable by others",
            ));
        }
    }
    Ok(())
}

/// The directory holding the socket must be ours and closed to other writers,
/// or somebody else could swap the socket for their own. Uses `symlink_metadata`
/// on the immediate parent directory and intermediate components of the
/// un-canonicalized path so symlinked parents/ancestors are refused without
/// rejecting legitimate 0775 user-private-group ancestor paths.
fn check_parent(dir: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(dir)?;
    if !meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "socket parent is not a directory",
        ));
    }
    if meta.uid() != own_uid() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "socket parent directory belongs to another user",
        ));
    }
    if meta.mode() & 0o022 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "socket parent directory is writable by others",
        ));
    }
    check_ancestors_no_symlinks(dir)?;
    // Further up, a folder anyone may write without the sticky bit lets them
    // rename ours away. Group-writable folders stay allowed: with user-private
    // groups (umask 002) they are ordinary.
    for ancestor in fs::canonicalize(dir)?.ancestors().skip(1) {
        let mode = fs::metadata(ancestor)?.mode();
        if mode & 0o002 != 0 && mode & 0o1000 == 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "socket ancestor directory is writable by others",
            ));
        }
    }
    Ok(())
}

/// Validate `parent` is a real directory (not a symlink, no unsafe symlink
/// ancestors) owned by `own_uid()` BEFORE widening its mode to `0o755` via
/// `fchmod` on the verified open descriptor.
fn prepare_shared_parent(parent: &Path) -> io::Result<()> {
    check_ancestors_no_symlinks(parent)?;
    let c_path = CString::new(parent.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL byte in parent path"))?;
    // SAFETY: `c_path` is NUL-terminated; O_NOFOLLOW|O_DIRECTORY refuses symlinks and non-dirs.
    let raw = unsafe {
        libc::open(
            c_path.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if raw < 0 {
        let err = io::Error::last_os_error();
        if matches!(err.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "socket parent is not a directory",
            ));
        }
        return Err(err);
    }
    // SAFETY: `raw` is a newly opened valid directory descriptor owned here.
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `fd` is live and `st` is writable.
    if unsafe { libc::fstat(fd.as_raw_fd(), &mut st) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if (st.st_mode & libc::S_IFMT) != libc::S_IFDIR {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "socket parent is not a directory",
        ));
    }
    if st.st_uid != own_uid() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "socket parent directory belongs to another user",
        ));
    }
    // SAFETY: `fd` is a verified directory owned by `own_uid()`.
    if unsafe { libc::fchmod(fd.as_raw_fd(), 0o755) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn socket_owner_allowed(socket_uid: u32, own: u32, shared_owner: Option<Owner>) -> bool {
    socket_uid == own || shared_owner == Some(socket_uid)
}

/// Removes a socket left by a crashed instance. A live one is never touched.
fn clear_stale(path: &Path, shared_owner: Option<Owner>) -> io::Result<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if !meta.file_type().is_socket() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "endpoint path exists and is not a socket",
        ));
    }
    if !socket_owner_allowed(meta.uid(), own_uid(), shared_owner) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "endpoint socket belongs to another user",
        ));
    }
    match unix_connect_timeout(path, Duration::from_millis(500)) {
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            "another instance is serving this endpoint",
        )),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
            ) =>
        {
            Err(io::Error::new(
                io::ErrorKind::AddrInUse,
                "another instance is serving this endpoint",
            ))
        }
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
            ) =>
        {
            fs::remove_file(path)
        }
        Err(error) => Err(error),
    }
}

const MAX_BUSY_WORKERS: usize = 8;

fn bind(path: &Path, shared_owner: Option<Owner>) -> io::Result<UnixListener> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    check_parent(parent)?;
    clear_stale(path, shared_owner)?;
    // Always bind privately (0o077 umask -> owner-only mode, never process-wide
    // 0o111 or 0o666). For shared root-to-user IPC, we chown the 0o600 socket
    // to `owner_uid` inside the root-owned 0o755 directory so root and the
    // owner can connect while all other local users fail at kernel EACCES.
    const SOCKET_MODE: u32 = 0o600;
    let listener = {
        static UMASK_LOCK: Mutex<()> = Mutex::new(());
        let _guard = UMASK_LOCK.lock();
        // SAFETY: `umask` has no preconditions and we restore the previous mask immediately.
        let prev = unsafe { libc::umask(0o077) };
        let bound = UnixListener::bind(path);
        unsafe { libc::umask(prev) };
        bound?
    };
    if let Err(error) = fs::set_permissions(path, fs::Permissions::from_mode(SOCKET_MODE)) {
        let mode_ok = fs::symlink_metadata(path)
            .map(|m| (m.mode() & 0o077) == 0)
            .unwrap_or(false);
        let unsupported = matches!(error.raw_os_error(), Some(libc::EOPNOTSUPP | libc::EINVAL));
        if !(unsupported && mode_ok) {
            let _ = fs::remove_file(path);
            return Err(error);
        }
    }
    if let Some(Err(error)) =
        shared_owner.map(|owner_uid| std::os::unix::fs::lchown(path, Some(owner_uid), None))
    {
        let _ = fs::remove_file(path);
        return Err(error);
    }
    if let Err(error) = listener.set_nonblocking(true) {
        let _ = fs::remove_file(path);
        return Err(error);
    }
    Ok(listener)
}

struct WorkerTracker {
    workers: Arc<AtomicUsize>,
    busy_workers: Arc<AtomicUsize>,
    lock: Mutex<()>,
    cvar: Condvar,
}

impl WorkerTracker {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            workers: Arc::new(AtomicUsize::new(0)),
            busy_workers: Arc::new(AtomicUsize::new(0)),
            lock: Mutex::new(()),
            cvar: Condvar::new(),
        })
    }

    fn wait_for_drain(&self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        let mut guard = self.lock.lock();
        while self.workers.load(Ordering::Acquire) > 0
            || self.busy_workers.load(Ordering::Acquire) > 0
        {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || self.cvar.wait_for(&mut guard, left).timed_out() {
                break;
            }
        }
    }
}

/// Notifies the server shutdown drain after a worker's `WorkerSlot` is dropped.
struct DrainGuard(Arc<WorkerTracker>);

impl Drop for DrainGuard {
    fn drop(&mut self) {
        let _guard = self.0.lock.lock();
        self.0.cvar.notify_all();
    }
}

pub(super) fn spawn_server(
    endpoint: &Endpoint,
    stop: Arc<AtomicBool>,
    handler: Handler,
    limits: Limits,
    owner: Option<Owner>,
) -> io::Result<JoinHandle<()>> {
    let path = Path::new(endpoint.name());
    let shared_owner = owner.filter(|&uid| uid != own_uid());
    if let Some(parent) = shared_owner
        .and_then(|_| path.parent())
        .filter(|p| !p.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
        prepare_shared_parent(parent)?;
    }
    let listener = bind(path, shared_owner)?;
    match std::thread::Builder::new()
        .name("proxyfilter-ipc".into())
        .spawn(move || {
            let tracker = WorkerTracker::new();
            while !stop.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, _)) => accept(stream, &handler, limits, &tracker, shared_owner),
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => std::thread::sleep(Duration::from_millis(100)),
                }
            }
            // Wait up to 2s for in-flight workers so `IpcServer::drop` does not
            // leave active handler threads racing past server teardown.
            tracker.wait_for_drain(Duration::from_secs(2));
        }) {
        Ok(handle) => Ok(handle),
        Err(error) => {
            let _ = fs::remove_file(path);
            Err(error)
        }
    }
}

fn accept(
    stream: UnixStream,
    handler: &Handler,
    limits: Limits,
    tracker: &Arc<WorkerTracker>,
    owner: Option<Owner>,
) {
    if !peer_uid(&stream).is_ok_and(|uid| client_allowed(uid, own_uid(), owner)) {
        return;
    }
    let Ok(mut conn) = Conn::new(stream) else {
        return;
    };
    let Some(slot) = WorkerSlot::acquire(&tracker.workers, limits.max_workers) else {
        if let Some(busy_slot) = WorkerSlot::acquire(&tracker.busy_workers, MAX_BUSY_WORKERS) {
            let tracker_ref = Arc::clone(tracker);
            let _ = std::thread::Builder::new()
                .name("proxyfilter-ipc-busy".into())
                .spawn(move || {
                    // Declared first so `_busy_slot` drops before `_notify`.
                    let _notify = DrainGuard(tracker_ref);
                    let _busy_slot = busy_slot;
                    conn.arm(Duration::from_millis(200));
                    let _ =
                        proto::write_frame(&mut conn, &busy_response(), proto::MAX_RESPONSE_BYTES);
                });
        }
        return;
    };
    let handler = Arc::clone(handler);
    let tracker_ref = Arc::clone(tracker);
    let spawned = std::thread::Builder::new()
        .name("proxyfilter-ipc-conn".into())
        .spawn(move || {
            // Declared first so `_slot` drops before `_notify`.
            let _notify = DrainGuard(tracker_ref);
            let _slot = slot;
            serve_connection(&mut conn, &handler, limits);
        });
    drop(spawned);
}

/// Polling accept needs no wake-up.
pub(super) fn wake(_: &Endpoint) {}

pub(super) fn cleanup(endpoint: &Endpoint) {
    let _ = fs::remove_file(endpoint.name());
}

fn unix_connect_timeout(path: &Path, timeout: Duration) -> io::Result<UnixStream> {
    let bytes = path.as_os_str().as_bytes();
    if bytes.is_empty() || bytes.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid unix socket path",
        ));
    }
    // SAFETY: all-zero `sockaddr_un` is valid on every Unix target.
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if bytes.len() >= addr.sun_path.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unix socket path is too long",
        ));
    }
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (dst, &src) in addr.sun_path.iter_mut().zip(bytes) {
        *dst = src as libc::c_char;
    }
    // SAFETY: standard POSIX AF_UNIX stream socket.
    let raw = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `raw` is a freshly created socket fd owned solely here.
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    unsafe {
        let fd_flags = libc::fcntl(raw, libc::F_GETFD);
        if fd_flags >= 0 {
            let _ = libc::fcntl(raw, libc::F_SETFD, fd_flags | libc::FD_CLOEXEC);
        }
        let fl = libc::fcntl(raw, libc::F_GETFL);
        if fl < 0 || libc::fcntl(raw, libc::F_SETFL, fl | libc::O_NONBLOCK) < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    let addr_len = std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t;
    let deadline = Instant::now() + timeout;
    loop {
        // SAFETY: `raw` is live and `addr` is initialized for `addr_len` bytes.
        let rc =
            unsafe { libc::connect(raw, (&raw const addr).cast::<libc::sockaddr>(), addr_len) };
        if rc == 0 {
            return Ok(UnixStream::from(fd));
        }
        let err = io::Error::last_os_error();
        match err.raw_os_error() {
            Some(libc::EINTR) => {
                if Instant::now() >= deadline {
                    return Err(io::ErrorKind::TimedOut.into());
                }
            }
            // Linux AF_UNIX returns EAGAIN when the listener backlog is full.
            Some(libc::EAGAIN) => {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(io::ErrorKind::TimedOut.into());
                }
                std::thread::sleep(left.min(Duration::from_millis(5)));
            }
            Some(libc::EINPROGRESS) => {
                loop {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Err(io::ErrorKind::TimedOut.into());
                    }
                    let wait_ms = left.as_millis().clamp(1, i32::MAX as u128) as libc::c_int;
                    let mut pfd = libc::pollfd {
                        fd: raw,
                        events: libc::POLLOUT,
                        revents: 0,
                    };
                    // SAFETY: `pfd` points to one valid entry on stack.
                    let polled = unsafe { libc::poll(&mut pfd, 1, wait_ms) };
                    if polled > 0 {
                        let mut so_err: libc::c_int = 0;
                        let mut len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
                        // SAFETY: `so_err` and `len` are valid out-parameters.
                        let ok = unsafe {
                            libc::getsockopt(
                                raw,
                                libc::SOL_SOCKET,
                                libc::SO_ERROR,
                                (&mut so_err as *mut libc::c_int).cast(),
                                &mut len,
                            )
                        };
                        if ok != 0 {
                            return Err(io::Error::last_os_error());
                        }
                        if so_err != 0 {
                            return Err(io::Error::from_raw_os_error(so_err));
                        }
                        return Ok(UnixStream::from(fd));
                    }
                    if polled == 0 {
                        return Err(io::ErrorKind::TimedOut.into());
                    }
                    let poll_err = io::Error::last_os_error();
                    if poll_err.kind() != io::ErrorKind::Interrupted {
                        return Err(poll_err);
                    }
                }
            }
            _ => return Err(err),
        }
    }
}

pub(super) fn connect(endpoint: &Endpoint, timeout: Duration) -> Result<Conn, ClientError> {
    let stream = unix_connect_timeout(Path::new(endpoint.name()), timeout).map_err(|error| {
        match error.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => ClientError::Unreachable,
            io::ErrorKind::PermissionDenied => ClientError::Rejected,
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => {
                ClientError::Protocol(ProtocolError::Timeout)
            }
            _ => ClientError::Unreachable,
        }
    })?;
    // The server must be the same user or root, or it could harvest requests.
    if !peer_ok(&stream) {
        return Err(ClientError::Rejected);
    }
    Conn::new(stream).map_err(|error| ClientError::Protocol(ProtocolError::Io(error.kind())))
}

#[cfg(test)]
mod tests {
    use super::super::tests::test_endpoint;
    use super::super::{call, is_reachable, IpcServer};
    use super::*;
    use proxyfilter_core::ipc::{Reply, Request, Response};

    fn handler() -> Handler {
        Arc::new(|request| match request {
            Request::Ping => Response::ok(Reply::Pong { protocol: 1 }),
            _ => Response::ok(Reply::Ack),
        })
    }

    const WAIT: Duration = Duration::from_secs(5);

    #[test]
    fn socket_is_private_to_the_owner() {
        let t = test_endpoint();
        let _server = IpcServer::start(t.endpoint.clone(), handler()).unwrap();
        let mode = fs::metadata(t.endpoint.name()).unwrap().mode() & 0o777;
        assert_eq!(
            mode & 0o077,
            0,
            "socket must not grant group/other access: {mode:#o}"
        );
    }

    #[test]
    fn a_stale_socket_file_is_replaced() {
        let t = test_endpoint();
        // Bind and abandon without unlinking: exactly what a crash leaves.
        drop(UnixListener::bind(t.endpoint.name()).unwrap());
        assert!(fs::symlink_metadata(t.endpoint.name())
            .unwrap()
            .file_type()
            .is_socket());
        let _server = IpcServer::start(t.endpoint.clone(), handler()).unwrap();
        assert!(is_reachable(&t.endpoint, WAIT));
    }

    #[test]
    fn a_live_instance_is_never_displaced() {
        let t = test_endpoint();
        let _first = IpcServer::start(t.endpoint.clone(), handler()).unwrap();
        let error = IpcServer::start(t.endpoint.clone(), handler())
            .err()
            .expect("second bind must fail");
        assert_eq!(error.kind(), io::ErrorKind::AddrInUse);
        assert!(is_reachable(&t.endpoint, WAIT));
    }

    #[test]
    fn a_regular_file_at_the_endpoint_is_not_deleted() {
        let t = test_endpoint();
        fs::write(t.endpoint.name(), b"precious").unwrap();
        assert!(IpcServer::start(t.endpoint.clone(), handler()).is_err());
        assert_eq!(fs::read(t.endpoint.name()).unwrap(), b"precious");
    }

    #[test]
    fn a_parent_writable_by_others_is_refused() {
        let t = test_endpoint();
        fs::set_permissions(t.dir.path(), fs::Permissions::from_mode(0o777)).unwrap();
        let error = IpcServer::start(t.endpoint.clone(), handler())
            .err()
            .expect("unsafe parent");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        fs::set_permissions(t.dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        assert!(IpcServer::start(t.endpoint.clone(), handler()).is_ok());
    }

    #[test]
    fn dropping_the_server_unlinks_the_socket() {
        let t = test_endpoint();
        drop(IpcServer::start(t.endpoint.clone(), handler()).unwrap());
        assert!(fs::symlink_metadata(t.endpoint.name()).is_err());
    }

    #[test]
    fn a_shared_server_admits_root_and_the_folder_owner_only() {
        assert!(client_allowed(0, 0, Some(1000)));
        assert!(client_allowed(1000, 0, Some(1000)));
        assert!(!client_allowed(1001, 0, Some(1000)));
        assert!(!client_allowed(1000, 0, None));
    }

    #[test]
    fn same_uid_peers_pass_the_credential_check() {
        let (a, b) = UnixStream::pair().unwrap();
        assert_eq!(peer_uid(&a).unwrap(), own_uid());
        assert!(peer_ok(&a) && peer_ok(&b));
        assert!(!proto::peer_uid_allowed(own_uid().wrapping_add(1), own_uid()) || own_uid() == 0);
    }

    #[test]
    fn call_reports_unreachable_for_a_dead_socket_file() {
        let t = test_endpoint();
        drop(UnixListener::bind(t.endpoint.name()).unwrap());
        assert!(matches!(
            call(&t.endpoint, &Request::Ping, WAIT),
            Err(ClientError::Unreachable)
        ));
    }

    #[test]
    fn a_world_writable_ancestor_is_refused_and_a_group_writable_one_is_not() {
        let t = test_endpoint();
        let outer = t.dir.path().join("outer");
        let inner = outer.join("inner");
        fs::create_dir_all(&inner).unwrap();
        fs::set_permissions(&inner, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&outer, fs::Permissions::from_mode(0o777)).unwrap();
        let err = check_parent(&inner).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        fs::set_permissions(&outer, fs::Permissions::from_mode(0o775)).unwrap();
        check_parent(&inner).unwrap();
    }

    #[test]
    fn a_symlink_parent_directory_is_refused() {
        let target = tempfile::Builder::new()
            .prefix("pfipc-real")
            .tempdir_in("/tmp")
            .unwrap();
        fs::set_permissions(target.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let link_holder = tempfile::Builder::new()
            .prefix("pfipc-link")
            .tempdir_in("/tmp")
            .unwrap();
        let link = link_holder.path().join("sym");
        std::os::unix::fs::symlink(target.path(), &link).unwrap();
        let ep = Endpoint::raw(link.join("t.sock").into_os_string());
        let err = IpcServer::start(ep, handler())
            .err()
            .expect("symlink socket parent must be refused");
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn start_for_owner_keeps_private_0600_mode_when_owner_matches_own_uid() {
        let t = test_endpoint();
        let _server =
            IpcServer::start_for_owner(t.endpoint.clone(), handler(), t.dir.path()).unwrap();
        let mode = fs::symlink_metadata(t.endpoint.name()).unwrap().mode() & 0o777;
        assert_eq!(
            mode & 0o077,
            0,
            "same-UID start_for_owner must keep socket private 0600, got {mode:#o}"
        );
    }

    #[test]
    fn an_intermediate_symlink_ancestor_is_refused() {
        let target = tempfile::Builder::new()
            .prefix("pfipc-real")
            .tempdir_in("/tmp")
            .unwrap();
        let inner = target.path().join("inner");
        fs::create_dir(&inner).unwrap();
        fs::set_permissions(&inner, fs::Permissions::from_mode(0o700)).unwrap();

        let holder = tempfile::Builder::new()
            .prefix("pfipc-hold")
            .tempdir_in("/tmp")
            .unwrap();
        let link = holder.path().join("sym");
        std::os::unix::fs::symlink(target.path(), &link).unwrap();

        let via_sym = link.join("inner");
        let err = check_parent(&via_sym).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        let ep = Endpoint::raw(via_sym.join("t.sock").into_os_string());
        let bind_err = IpcServer::start(ep, handler())
            .err()
            .expect("intermediate symlink ancestor must be refused");
        assert_eq!(bind_err.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn prepare_shared_parent_refuses_symlink_without_chmodding_target() {
        let target = tempfile::Builder::new()
            .prefix("pfipc-pdir")
            .tempdir_in("/tmp")
            .unwrap();
        fs::set_permissions(target.path(), fs::Permissions::from_mode(0o700)).unwrap();

        let holder = tempfile::Builder::new()
            .prefix("pfipc-plink")
            .tempdir_in("/tmp")
            .unwrap();
        let link = holder.path().join("sym");
        std::os::unix::fs::symlink(target.path(), &link).unwrap();

        let err = prepare_shared_parent(&link).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(
            fs::metadata(target.path()).unwrap().mode() & 0o777,
            0o700,
            "symlink target directory mode must not be widened"
        );
    }

    #[test]
    fn clear_stale_ownership_allows_own_uid_and_shared_owner_only() {
        assert!(socket_owner_allowed(0, 0, Some(1000)));
        assert!(socket_owner_allowed(1000, 0, Some(1000)));
        assert!(!socket_owner_allowed(1001, 0, Some(1000)));
        assert!(!socket_owner_allowed(1000, 0, None));
    }

    #[test]
    fn dropping_server_waits_for_active_worker_to_finish() {
        let t = test_endpoint();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let finished = Arc::new(AtomicBool::new(false));
        let finished_srv = Arc::clone(&finished);
        let server = IpcServer::start(
            t.endpoint.clone(),
            Arc::new(move |_| {
                let _ = entered_tx.send(());
                std::thread::sleep(Duration::from_millis(120));
                finished_srv.store(true, Ordering::Release);
                Response::ok(Reply::Ack)
            }),
        )
        .unwrap();

        let ep = t.endpoint.clone();
        let client = std::thread::spawn(move || call(&ep, &Request::Shutdown, WAIT));
        entered_rx.recv_timeout(WAIT).unwrap();
        drop(server);
        assert!(
            finished.load(Ordering::Acquire),
            "IpcServer::drop returned before in-flight worker finished"
        );
        assert!(client.join().unwrap().is_ok());
    }
}
