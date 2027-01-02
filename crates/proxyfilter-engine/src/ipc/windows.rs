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
    HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
    GetNamedSecurityInfoW, GetSecurityInfo, SDDL_REVISION_1, SE_FILE_OBJECT, SE_KERNEL_OBJECT,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenElevation, TokenUser, OWNER_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
    SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeServerProcessId,
    WaitNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
    PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::System::IO::CancelIoEx;

const ERROR_OPERATION_ABORTED: i32 = 995;
const ERROR_SEM_TIMEOUT_CODE: u32 = 121;
const PIPE_BUFFER: u32 = 64 * 1024;
const MAX_BUSY_WORKERS: usize = 8;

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
        if let Some(mut entry) = expired {
            // Hold the slot mutex across CancelIoEx so Watchdog::drop cannot
            // return (and allow CloseHandle / handle reuse) while cancellation runs.
            let still_armed = {
                let slot = entry.slot.lock();
                if let Some(raw) = *slot {
                    // SAFETY: `raw` is live and exclusively guarded against close until `slot` unlocks.
                    unsafe { CancelIoEx(raw as HANDLE, null()) };
                    true
                } else {
                    false
                }
            };
            if still_armed {
                // Re-fire until disarmed so an I/O syscall entered just after the
                // initial tick is still cancelled rather than blocking forever.
                entry.deadline = Instant::now() + Duration::from_millis(25);
                hub.heap.lock().push(entry);
            }
        }
    }
}

/// Cancels pending I/O on a handle when it expires; synchronized on drop so the
/// handle can never be cancelled after it has been closed and reused.
struct Watchdog {
    slot: Arc<Mutex<Option<isize>>>,
    deadline: Instant,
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
        Self { slot, deadline }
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
            match self.read(&mut sink) {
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
        if self
            .watchdog
            .as_ref()
            .is_some_and(|w| Instant::now() >= w.deadline)
        {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.pipe.read(buf).map_err(map_error)
    }
}

impl Write for Conn {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self
            .watchdog
            .as_ref()
            .is_some_and(|w| Instant::now() >= w.deadline)
        {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.pipe.write(buf).map_err(map_error)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Convert a raw SID pointer to its string form (e.g. `S-1-5-18`).
///
/// # Safety
/// `sid` must point to a valid Windows `SID`.
unsafe fn sid_to_string(sid: *mut core::ffi::c_void) -> io::Result<String> {
    let mut text: *mut u16 = null_mut();
    if ConvertSidToStringSidW(sid, &mut text) == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut len = 0;
    while *text.add(len) != 0 {
        len += 1;
    }
    let out = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
    LocalFree(text.cast());
    Ok(out)
}

/// SID string of the user account a process handle runs as.
///
/// # Safety
/// `process` must be a valid process handle with query permission.
unsafe fn process_user_sid(process: HANDLE) -> io::Result<String> {
    let mut token: HANDLE = null_mut();
    if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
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
    sid_to_string(user.User.Sid)
}

/// SID string of the account this process runs as.
pub(crate) fn current_user_sid() -> io::Result<String> {
    // SAFETY: `GetCurrentProcess` returns a pseudo-handle valid for this process.
    unsafe { process_user_sid(GetCurrentProcess()) }
}

/// Verify that a connected client pipe handle belongs to this user, `SYSTEM`,
/// or an Administrators-owned server instance (never a squatting third party).
fn verify_pipe_server(pipe: &File) -> Result<(), ClientError> {
    let expected_user = current_user_sid().map_err(|_| ClientError::Rejected)?;
    let raw = pipe.as_raw_handle() as HANDLE;
    // SAFETY: `raw` is a live pipe handle owned by `pipe`.
    unsafe {
        let mut server_pid = 0u32;
        if GetNamedPipeServerProcessId(raw, &mut server_pid) == 0 || server_pid == 0 {
            return Err(ClientError::Rejected);
        }
        let proc_handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, server_pid);
        if !proc_handle.is_null() {
            let proc_handle = OwnedHandle::from_raw_handle(proc_handle as RawHandle);
            let raw_proc = proc_handle.as_raw_handle() as HANDLE;
            if let Ok(sid) = process_user_sid(raw_proc) {
                if sid == expected_user || sid == "S-1-5-18" || process_is_elevated(raw_proc) {
                    return Ok(());
                }
            } else if process_is_elevated(raw_proc) {
                return Ok(());
            }
        }
        // Fallback when querying an elevated server's token is denied: require
        // the pipe object owner itself to be SYSTEM or Built-in Administrators.
        let mut owner_sid: *mut core::ffi::c_void = null_mut();
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        let status = GetSecurityInfo(
            raw,
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner_sid,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut descriptor,
        );
        if status == 0 && !owner_sid.is_null() {
            let owner = sid_to_string(owner_sid);
            LocalFree(descriptor.cast());
            if matches!(owner.as_deref(), Ok("S-1-5-18" | "S-1-5-32-544")) {
                return Ok(());
            }
        } else if !descriptor.is_null() {
            LocalFree(descriptor.cast());
        }
    }
    Err(ClientError::Rejected)
}

/// Client pipe access mask excluding `FILE_CREATE_PIPE_INSTANCE` (`0x0004`):
/// `FILE_READ_DATA | FILE_WRITE_DATA | FILE_READ_EA | FILE_WRITE_EA |
/// FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES | READ_CONTROL | SYNCHRONIZE`.
const CLIENT_PIPE_RIGHTS: u32 = 0x0012_019B;
/// Server-tier mask adding `FILE_CREATE_PIPE_INSTANCE` (`0x0004`) so the server
/// process itself can open additional concurrent pipe instances.
const SERVER_PIPE_RIGHTS: u32 = CLIENT_PIPE_RIGHTS | 0x0004;

/// Whether `process` holds an elevated token (UAC High/System integrity).
unsafe fn process_is_elevated(process: HANDLE) -> bool {
    let mut token: HANDLE = null_mut();
    if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
        return false;
    }
    let token = OwnedHandle::from_raw_handle(token as RawHandle);
    let mut elev = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut returned = 0u32;
    GetTokenInformation(
        token.as_raw_handle() as HANDLE,
        TokenElevation,
        (&mut elev as *mut TOKEN_ELEVATION).cast(),
        std::mem::size_of::<TOKEN_ELEVATION>() as u32,
        &mut returned,
    ) != 0
        && elev.TokenIsElevated != 0
}

/// Whether the current process token is elevated (UAC High/System integrity).
fn current_process_is_elevated() -> bool {
    // SAFETY: `GetCurrentProcess` returns a pseudo-handle valid for this process.
    unsafe { process_is_elevated(GetCurrentProcess()) }
}

/// Protected DACL scoped to the server's privilege tier so lower-privilege
/// callers never receive `FILE_CREATE_PIPE_INSTANCE` (`0x0004`).
pub(super) fn build_sddl_for(user_sid: &str, is_elevated: bool) -> String {
    let is_system = user_sid == "S-1-5-18";
    let (ba_mask, user_mask) = if is_system {
        (CLIENT_PIPE_RIGHTS, CLIENT_PIPE_RIGHTS)
    } else if is_elevated {
        (SERVER_PIPE_RIGHTS, CLIENT_PIPE_RIGHTS)
    } else {
        (CLIENT_PIPE_RIGHTS, SERVER_PIPE_RIGHTS)
    };
    format!("D:P(A;;GA;;;SY)(A;;0x{ba_mask:08X};;;BA)(A;;0x{user_mask:08X};;;{user_sid})")
}

/// Strict least-privilege DACL (no `FILE_CREATE_PIPE_INSTANCE` for `BA` or user).
#[cfg(test)]
pub(super) fn build_sddl(user_sid: &str) -> String {
    build_sddl_for(user_sid, false)
}

fn cached_sddl() -> io::Result<&'static [u16]> {
    static SDDL: OnceLock<Vec<u16>> = OnceLock::new();
    if let Some(sddl) = SDDL.get() {
        return Ok(sddl.as_slice());
    }
    let user_sid = current_user_sid()?;
    let elevated = current_process_is_elevated();
    let built = wide(std::ffi::OsStr::new(&build_sddl_for(&user_sid, elevated)));
    Ok(SDDL.get_or_init(|| built).as_slice())
}

/// The user a server with more rights also serves.
pub(super) type Owner = String;

/// The account that owns the data folder, when it is a person's: a local,
/// domain or cloud account, never a built-in group.
pub(super) fn folder_owner(data_dir: &std::path::Path) -> Option<Owner> {
    let name = wide(data_dir.as_os_str());
    let mut owner_sid: *mut core::ffi::c_void = null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: `name` is NUL terminated; `owner_sid` points into `descriptor`,
    // which is freed once the SID has been copied out.
    unsafe {
        let status = GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner_sid,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut descriptor,
        );
        if status != 0 {
            return None;
        }
        let owner = sid_to_string(owner_sid);
        LocalFree(descriptor.cast());
        owner.ok().filter(|sid| is_person(sid))
    }
}

fn is_person(sid: &str) -> bool {
    sid.starts_with("S-1-5-21-") || sid.starts_with("S-1-12-1-")
}

/// Let the folder's owner connect as a client, without the right to create
/// pipe instances of their own.
fn with_owner(sddl: &str, owner: &str) -> String {
    format!("{sddl}(A;;0x{CLIENT_PIPE_RIGHTS:08X};;;{owner})")
}

/// The DACL of this server's pipe, NUL terminated.
fn pipe_sddl(owner: Option<&str>) -> io::Result<Vec<u16>> {
    let Some(owner) = owner else {
        return Ok(cached_sddl()?.to_vec());
    };
    let sddl = build_sddl_for(&current_user_sid()?, current_process_is_elevated());
    Ok(wide(std::ffi::OsStr::new(&with_owner(&sddl, owner))))
}

fn create_instance(name: &[u16], first: bool, sddl: &[u16]) -> io::Result<File> {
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
    owner: Option<Owner>,
) -> io::Result<JoinHandle<()>> {
    let name = wide(endpoint.name());
    let sddl = pipe_sddl(owner.as_deref())?;
    let first = create_instance(&name, true, &sddl)?;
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
            let busy_workers = Arc::new(AtomicUsize::new(0));
            let mut next = Some(first);
            while !stop.load(Ordering::Acquire) {
                let Some(pipe) = next.take() else {
                    match create_instance(&name, false, &sddl) {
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
                next = create_instance(&name, false, &sddl).ok();
                if connected.is_err() {
                    continue;
                }
                let mut conn = Conn::new(pipe, true);
                let Some(slot) = WorkerSlot::acquire(&workers, limits.max_workers) else {
                    if let Some(busy_slot) = WorkerSlot::acquire(&busy_workers, MAX_BUSY_WORKERS) {
                        let _ = std::thread::Builder::new()
                            .name("proxyfilter-ipc-busy".into())
                            .spawn(move || {
                                let _busy_slot = busy_slot;
                                conn.arm(Duration::from_millis(200));
                                let _ = proto::write_frame(
                                    &mut conn,
                                    &busy_response(),
                                    proto::MAX_RESPONSE_BYTES,
                                );
                                conn.finish_with(Duration::from_millis(200));
                            });
                    }
                    continue;
                };
                let mut need_worker = false;
                {
                    let (lock, cvar) = &*pool;
                    let mut st = lock.lock();
                    st.queue.push_back((conn, slot));
                    if st.idle > 0 {
                        cvar.notify_one();
                    }
                    if st.queue.len() > st.idle && st.live < limits.max_workers {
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
                                            if st.live == 0 {
                                                cvar.notify_all();
                                            }
                                            break None;
                                        }
                                        st.idle += 1;
                                        let timed_out = cvar
                                            .wait_for(&mut st, Duration::from_secs(2))
                                            .timed_out();
                                        st.idle -= 1;
                                        if timed_out && st.queue.is_empty() {
                                            st.live -= 1;
                                            if st.live == 0 {
                                                cvar.notify_all();
                                            }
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
                        if st.live == 0 {
                            // No worker exists to wake; drop the queued connection/slot
                            // instead of leaking it permanently.
                            let _ = st.queue.pop_back();
                            cvar.notify_all();
                        } else {
                            cvar.notify_one();
                        }
                    }
                }
            }
            let drain_deadline = Instant::now() + Duration::from_secs(2);
            {
                let (lock, cvar) = &*pool;
                let mut st = lock.lock();
                st.closed = true;
                cvar.notify_all();
                while st.live > 0 {
                    let left = drain_deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() || cvar.wait_for(&mut st, left).timed_out() {
                        break;
                    }
                }
            }
            while busy_workers.load(Ordering::Acquire) > 0 && Instant::now() < drain_deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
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
                // Not GENERIC_WRITE: on a pipe that also asks to create
                // instances, which clients are not granted.
                CLIENT_PIPE_RIGHTS,
                0,
                null(),
                OPEN_EXISTING,
                SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                null_mut(),
            )
        };
        if handle != INVALID_HANDLE_VALUE {
            // SAFETY: valid handle owned by nobody else.
            let file = File::from(unsafe { OwnedHandle::from_raw_handle(handle as RawHandle) });
            verify_pipe_server(&file)?;
            return Ok(file);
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
                if unsafe { WaitNamedPipeW(name.as_ptr(), millis) } == 0 {
                    match io::Error::last_os_error().raw_os_error().map(|c| c as u32) {
                        Some(ERROR_FILE_NOT_FOUND) => return Err(ClientError::Unreachable),
                        Some(ERROR_ACCESS_DENIED) => return Err(ClientError::Rejected),
                        Some(ERROR_SEM_TIMEOUT_CODE) => {}
                        _ => std::thread::sleep(left.min(Duration::from_millis(10))),
                    }
                }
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
        let user = "S-1-5-21-1-2-3-1001";
        let sys_sddl = build_sddl_for("S-1-5-18", true);
        assert_eq!(
            sys_sddl,
            "D:P(A;;GA;;;SY)(A;;0x0012019B;;;BA)(A;;0x0012019B;;;S-1-5-18)"
        );
        let elev_sddl = build_sddl_for(user, true);
        assert_eq!(
            elev_sddl,
            "D:P(A;;GA;;;SY)(A;;0x0012019F;;;BA)(A;;0x0012019B;;;S-1-5-21-1-2-3-1001)"
        );
        let user_sddl = build_sddl(user);
        assert_eq!(
            user_sddl,
            "D:P(A;;GA;;;SY)(A;;0x0012019B;;;BA)(A;;0x0012019F;;;S-1-5-21-1-2-3-1001)"
        );
        assert_eq!(
            CLIENT_PIPE_RIGHTS & 0x0004,
            0,
            "must exclude FILE_CREATE_PIPE_INSTANCE"
        );
        for sddl in [sys_sddl, elev_sddl, user_sddl] {
            for broad in [";WD)", ";AU)", ";IU)", ";NU)", ";AN)", ";BU)"] {
                assert!(!sddl.contains(broad), "{broad}");
            }
        }
    }

    #[test]
    fn a_client_without_the_right_to_create_instances_can_connect() {
        let t = test_endpoint();
        let user = current_user_sid().unwrap();
        let sddl = format!("D:P(A;;0x{CLIENT_PIPE_RIGHTS:08X};;;{user})");
        let name = wide(t.endpoint.name());
        let _pipe = create_instance(&name, true, &wide(std::ffi::OsStr::new(&sddl))).unwrap();
        assert!(open_pipe(&t.endpoint, WAIT).is_ok());
    }

    #[test]
    fn only_a_person_who_owns_the_data_folder_is_added() {
        assert!(is_person("S-1-5-21-1-2-3-1001"));
        assert!(is_person("S-1-12-1-1-2-3-4"));
        for group in ["S-1-5-18", "S-1-5-32-544", "S-1-5-32-545", "S-1-1-0"] {
            assert!(!is_person(group), "{group}");
        }
        assert_eq!(
            with_owner("D:P(A;;GA;;;SY)", "S-1-5-21-1-2-3-1001"),
            "D:P(A;;GA;;;SY)(A;;0x0012019B;;;S-1-5-21-1-2-3-1001)"
        );
    }

    #[test]
    fn the_live_pipe_carries_exactly_the_intended_acl() {
        let t = test_endpoint();
        let name = wide(t.endpoint.name());
        let pipe = create_instance(&name, true, &pipe_sddl(None).unwrap()).unwrap();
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

    #[test]
    fn watchdog_cancels_io_started_after_deadline_already_fired() {
        let t = test_endpoint();
        let hold = Arc::new((Mutex::new(false), Condvar::new()));
        let hold_srv = Arc::clone(&hold);
        let _server = IpcServer::start_with(
            t.endpoint.clone(),
            Arc::new(move |_| {
                let (lock, cvar) = &*hold_srv;
                let mut done = lock.lock();
                while !*done {
                    cvar.wait_for(&mut done, Duration::from_secs(2));
                }
                Response::ok(Reply::Ack)
            }),
            Limits {
                read: Duration::from_secs(3),
                write: Duration::from_secs(3),
                max_workers: 2,
            },
        )
        .unwrap();

        let mut conn = connect(&t.endpoint, WAIT).unwrap();
        proto::write_frame(
            &mut conn,
            &proto::encode_request(&proxyfilter_core::ipc::Request::Ping),
            proto::MAX_REQUEST_BYTES,
        )
        .unwrap();
        // Arm a short deadline and wait past the watchdog tick BEFORE entering ReadFile.
        conn.arm(Duration::from_millis(25));
        std::thread::sleep(Duration::from_millis(90));

        let (tx, rx) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            let mut buf = [0u8; 16];
            let res = conn.read(&mut buf);
            let _ = tx.send(res.map_err(|e| e.kind()));
        });
        let outcome = rx.recv_timeout(Duration::from_millis(600));
        *hold.0.lock() = true;
        hold.1.notify_all();
        let _ = reader.join();
        assert_eq!(
            outcome.expect("read after expired watchdog deadline hung instead of timing out"),
            Err(io::ErrorKind::TimedOut)
        );
    }

    #[test]
    fn stalled_excess_clients_do_not_block_accept_loop() {
        let t = test_endpoint();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let release_srv = Arc::clone(&release);
        let _server = IpcServer::start_with(
            t.endpoint.clone(),
            Arc::new(move |req| match req {
                proxyfilter_core::ipc::Request::Shutdown => {
                    let _ = entered_tx.send(());
                    let (lock, cvar) = &*release_srv;
                    let mut go = lock.lock();
                    while !*go {
                        cvar.wait_for(&mut go, Duration::from_secs(3));
                    }
                    Response::ok(Reply::Ack)
                }
                _ => Response::ok(Reply::Pong { protocol: 1 }),
            }),
            Limits {
                read: Duration::from_secs(3),
                write: Duration::from_secs(3),
                max_workers: 1,
            },
        )
        .unwrap();

        let ep1 = t.endpoint.clone();
        let worker_holder = std::thread::spawn(move || {
            let _ = super::super::call(&ep1, &proxyfilter_core::ipc::Request::Shutdown, WAIT);
        });
        entered_rx.recv_timeout(WAIT).unwrap();

        // Open 4 excess clients while the sole worker is busy, and hold them open without reading.
        let mut stalled = Vec::new();
        for _ in 0..4 {
            stalled.push(connect(&t.endpoint, WAIT).unwrap());
        }
        // Release the worker and immediately verify a legitimate client is accepted without
        // waiting 4 * 500ms = 2000ms for the stalled excess clients to drain serially.
        *release.0.lock() = true;
        release.1.notify_all();
        worker_holder.join().unwrap();

        // The worker gives its slot back only after the client has the answer, so the
        // first ping can still be told "busy".
        let started = Instant::now();
        let limit = Duration::from_millis(450);
        while !is_reachable(&t.endpoint, WAIT) && started.elapsed() < limit {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            started.elapsed() < limit,
            "stalled excess clients delayed accept loop by {:?}",
            started.elapsed()
        );
        drop(stalled);
    }

    #[test]
    fn rapid_drop_and_rebind_after_active_requests_succeeds() {
        let t = test_endpoint();
        for _ in 0..8 {
            let server = IpcServer::start(t.endpoint.clone(), handler()).unwrap();
            assert!(is_reachable(&t.endpoint, WAIT));
            drop(server);
        }
    }

    #[test]
    fn burst_connections_after_idle_warmup_run_concurrently() {
        let t = test_endpoint();
        let state = Arc::new((Mutex::new(0usize), Condvar::new()));
        let srv_state = Arc::clone(&state);
        let _server = IpcServer::start_with(
            t.endpoint.clone(),
            Arc::new(move |req| match req {
                proxyfilter_core::ipc::Request::Shutdown => {
                    let (lock, cvar) = &*srv_state;
                    let mut count = lock.lock();
                    *count += 1;
                    if *count >= 3 {
                        cvar.notify_all();
                    } else {
                        let deadline = Instant::now() + Duration::from_secs(2);
                        while *count < 3 {
                            let left = deadline.saturating_duration_since(Instant::now());
                            if left.is_zero() || cvar.wait_for(&mut count, left).timed_out() {
                                break;
                            }
                        }
                    }
                    if *count >= 3 {
                        Response::ok(Reply::Ack)
                    } else {
                        Response::error(
                            proxyfilter_core::ipc::codes::COMMAND_FAILED,
                            proxyfilter_core::ipc::ErrorKind::Failed,
                        )
                    }
                }
                _ => Response::ok(Reply::Pong { protocol: 1 }),
            }),
            Limits {
                read: Duration::from_secs(3),
                write: Duration::from_secs(3),
                max_workers: 4,
            },
        )
        .unwrap();

        // Warm up 1 worker and let it park in idle state (`st.idle == 1`).
        assert!(is_reachable(&t.endpoint, WAIT));
        std::thread::sleep(Duration::from_millis(25));

        let threads: Vec<_> = (0..3)
            .map(|_| {
                let ep = t.endpoint.clone();
                std::thread::spawn(move || {
                    super::super::call(&ep, &proxyfilter_core::ipc::Request::Shutdown, WAIT)
                })
            })
            .collect();
        for th in threads {
            let reply = th.join().unwrap().unwrap();
            assert!(
                matches!(
                    reply.body,
                    proxyfilter_core::ipc::ResponseBody::Ok { data: Reply::Ack }
                ),
                "burst connections were serialized instead of spawning parallel workers: {reply:?}"
            );
        }
    }
}
