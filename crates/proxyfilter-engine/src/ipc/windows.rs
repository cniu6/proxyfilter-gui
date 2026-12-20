//! Windows named-pipe transport.
//!
//! The pipe is created with an explicit DACL (SYSTEM, Administrators and the
//! owning user only), `PIPE_REJECT_REMOTE_CLIENTS`, and the first instance
//! carries `FILE_FLAG_FIRST_PIPE_INSTANCE`, so a process that got there first
//! makes the server fail loudly instead of being talked to.

use super::{busy_response, serve_connection, ClientError, Endpoint, Handler, Limits, WorkerSlot};
use parking_lot::{Condvar, Mutex};
use proxyfilter_core::ipc::{self as proto, ProtocolError};
use std::cmp::Ordering as CmpOrdering;
use std::collections::{BinaryHeap, VecDeque};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    LocalFree, ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
    GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
    TOKEN_USER,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
    SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, WaitNamedPipeW, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::System::IO::CancelIoEx;

const ERROR_OPERATION_ABORTED: i32 = 995;
const PIPE_BUFFER: u32 = 64 * 1024;

fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
    text.encode_wide().chain(std::iter::once(0)).collect()
}

struct TimerEntry {
    deadline: Instant,
    seq: u64,
    slot: Arc<Mutex<Option<isize>>>,
}

impl PartialEq for TimerEntry {
    fn eq(&self, other: &Self) -> bool {
        self.deadline == other.deadline && self.seq == other.seq
    }
}

impl Eq for TimerEntry {}

impl PartialOrd for TimerEntry {
    fn partial_cmp(&self, other: &Self) -> Option<CmpOrdering> {
        Some(self.cmp(other))
    }
}

impl Ord for TimerEntry {
    /// Min-heap ordering: earliest deadline (then lowest `seq`) pops first.
    fn cmp(&self, other: &Self) -> CmpOrdering {
        other
            .deadline
            .cmp(&self.deadline)
            .then_with(|| other.seq.cmp(&self.seq))
    }
}

struct WatchdogHub {
    heap: Mutex<BinaryHeap<TimerEntry>>,
    wake: Condvar,
    next_seq: AtomicU64,
}

fn watchdog_hub() -> &'static WatchdogHub {
    static HUB: OnceLock<WatchdogHub> = OnceLock::new();
    static STARTED: std::sync::Once = std::sync::Once::new();
    let hub = HUB.get_or_init(|| WatchdogHub {
        heap: Mutex::new(BinaryHeap::new()),
        wake: Condvar::new(),
        next_seq: AtomicU64::new(1),
    });
    STARTED.call_once(|| {
        std::thread::Builder::new()
            .name("proxyfilter-ipc-watchdog".into())
            .spawn(move || watchdog_loop(hub))
            .expect("spawn ipc watchdog timer");
    });
    hub
}

fn watchdog_loop(hub: &'static WatchdogHub) {
    loop {
        let expired = {
            let mut heap = hub.heap.lock();
            loop {
                let now = Instant::now();
                if heap.peek().is_some_and(|top| top.deadline <= now) {
                    break heap.pop();
                }
                match heap.peek() {
                    Some(top) => {
                        let wait = top.deadline.saturating_duration_since(now);
                        hub.wake.wait_for(&mut heap, wait);
                    }
                    None => hub.wake.wait(&mut heap),
                }
            }
        };
        if let Some(entry) = expired {
            // Hold the slot mutex across CancelIoEx so Watchdog::drop cannot
            // return (and allow CloseHandle / handle reuse) while cancellation runs.
            let slot = entry.slot.lock();
            if let Some(raw) = *slot {
                // SAFETY: `raw` is live and exclusively guarded against close until `slot` unlocks.
                unsafe { CancelIoEx(raw as HANDLE, null()) };
            }
        }
    }
}

/// Cancels pending I/O on a handle when it expires; synchronized on drop so the
/// handle can never be cancelled after it has been closed and reused.
struct Watchdog {
    slot: Arc<Mutex<Option<isize>>>,
}

impl Watchdog {
    fn start(handle: RawHandle, duration: Duration) -> Self {
        let hub = watchdog_hub();
        let slot = Arc::new(Mutex::new(Some(handle as isize)));
        let deadline = Instant::now() + duration;
        let seq = hub.next_seq.fetch_add(1, Ordering::Relaxed);
        let mut heap = hub.heap.lock();
        let should_wake = heap.peek().is_none_or(|top| deadline < top.deadline);
        heap.push(TimerEntry {
            deadline,
            seq,
            slot: Arc::clone(&slot),
        });
        if should_wake {
            hub.wake.notify_one();
        }
        drop(heap);
        Self { slot }
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        *self.slot.lock() = None;
    }
}

pub(super) struct Conn {
    // Declared first: dropped (and joined) before the handle is closed.
    watchdog: Option<Watchdog>,
    pipe: File,
    server_side: bool,
}

impl Conn {
    fn new(pipe: File, server_side: bool) -> Self {
        Self {
            watchdog: None,
            pipe,
            server_side,
        }
    }

    pub(super) fn arm(&mut self, duration: Duration) {
        self.watchdog = None;
        self.watchdog = Some(Watchdog::start(self.pipe.as_raw_handle(), duration));
    }

    pub(super) fn disarm(&mut self) {
        self.watchdog = None;
    }

    /// Waits for the client to read the response and hang up; disconnecting
    /// earlier would discard unread data.
    pub(super) fn finish(&mut self) {
        self.finish_with(Duration::from_secs(5));
    }

    fn finish_with(&mut self, wait: Duration) {
        if !self.server_side {
            return;
        }
        self.arm(wait);
        let mut sink = [0u8; 256];
        let mut drained = 0usize;
        while drained < 64 * 1024 {
            match self.pipe.read(&mut sink) {
                Ok(0) | Err(_) => break,
                Ok(n) => drained += n,
            }
        }
        self.disarm();
        // SAFETY: the handle is a connected pipe instance owned by `self`.
        unsafe { DisconnectNamedPipe(self.pipe.as_raw_handle() as HANDLE) };
    }
}

fn map_error(error: io::Error) -> io::Error {
    if error.raw_os_error() == Some(ERROR_OPERATION_ABORTED) {
        io::ErrorKind::TimedOut.into()
    } else {
        error
    }
}

impl Read for Conn {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.pipe.read(buf).map_err(map_error)
    }
}

impl Write for Conn {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.pipe.write(buf).map_err(map_error)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// SID string of the account this process runs as.
fn current_user_sid() -> io::Result<String> {
    // SAFETY: standard two-call token query; every buffer outlives its use and
    // the strings returned by the OS are released with `LocalFree`.
    unsafe {
        let mut token: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = OwnedHandle::from_raw_handle(token as RawHandle);
        let raw = token.as_raw_handle() as HANDLE;
        let mut needed = 0u32;
        GetTokenInformation(raw, TokenUser, null_mut(), 0, &mut needed);
        if needed == 0 {
            return Err(io::Error::last_os_error());
        }
        // u64 storage keeps TOKEN_USER aligned.
        let mut buffer = vec![0u64; (needed as usize).div_ceil(8)];
        if GetTokenInformation(
            raw,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            needed,
            &mut needed,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let user = &*(buffer.as_ptr().cast::<TOKEN_USER>());
        let mut text: *mut u16 = null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut len = 0;
        while *text.add(len) != 0 {
            len += 1;
        }
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        Ok(sid)
    }
}

/// Protected DACL: SYSTEM full control, Administrators and the owning user
/// read/write. No Everyone, Authenticated Users, Network or Anonymous entry.
pub(super) fn build_sddl(user_sid: &str) -> String {
    format!("D:P(A;;GA;;;SY)(A;;GRGW;;;BA)(A;;GRGW;;;{user_sid})")
}

fn cached_sddl() -> io::Result<&'static [u16]> {
    static SDDL: OnceLock<Vec<u16>> = OnceLock::new();
    if let Some(sddl) = SDDL.get() {
        return Ok(sddl.as_slice());
    }
    let built = wide(std::ffi::OsStr::new(&build_sddl(&current_user_sid()?)));
    Ok(SDDL.get_or_init(|| built).as_slice())
}

fn create_instance(name: &[u16], first: bool) -> io::Result<File> {
    let sddl = cached_sddl()?;
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: `sddl` is NUL terminated; `descriptor` is freed below.
    let converted = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        )
    };
    if converted == 0 {
        return Err(io::Error::last_os_error());
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    let mut open_mode = PIPE_ACCESS_DUPLEX;
    if first {
        open_mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    // SAFETY: `name` is NUL terminated and `attributes` outlives the call.
    let handle = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            open_mode,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            PIPE_BUFFER,
            PIPE_BUFFER,
            0,
            &attributes,
        )
    };
    let error = io::Error::last_os_error();
    // SAFETY: allocated by ConvertStringSecurityDescriptor...; no longer used.
    unsafe { LocalFree(descriptor.cast()) };
    if handle == INVALID_HANDLE_VALUE {
        return Err(error);
    }
    // SAFETY: a freshly created, valid, exclusively owned handle.
    Ok(File::from(unsafe {
        OwnedHandle::from_raw_handle(handle as RawHandle)
    }))
}

/// Blocks until a client connects to this instance.
fn wait_for_client(pipe: &File) -> io::Result<()> {
    // SAFETY: valid pipe handle, synchronous (no OVERLAPPED) call.
    let ok = unsafe { ConnectNamedPipe(pipe.as_raw_handle() as HANDLE, null_mut()) };
    if ok != 0 || io::Error::last_os_error().raw_os_error() == Some(ERROR_PIPE_CONNECTED as i32) {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

pub(super) fn spawn_server(
    endpoint: &Endpoint,
    stop: Arc<AtomicBool>,
    handler: Handler,
    limits: Limits,
) -> io::Result<JoinHandle<()>> {
    let name = wide(endpoint.name());
    let first = create_instance(&name, true)?;
    std::thread::Builder::new()
        .name("proxyfilter-ipc".into())
        .spawn(move || {
            struct Pool {
                queue: VecDeque<(Conn, WorkerSlot)>,
                idle: usize,
                live: usize,
                closed: bool,
            }
            let workers = Arc::new(AtomicUsize::new(0));
            let pool = Arc::new((
                Mutex::new(Pool {
                    queue: VecDeque::new(),
                    idle: 0,
                    live: 0,
                    closed: false,
                }),
                Condvar::new(),
            ));
            let mut next = Some(first);
            while !stop.load(Ordering::Acquire) {
                let Some(pipe) = next.take() else {
                    match create_instance(&name, false) {
                        Ok(pipe) => next = Some(pipe),
                        Err(_) => std::thread::sleep(Duration::from_millis(200)),
                    }
                    continue;
                };
                let connected = wait_for_client(&pipe);
                if stop.load(Ordering::Acquire) {
                    break;
                }
                // Listen again before handling or dropping `pipe`, so a client
                // that hangs up before `ConnectNamedPipe` finishes never leaves
                // zero instances alive (ERROR_FILE_NOT_FOUND).
                next = create_instance(&name, false).ok();
                if connected.is_err() {
                    continue;
                }
                let mut conn = Conn::new(pipe, true);
                let Some(slot) = WorkerSlot::acquire(&workers, limits.max_workers) else {
                    conn.arm(Duration::from_millis(500));
                    let _ =
                        proto::write_frame(&mut conn, &busy_response(), proto::MAX_RESPONSE_BYTES);
                    conn.finish_with(Duration::from_millis(500));
                    continue;
                };
                let mut need_worker = false;
                {
                    let (lock, cvar) = &*pool;
                    let mut st = lock.lock();
                    st.queue.push_back((conn, slot));
                    if st.idle > 0 {
                        cvar.notify_one();
                    } else if st.live < limits.max_workers {
                        st.live += 1;
                        need_worker = true;
                    }
                }
                if need_worker {
                    let pool_ref = Arc::clone(&pool);
                    let handler = Arc::clone(&handler);
                    if std::thread::Builder::new()
                        .name("proxyfilter-ipc-conn".into())
                        .spawn(move || {
                            let (lock, cvar) = &*pool_ref;
                            loop {
                                let job = {
                                    let mut st = lock.lock();
                                    loop {
                                        if let Some(job) = st.queue.pop_front() {
                                            break Some(job);
                                        }
                                        if st.closed {
                                            st.live -= 1;
                                            break None;
                                        }
                                        st.idle += 1;
                                        let timed_out = cvar
                                            .wait_for(&mut st, Duration::from_secs(2))
                                            .timed_out();
                                        st.idle -= 1;
                                        if timed_out && st.queue.is_empty() {
                                            st.live -= 1;
                                            break None;
                                        }
                                    }
                                };
                                match job {
                                    Some((mut c, _slot)) => {
                                        serve_connection(&mut c, &handler, limits);
                                    }
                                    None => break,
                                }
                            }
                        })
                        .is_err()
                    {
                        let (lock, cvar) = &*pool;
                        let mut st = lock.lock();
                        st.live -= 1;
                        cvar.notify_one();
                    }
                }
            }
            let (lock, cvar) = &*pool;
            lock.lock().closed = true;
            cvar.notify_all();
        })
}

/// Unblocks a server parked in `ConnectNamedPipe`.
pub(super) fn wake(endpoint: &Endpoint) {
    let _ = open_pipe(endpoint, Duration::from_millis(500));
}

pub(super) fn cleanup(_: &Endpoint) {}

fn open_pipe(endpoint: &Endpoint, timeout: Duration) -> Result<File, ClientError> {
    let name = wide(endpoint.name());
    let deadline = Instant::now() + timeout;
    loop {
        // SAFETY: `name` is NUL terminated. SQOS/IDENTIFICATION stops the
        // server from impersonating this process.
        let handle = unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                null_mut(),
            )
        };
        if handle != INVALID_HANDLE_VALUE {
            // SAFETY: valid handle owned by nobody else.
            return Ok(File::from(unsafe {
                OwnedHandle::from_raw_handle(handle as RawHandle)
            }));
        }
        match io::Error::last_os_error().raw_os_error().map(|c| c as u32) {
            Some(ERROR_FILE_NOT_FOUND) => return Err(ClientError::Unreachable),
            Some(ERROR_ACCESS_DENIED) => return Err(ClientError::Rejected),
            Some(ERROR_PIPE_BUSY) => {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(ClientError::Protocol(ProtocolError::Timeout));
                }
                let millis = left.as_millis().clamp(1, 1000) as u32;
                // SAFETY: `name` is NUL terminated.
                unsafe { WaitNamedPipeW(name.as_ptr(), millis) };
            }
            _ => return Err(ClientError::Unreachable),
        }
    }
}

pub(super) fn connect(endpoint: &Endpoint, timeout: Duration) -> Result<Conn, ClientError> {
    Ok(Conn::new(open_pipe(endpoint, timeout)?, false))
}

#[cfg(test)]
mod tests {
    use super::super::tests::test_endpoint;
    use super::super::{is_reachable, IpcServer};
    use super::*;
    use proxyfilter_core::ipc::{Reply, Response};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, GetSecurityInfo, SE_KERNEL_OBJECT,
    };
    use windows_sys::Win32::Security::DACL_SECURITY_INFORMATION;

    fn handler() -> Handler {
        Arc::new(|request| match request {
            proxyfilter_core::ipc::Request::Ping => Response::ok(Reply::Pong { protocol: 1 }),
            _ => Response::ok(Reply::Ack),
        })
    }

    const WAIT: Duration = Duration::from_secs(5);

    #[test]
    fn sddl_names_only_system_administrators_and_the_user() {
        let sddl = build_sddl("S-1-5-21-1-2-3-1001");
        assert_eq!(
            sddl,
            "D:P(A;;GA;;;SY)(A;;GRGW;;;BA)(A;;GRGW;;;S-1-5-21-1-2-3-1001)"
        );
        for broad in [";WD)", ";AU)", ";IU)", ";NU)", ";AN)", ";BU)"] {
            assert!(!sddl.contains(broad), "{broad}");
        }
    }

    #[test]
    fn the_live_pipe_carries_exactly_the_intended_acl() {
        let t = test_endpoint();
        let name = wide(t.endpoint.name());
        let pipe = create_instance(&name, true).unwrap();
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: valid kernel handle; the descriptor is freed below.
        let status = unsafe {
            GetSecurityInfo(
                pipe.as_raw_handle() as HANDLE,
                SE_KERNEL_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            )
        };
        assert_eq!(status, 0);
        let mut text: *mut u16 = null_mut();
        // SAFETY: descriptor came from GetSecurityInfo; text is freed below.
        let ok = unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &mut text,
                null_mut(),
            )
        };
        assert_ne!(ok, 0);
        let sddl = unsafe {
            let mut len = 0;
            while *text.add(len) != 0 {
                len += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
            LocalFree(text.cast());
            LocalFree(descriptor.cast());
            s
        };
        assert!(sddl.starts_with("D:P"), "{sddl}");
        assert_eq!(sddl.matches('(').count(), 3, "{sddl}");
        assert!(sddl.contains(";SY)") && sddl.contains(";BA)"), "{sddl}");
        // The account may print as its SID or a well-known alias (for example LA).
        for broad in [";WD)", ";AU)", ";IU)", ";NU)", ";AN)", ";BU)"] {
            assert!(!sddl.contains(broad), "{sddl}");
        }
    }

    #[test]
    fn the_first_instance_cannot_be_squatted_or_shadowed() {
        let t = test_endpoint();
        let _server = IpcServer::start(t.endpoint.clone(), handler()).unwrap();
        let error = IpcServer::start(t.endpoint.clone(), handler())
            .err()
            .expect("second first-instance must fail");
        assert_eq!(error.raw_os_error(), Some(ERROR_ACCESS_DENIED as i32));
        assert!(is_reachable(&t.endpoint, WAIT));
    }

    #[test]
    fn the_pipe_name_is_reusable_after_the_server_stops() {
        let t = test_endpoint();
        drop(IpcServer::start(t.endpoint.clone(), handler()).unwrap());
        let _again = IpcServer::start(t.endpoint.clone(), handler()).unwrap();
        assert!(is_reachable(&t.endpoint, WAIT));
    }

    #[test]
    fn rapid_connect_write_hangup_burst_never_drops_pipe_listener() {
        let t = test_endpoint();
        let _server = IpcServer::start_with(
            t.endpoint.clone(),
            handler(),
            Limits {
                read: Duration::from_millis(300),
                write: Duration::from_millis(300),
                max_workers: 8,
            },
        )
        .unwrap();
        for i in 0..40 {
            {
                let mut conn = connect(&t.endpoint, WAIT).unwrap();
                conn.arm(WAIT);
                let _ = conn.write_all(&128u32.to_be_bytes());
                let _ = conn.write_all(br#"{"v":1"#);
            }
            assert!(
                is_reachable(&t.endpoint, WAIT),
                "server became unreachable on iteration {i}"
            );
        }
    }

    #[test]
    fn watchdog_disarm_prevents_cancel_and_pool_reuses_workers() {
        let t = test_endpoint();
        let _server = IpcServer::start_with(
            t.endpoint.clone(),
            handler(),
            Limits {
                read: Duration::from_secs(2),
                write: Duration::from_secs(2),
                max_workers: 2,
            },
        )
        .unwrap();
        // Arm and disarm quickly, then sleep past the old deadline to ensure
        // the watchdog hub ignores cancelled entries without firing CancelIoEx.
        let mut conn = connect(&t.endpoint, WAIT).unwrap();
        conn.arm(Duration::from_millis(40));
        conn.disarm();
        std::thread::sleep(Duration::from_millis(120));
        proto::write_frame(
            &mut conn,
            &proto::encode_request(&proxyfilter_core::ipc::Request::Ping),
            proto::MAX_REQUEST_BYTES,
        )
        .unwrap();
        let reply = proto::read_frame(&mut conn, proto::MAX_RESPONSE_BYTES).unwrap();
        assert!(matches!(
            proto::decode_response(&reply).unwrap().body,
            proxyfilter_core::ipc::ResponseBody::Ok { .. }
        ));
        drop(conn);
        // Sequential requests exceed max_workers=2 and confirm pool reuse.
        for _ in 0..12 {
            assert!(is_reachable(&t.endpoint, WAIT));
        }
    }
}
