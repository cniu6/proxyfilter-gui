//! Unix domain socket transport (Linux, macOS, BSD).

use super::{busy_response, serve_connection, ClientError, Endpoint, Handler, Limits, WorkerSlot};
use parking_lot::{Condvar, Mutex};
use proxyfilter_core::ipc::{self as proto, ProtocolError};
use std::collections::VecDeque;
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

const MAX_BUSY_WORKERS: usize = 4;
const MAX_BUSY_QUEUE: usize = 16;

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

fn check_ancestor_meta(meta: &fs::Metadata, own: u32) -> io::Result<()> {
    let uid = meta.uid();
    if meta.file_type().is_symlink() {
        // Allow OS compatibility symlinks (e.g. macOS /tmp -> private/tmp,
        // /var -> private/var, Linux /var/run -> /run) owned by root or self.
        if uid != 0 && uid != own {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "socket ancestor symlink belongs to another user",
            ));
        }
        return Ok(());
    }
    if !meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "socket ancestor is not a directory",
        ));
    }
    if uid != 0 && uid != own {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "socket ancestor directory belongs to another user",
        ));
    }
    let mode = meta.mode();
    let writable_by_others = mode & 0o022 != 0;
    let sticky = mode & 0o1000 != 0;
    // Sticky root-owned temp roots (/tmp, /var/tmp) prevent other users from
    // renaming or unlinking our directory; non-sticky writable ancestors do not.
    if writable_by_others && !(sticky && uid == 0) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "socket ancestor directory is writable by others",
        ));
    }
    Ok(())
}

/// The directory holding the socket must be ours, not a symlink, and closed to
/// other writers (including its ancestor chain), or somebody else could swap
/// the socket or its parent for their own.
fn check_parent(dir: &Path) -> io::Result<()> {
    let own = own_uid();
    let meta = fs::symlink_metadata(dir)?;
    if meta.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "socket parent directory must not be a symlink",
        ));
    }
    if !meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "socket parent is not a directory",
        ));
    }
    if meta.uid() != own {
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
    let abs_dir = if dir.is_absolute() {
        dir.to_path_buf()
    } else {
        std::env::current_dir()?.join(dir)
    };
    for ancestor in abs_dir.ancestors().skip(1) {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        let anc_meta = fs::symlink_metadata(ancestor)?;
        check_ancestor_meta(&anc_meta, own)?;
    }
    // Also inspect the canonical parent chain so a root-owned symlink ancestor
    // (such as macOS /tmp -> /private/tmp) still validates its real target dirs.
    if let Some(parent) = abs_dir.parent().filter(|p| !p.as_os_str().is_empty()) {
        let canon = fs::canonicalize(parent)?;
        for ancestor in canon.ancestors() {
            if ancestor.as_os_str().is_empty() {
                continue;
            }
            let anc_meta = fs::symlink_metadata(ancestor)?;
            check_ancestor_meta(&anc_meta, own)?;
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

fn socket_mode(own: u32, owner: Option<Owner>) -> u32 {
    match owner {
        // Only widen permissions when a privileged server genuinely shares the
        // socket with a distinct desktop user; per-connection peer-UID checks
        // still enforce strict access control.
        Some(uid) if uid != own => 0o666,
        _ => 0o600,
    }
}

fn shared_parent_mode(own: u32, owner: Option<Owner>) -> u32 {
    match owner {
        Some(uid) if uid != own => 0o755,
        _ => 0o700,
    }
}

#[derive(Default)]
struct BusyPool {
    queue: VecDeque<Conn>,
    idle: usize,
    live: usize,
    closed: bool,
}

fn enqueue_busy(busy_pool: &Arc<(Mutex<BusyPool>, Condvar)>, conn: Conn) {
    let mut need_worker = false;
    {
        let (lock, cvar) = &**busy_pool;
        let mut st = lock.lock();
        if st.closed || st.queue.len() >= MAX_BUSY_QUEUE {
            return;
        }
        st.queue.push_back(conn);
        if st.idle > 0 {
            cvar.notify_one();
        } else if st.live < MAX_BUSY_WORKERS {
            st.live += 1;
            need_worker = true;
        }
    }
    if need_worker {
        let pool_ref = Arc::clone(busy_pool);
        if std::thread::Builder::new()
            .name("proxyfilter-ipc-busy".into())
            .spawn(move || {
                let (lock, cvar) = &*pool_ref;
                loop {
                    let job = {
                        let mut st = lock.lock();
                        loop {
                            if st.closed {
                                st.live -= 1;
                                break None;
                            }
                            if let Some(c) = st.queue.pop_front() {
                                break Some(c);
                            }
                            st.idle += 1;
                            let timed_out =
                                cvar.wait_for(&mut st, Duration::from_secs(2)).timed_out();
                            st.idle -= 1;
                            if timed_out && st.queue.is_empty() {
                                st.live -= 1;
                                break None;
                            }
                        }
                    };
                    match job {
                        Some(mut c) => {
                            c.arm(Duration::from_millis(200));
                            let _ = proto::write_frame(
                                &mut c,
                                &busy_response(),
                                proto::MAX_RESPONSE_BYTES,
                            );
                        }
                        None => break,
                    }
                }
            })
            .is_err()
        {
            let (lock, cvar) = &**busy_pool;
            let mut st = lock.lock();
            st.live -= 1;
            if st.live == 0 {
                let _ = st.queue.pop_back();
            } else {
                cvar.notify_one();
            }
        }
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
    let own = own_uid();
    if owner.is_some() {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
            fs::set_permissions(
                parent,
                fs::Permissions::from_mode(shared_parent_mode(own, owner)),
            )?;
        }
    }
    let listener = bind(path)?;
    let mode = socket_mode(own, owner);
    if mode != 0o600 {
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    std::thread::Builder::new()
        .name("proxyfilter-ipc".into())
        .spawn(move || {
            let workers = Arc::new(AtomicUsize::new(0));
            let busy_pool = Arc::new((Mutex::new(BusyPool::default()), Condvar::new()));
            while !stop.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        accept(stream, &handler, limits, &workers, &busy_pool, owner)
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => std::thread::sleep(Duration::from_millis(100)),
                }
            }
            let (lock, cvar) = &*busy_pool;
            {
                let mut st = lock.lock();
                st.closed = true;
                st.queue.clear();
            }
            cvar.notify_all();
        })
}

fn accept(
    stream: UnixStream,
    handler: &Handler,
    limits: Limits,
    workers: &Arc<AtomicUsize>,
    busy_pool: &Arc<(Mutex<BusyPool>, Condvar)>,
    owner: Option<Owner>,
) {
    if !peer_uid(&stream).is_ok_and(|uid| client_allowed(uid, own_uid(), owner)) {
        return;
    }
    let Ok(mut conn) = Conn::new(stream) else {
        return;
    };
    let Some(slot) = WorkerSlot::acquire(workers, limits.max_workers) else {
        enqueue_busy(busy_pool, conn);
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

fn connect_once(path: &Path, deadline: Instant) -> io::Result<UnixStream> {
    let bytes = path.as_os_str().as_bytes();
    // SAFETY: zero-initialized `sockaddr_un` is valid on all Unix targets.
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if bytes.contains(&0) || bytes.len() >= addr.sun_path.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid unix socket path",
        ));
    }
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    // SAFETY: `bytes.len() < addr.sun_path.len()` and `addr` is zeroed, keeping NUL termination.
    unsafe {
        std::ptr::copy_nonoverlapping(
            bytes.as_ptr(),
            addr.sun_path.as_mut_ptr().cast::<u8>(),
            bytes.len(),
        );
    }

    // SAFETY: creating a new AF_UNIX stream socket has no preconditions.
    let raw = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `raw` is a fresh valid fd exclusively owned by `fd`.
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };

    // Use fcntl rather than Linux-only SOCK_CLOEXEC/SOCK_NONBLOCK for macOS portability.
    unsafe {
        if libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) < 0 {
            return Err(io::Error::last_os_error());
        }
        let flags = libc::fcntl(fd.as_raw_fd(), libc::F_GETFL);
        if flags < 0 {
            return Err(io::Error::last_os_error());
        }
        if libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
            return Err(io::Error::last_os_error());
        }
    }

    let addr_len =
        (std::mem::offset_of!(libc::sockaddr_un, sun_path) + bytes.len() + 1) as libc::socklen_t;
    // SAFETY: `fd` is valid and `addr` is initialized for `addr_len` bytes.
    let rc = unsafe {
        libc::connect(
            fd.as_raw_fd(),
            (&addr as *const libc::sockaddr_un).cast::<libc::sockaddr>(),
            addr_len,
        )
    };
    if rc == 0 {
        return Ok(UnixStream::from(fd));
    }
    let err = io::Error::last_os_error();
    if err.raw_os_error() != Some(libc::EINPROGRESS) {
        return Err(err);
    }

    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let timeout_ms = left.as_millis().clamp(1, i32::MAX as u128) as libc::c_int;
        let mut pfd = libc::pollfd {
            fd: fd.as_raw_fd(),
            events: libc::POLLOUT,
            revents: 0,
        };
        // SAFETY: `pfd` is valid for one entry.
        let prc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if prc == 0 {
            return Err(io::ErrorKind::TimedOut.into());
        }
        if prc < 0 {
            let perr = io::Error::last_os_error();
            if perr.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(perr);
        }
        let mut so_err: libc::c_int = 0;
        let mut len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
        // SAFETY: `so_err` and `len` are valid out-parameters.
        if unsafe {
            libc::getsockopt(
                fd.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_ERROR,
                (&mut so_err as *mut libc::c_int).cast(),
                &mut len,
            )
        } < 0
        {
            return Err(io::Error::last_os_error());
        }
        if so_err != 0 {
            return Err(io::Error::from_raw_os_error(so_err));
        }
        return Ok(UnixStream::from(fd));
    }
}

pub(super) fn connect(endpoint: &Endpoint, timeout: Duration) -> Result<Conn, ClientError> {
    let path = Path::new(endpoint.name());
    let deadline = Instant::now() + timeout;
    let mut backoff = Duration::from_millis(5);
    let stream = loop {
        match connect_once(path, deadline) {
            Ok(stream) => break stream,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                // Linux returns EAGAIN when the listen backlog is temporarily full;
                // retry with bounded backoff until `timeout` expires.
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(ClientError::Protocol(ProtocolError::Timeout));
                }
                std::thread::sleep(left.min(backoff));
                backoff = (backoff * 2).min(Duration::from_millis(50));
            }
            Err(error) => {
                return Err(match error.kind() {
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => {
                        ClientError::Unreachable
                    }
                    io::ErrorKind::PermissionDenied => ClientError::Rejected,
                    io::ErrorKind::TimedOut => ClientError::Protocol(ProtocolError::Timeout),
                    _ => ClientError::Unreachable,
                });
            }
        }
    };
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
    fn symlink_parent_and_world_writable_ancestor_are_refused() {
        let t = test_endpoint();
        let real = t.dir.path().join("real");
        fs::create_dir(&real).unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o700)).unwrap();
        let link = t.dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let link_ep = Endpoint::raw(link.join("t.sock"));
        let err = IpcServer::start(link_ep, handler())
            .err()
            .expect("symlink parent must be refused");
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);

        let unsafe_anc = t.dir.path().join("open");
        let sub = unsafe_anc.join("sub");
        fs::create_dir_all(&sub).unwrap();
        fs::set_permissions(&sub, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&unsafe_anc, fs::Permissions::from_mode(0o777)).unwrap();
        let sub_ep = Endpoint::raw(sub.join("t.sock"));
        let err = IpcServer::start(sub_ep.clone(), handler())
            .err()
            .expect("world-writable non-sticky ancestor must be refused");
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        fs::set_permissions(&unsafe_anc, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(IpcServer::start(sub_ep, handler()).is_ok());
    }

    #[test]
    fn same_uid_owner_keeps_socket_private_0600() {
        assert_eq!(socket_mode(0, None), 0o600);
        assert_eq!(socket_mode(0, Some(0)), 0o600);
        assert_eq!(socket_mode(1000, Some(1000)), 0o600);
        assert_eq!(socket_mode(0, Some(1000)), 0o666);
        assert_eq!(shared_parent_mode(0, Some(0)), 0o700);
        assert_eq!(shared_parent_mode(0, Some(1000)), 0o755);

        let t = test_endpoint();
        let _server =
            IpcServer::start_for_owner(t.endpoint.clone(), handler(), t.dir.path()).unwrap();
        let mode = fs::symlink_metadata(t.endpoint.name()).unwrap().mode() & 0o777;
        assert_eq!(mode, 0o600, "same-UID start_for_owner must not chmod 0666");
    }

    #[test]
    fn nonblocking_connect_roundtrips_and_busy_response_does_not_stall_accept() {
        let t = test_endpoint();
        let started = Arc::new(AtomicBool::new(false));
        let release = Arc::new(AtomicBool::new(false));
        let (s, r) = (Arc::clone(&started), Arc::clone(&release));
        let blocking: Handler = Arc::new(move |_| {
            s.store(true, Ordering::Release);
            while !r.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(10));
            }
            Response::ok(Reply::Ack)
        });
        let _server = IpcServer::start_with(
            t.endpoint.clone(),
            blocking,
            Limits {
                read: Duration::from_secs(2),
                write: Duration::from_secs(2),
                max_workers: 1,
            },
        )
        .unwrap();
        let ep = t.endpoint.clone();
        let occupant = std::thread::spawn(move || call(&ep, &Request::Ping, WAIT));
        while !started.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let _stalled_busy = connect(&t.endpoint, WAIT).unwrap();
        let reply = call(&t.endpoint, &Request::Ping, WAIT).unwrap();
        assert!(matches!(
            reply.body,
            proxyfilter_core::ipc::ResponseBody::Error {
                kind: proxyfilter_core::ipc::ErrorKind::Busy,
                ..
            }
        ));
        release.store(true, Ordering::Release);
        assert!(occupant.join().unwrap().is_ok());
    }
}
