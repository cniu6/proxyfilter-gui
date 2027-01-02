//! Unix domain socket transport (Linux, macOS, BSD).

use super::{busy_response, serve_connection, ClientError, Dispatch, Endpoint, Limits, WorkerSlot};
use proxyfilter_core::ipc::{self as proto, ProtocolError};
use std::fs;
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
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

/// The directory holding the socket must be ours and closed to other writers,
/// or somebody else could swap the socket for their own. Uses `symlink_metadata`
/// on the immediate parent directory so a symlinked socket parent is refused
/// without rejecting legitimate 0775 user-private-group ancestor paths.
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

/// Removes a socket left by a crashed instance. A live one is never touched.
fn clear_stale(path: &Path) -> io::Result<()> {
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
    if meta.uid() != own_uid() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "endpoint socket belongs to another user",
        ));
    }
    match UnixStream::connect(path) {
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            "another instance is serving this endpoint",
        )),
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

fn bind(path: &Path, socket_mode: u32) -> io::Result<UnixListener> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    check_parent(parent)?;
    clear_stale(path)?;
    // Apply target umask while binding so the socket is created with the exact
    // intended permissions atomically; macOS also rejects chmod on sockets on
    // some filesystems with EINVAL/EOPNOTSUPP.
    let mask: libc::mode_t = if socket_mode == 0o666 { 0o111 } else { 0o077 };
    let listener = {
        static UMASK_LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());
        let _guard = UMASK_LOCK.lock();
        // SAFETY: `umask` has no preconditions and we restore the previous mask immediately.
        let prev = unsafe { libc::umask(mask) };
        let bound = UnixListener::bind(path);
        unsafe { libc::umask(prev) };
        bound?
    };
    if let Err(error) = fs::set_permissions(path, fs::Permissions::from_mode(socket_mode)) {
        let mode_ok = fs::symlink_metadata(path)
            .map(|m| (m.mode() & 0o777) == socket_mode)
            .unwrap_or(false);
        let unsupported = matches!(error.raw_os_error(), Some(libc::EOPNOTSUPP | libc::EINVAL));
        if !(unsupported && mode_ok) {
            let _ = fs::remove_file(path);
            return Err(error);
        }
    }
    if let Err(error) = listener.set_nonblocking(true) {
        let _ = fs::remove_file(path);
        return Err(error);
    }
    Ok(listener)
}

pub(super) fn spawn_server(
    endpoint: &Endpoint,
    stop: Arc<AtomicBool>,
    handler: Dispatch,
    limits: Limits,
    owner: Option<Owner>,
) -> io::Result<JoinHandle<()>> {
    let path = Path::new(endpoint.name());
    let shared_owner = owner.filter(|&uid| uid != own_uid());
    if shared_owner.is_some() {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o755))?;
        }
    }
    // Only widen to 0o666 when serving a distinct user UID (e.g. root daemon
    // serving the desktop folder owner); same-UID servers stay private 0o600.
    let socket_mode = if shared_owner.is_some() { 0o666 } else { 0o600 };
    let listener = bind(path, socket_mode)?;
    match std::thread::Builder::new()
        .name("proxyfilter-ipc".into())
        .spawn(move || {
            let workers = Arc::new(AtomicUsize::new(0));
            let busy_workers = Arc::new(AtomicUsize::new(0));
            while !stop.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, _)) => accept(
                        stream,
                        &handler,
                        limits,
                        &workers,
                        &busy_workers,
                        shared_owner,
                    ),
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => std::thread::sleep(Duration::from_millis(100)),
                }
            }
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
    handler: &Dispatch,
    limits: Limits,
    workers: &Arc<AtomicUsize>,
    busy_workers: &Arc<AtomicUsize>,
    owner: Option<Owner>,
) {
    if !peer_uid(&stream).is_ok_and(|uid| client_allowed(uid, own_uid(), owner)) {
        return;
    }
    let Ok(mut conn) = Conn::new(stream) else {
        return;
    };
    let Some(slot) = WorkerSlot::acquire(workers, limits.max_workers) else {
        if let Some(busy_slot) = WorkerSlot::acquire(busy_workers, MAX_BUSY_WORKERS) {
            let _ = std::thread::Builder::new()
                .name("proxyfilter-ipc-busy".into())
                .spawn(move || {
                    let _busy_slot = busy_slot;
                    conn.arm(Duration::from_millis(200));
                    let _ =
                        proto::write_frame(&mut conn, &busy_response(), proto::MAX_RESPONSE_BYTES);
                });
        }
        return;
    };
    let handler = handler.clone();
    let spawned = std::thread::Builder::new()
        .name("proxyfilter-ipc-conn".into())
        .spawn(move || {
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
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;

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
    use super::super::{call, is_reachable, Handler, IpcServer};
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
}
