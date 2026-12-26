//! Unix domain socket transport (Linux, macOS, BSD).

use super::{busy_response, serve_connection, ClientError, Endpoint, Handler, Limits, WorkerSlot};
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
/// or somebody else could swap the socket for their own.
fn check_parent(dir: &Path) -> io::Result<()> {
    let meta = fs::metadata(dir)?;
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

fn bind(path: &Path) -> io::Result<UnixListener> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    check_parent(parent)?;
    clear_stale(path)?;
    // Apply umask(0o077) while binding so the socket is created private (0600)
    // atomically; macOS also rejects chmod/fchmod on sockets on some mounts.
    let listener = {
        static UMASK_LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());
        let _guard = UMASK_LOCK.lock();
        // SAFETY: `umask` has no preconditions and we restore the previous mask immediately.
        let prev = unsafe { libc::umask(0o077) };
        let bound = UnixListener::bind(path);
        unsafe { libc::umask(prev) };
        bound?
    };
    if let Err(error) = fs::set_permissions(path, fs::Permissions::from_mode(0o600)) {
        let mode_private = fs::symlink_metadata(path)
            .map(|m| m.mode() & 0o077 == 0)
            .unwrap_or(false);
        let unsupported = matches!(error.raw_os_error(), Some(libc::EOPNOTSUPP | libc::EINVAL));
        if !(unsupported && mode_private) {
            let _ = fs::remove_file(path);
            return Err(error);
        }
    }
    listener.set_nonblocking(true)?;
    Ok(listener)
}

pub(super) fn spawn_server(
    endpoint: &Endpoint,
    stop: Arc<AtomicBool>,
    handler: Handler,
    limits: Limits,
    owner: Option<Owner>,
) -> io::Result<JoinHandle<()>> {
    let path = Path::new(endpoint.name());
    if owner.is_some() {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o755))?;
        }
    }
    let listener = bind(path)?;
    // The owner has to be able to connect; the credential check on every
    // connection is what keeps everybody else out.
    if owner.is_some() {
        fs::set_permissions(path, fs::Permissions::from_mode(0o666))?;
    }
    std::thread::Builder::new()
        .name("proxyfilter-ipc".into())
        .spawn(move || {
            let workers = Arc::new(AtomicUsize::new(0));
            while !stop.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, _)) => accept(stream, &handler, limits, &workers, owner),
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => std::thread::sleep(Duration::from_millis(100)),
                }
            }
        })
}

fn accept(
    stream: UnixStream,
    handler: &Handler,
    limits: Limits,
    workers: &Arc<AtomicUsize>,
    owner: Option<Owner>,
) {
    if !peer_uid(&stream).is_ok_and(|uid| client_allowed(uid, own_uid(), owner)) {
        return;
    }
    let Ok(mut conn) = Conn::new(stream) else {
        return;
    };
    let Some(slot) = WorkerSlot::acquire(workers, limits.max_workers) else {
        conn.arm(Duration::from_millis(200));
        let _ = proto::write_frame(&mut conn, &busy_response(), proto::MAX_RESPONSE_BYTES);
        return;
    };
    let handler = Arc::clone(handler);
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

pub(super) fn connect(endpoint: &Endpoint, _timeout: Duration) -> Result<Conn, ClientError> {
    let stream = UnixStream::connect(endpoint.name()).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => ClientError::Unreachable,
        io::ErrorKind::PermissionDenied => ClientError::Rejected,
        io::ErrorKind::TimedOut => ClientError::Protocol(ProtocolError::Timeout),
        _ => ClientError::Unreachable,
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
}
