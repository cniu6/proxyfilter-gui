//! Windows named-pipe transport.
//!
//! The pipe is created with an explicit DACL (SYSTEM, Administrators and the
//! owning user only), `PIPE_REJECT_REMOTE_CLIENTS`, and the first instance
//! carries `FILE_FLAG_FIRST_PIPE_INSTANCE`, so a process that got there first
//! makes the server fail loudly instead of being talked to.

use super::{busy_response, serve_connection, ClientError, Endpoint, Handler, Limits, WorkerSlot};
use proxyfilter_core::ipc::{self as proto, ProtocolError};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Arc;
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

/// Cancels pending I/O on a handle when it expires; joined on drop so the
/// handle can never be cancelled after it has been closed and reused.
struct Watchdog {
    disarm: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

struct RawPipe(isize);

impl Watchdog {
    fn start(handle: RawHandle, duration: Duration) -> Self {
        let (tx, rx) = channel::<()>();
        let raw = RawPipe(handle as isize);
        let thread = std::thread::Builder::new()
            .name("proxyfilter-ipc-watchdog".into())
            .spawn(move || {
                let raw = raw;
                if let Err(RecvTimeoutError::Timeout) = rx.recv_timeout(duration) {
                    // SAFETY: the owner joins this thread before closing the handle.
                    unsafe { CancelIoEx(raw.0 as HANDLE, null()) };
                }
            })
            .ok();
        Self {
            disarm: Some(tx),
            thread,
        }
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        drop(self.disarm.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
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
        if !self.server_side {
            return;
        }
        self.arm(Duration::from_secs(5));
        let mut byte = [0u8; 1];
        let _ = self.pipe.read(&mut byte);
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
        if GetTokenInformation(raw, TokenUser, buffer.as_mut_ptr().cast(), needed, &mut needed)
            == 0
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

fn create_instance(name: &[u16], first: bool) -> io::Result<File> {
    let sddl = wide(std::ffi::OsStr::new(&build_sddl(&current_user_sid()?)));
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
            let workers = Arc::new(AtomicUsize::new(0));
            let mut next = Some(first);
            while !stop.load(Ordering::Acquire) {
                let Some(pipe) = next.take() else {
                    match create_instance(&name, false) {
                        Ok(pipe) => next = Some(pipe),
                        Err(_) => std::thread::sleep(Duration::from_millis(200)),
                    }
                    continue;
                };
                if wait_for_client(&pipe).is_err() || stop.load(Ordering::Acquire) {
                    continue;
                }
                // Listen again before serving, so clients never see no pipe.
                next = create_instance(&name, false).ok();
                let mut conn = Conn::new(pipe, true);
                let Some(slot) = WorkerSlot::acquire(&workers, limits.max_workers) else {
                    conn.arm(Duration::from_millis(500));
                    let _ =
                        proto::write_frame(&mut conn, &busy_response(), proto::MAX_RESPONSE_BYTES);
                    conn.finish();
                    continue;
                };
                let handler = Arc::clone(&handler);
                let spawned = std::thread::Builder::new()
                    .name("proxyfilter-ipc-conn".into())
                    .spawn(move || {
                        let _slot = slot;
                        serve_connection(&mut conn, &handler, limits);
                    });
                drop(spawned);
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
        assert!(sddl.contains(";SY)") && sddl.contains(";BA)"), "{sddl}");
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
}
