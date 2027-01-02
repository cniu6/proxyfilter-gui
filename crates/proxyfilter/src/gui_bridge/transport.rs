//! Owner-only transport wrapper reusing `proxyfilter-engine::ipc`, plus OS
//! child-lifetime containment (`GuiJob`), Win32 hang probing, and stdin-EOF
//! parent-death exit watching.
use super::protocol::MAX_FRAME_BYTES;
use proxyfilter_engine::ipc::{
    call_raw_bytes, ClientError, Endpoint, IpcServer, Limits, RawHandler,
};
use std::io::{self, Read};
use std::path::Path;
use std::process::{Child, Command};
use std::time::Duration;

/// Running owner-only raw bridge server.
pub(crate) struct BridgeServer {
    inner: IpcServer,
}

impl BridgeServer {
    pub(crate) fn bind(endpoint_name: &str, handler: RawHandler) -> io::Result<Self> {
        #[cfg(unix)]
        ensure_private_socket_parent(Path::new(endpoint_name))?;
        #[cfg(not(unix))]
        let _ = Path::new(endpoint_name);
        let endpoint = Endpoint::raw(endpoint_name);
        let limits = Limits {
            read: Duration::from_secs(15),
            write: Duration::from_secs(15),
            max_workers: 24,
        };
        let inner = IpcServer::start_raw(endpoint, handler, MAX_FRAME_BYTES, limits)?;
        Ok(Self { inner })
    }

    pub(crate) fn name(&self) -> String {
        self.inner.endpoint().name().to_string_lossy().into_owned()
    }
}

/// Send one authenticated raw frame to the Host bridge server and return its reply.
pub(crate) fn bridge_call(
    endpoint_name: &str,
    payload: &[u8],
    timeout: Duration,
) -> Result<Vec<u8>, ClientError> {
    let endpoint = Endpoint::raw(endpoint_name);
    call_raw_bytes(&endpoint, payload, MAX_FRAME_BYTES, timeout)
}

#[cfg(unix)]
fn ensure_private_socket_parent(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    let uid = unsafe { libc::geteuid() };
    if !parent.exists() {
        std::fs::DirBuilder::new().mode(0o700).create(parent)?;
    }
    let meta = std::fs::symlink_metadata(parent)?;
    if !meta.file_type().is_dir() || meta.uid() != uid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "private ui socket directory is not owned by current user",
        ));
    }
    if meta.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Contains ONLY GUI child processes (never Host itself, cleanup-guard, or
/// startup scripts). Closing `GuiJob` kills any remaining GUI child immediately.
#[cfg(windows)]
pub(crate) struct GuiJob {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
unsafe impl Send for GuiJob {}
#[cfg(windows)]
unsafe impl Sync for GuiJob {}

#[cfg(windows)]
impl GuiJob {
    pub(crate) fn new() -> io::Result<Self> {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK,
        };
        // SAFETY: anonymous job object owned exclusively by this struct.
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        info.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
        // SAFETY: `info` matches `JobObjectExtendedLimitInformation` size.
        let ok = unsafe {
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok == 0 {
            let err = io::Error::last_os_error();
            unsafe { CloseHandle(handle) };
            return Err(err);
        }
        Ok(Self { handle })
    }

    pub(crate) fn assign(&self, child: &Child) -> io::Result<()> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        // SAFETY: both `self.handle` and `child`'s process handle are live.
        let ok = unsafe {
            AssignProcessToJobObject(
                self.handle,
                child.as_raw_handle() as windows_sys::Win32::Foundation::HANDLE,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(windows)]
impl Drop for GuiJob {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: closed exactly once when Host tears down.
            unsafe { windows_sys::Win32::Foundation::CloseHandle(self.handle) };
        }
    }
}

#[cfg(not(windows))]
pub(crate) struct GuiJob;

/// Nothing to release here; the impl keeps the Host's `drop(job)` meaningful
/// on every target.
#[cfg(not(windows))]
impl Drop for GuiJob {
    fn drop(&mut self) {}
}

#[cfg(not(windows))]
impl GuiJob {
    pub(crate) fn new() -> io::Result<Self> {
        Ok(Self)
    }

    pub(crate) fn assign(&self, _child: &Child) -> io::Result<()> {
        Ok(())
    }
}

/// Arrange kernel parent-death notification for the child on Linux.
#[cfg(target_os = "linux")]
pub(crate) fn configure_parent_death(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: `prctl(PR_SET_PDEATHSIG, SIGTERM)` is async-signal-safe.
    unsafe {
        command.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn configure_parent_death(_command: &mut Command) {}

/// Watch the parent Host PID via `kqueue(EVFILT_PROC, NOTE_EXIT)` on macOS so
/// the GUI child exits immediately even if `stdin` stays inherited elsewhere.
#[cfg(target_os = "macos")]
pub(crate) fn spawn_parent_exit_watcher(host_pid: u32) {
    if host_pid == 0 {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("proxyfilter-kqueue-watch".into())
        .spawn(move || {
            // SAFETY: getppid has no failure mode or memory safety requirement.
            if unsafe { libc::getppid() } as u32 != host_pid {
                std::process::exit(0);
            }
            // SAFETY: creates a private kqueue descriptor owned by this thread.
            let kq = unsafe { libc::kqueue() };
            if kq < 0 {
                return;
            }
            let change = libc::kevent {
                ident: host_pid as libc::uintptr_t,
                filter: libc::EVFILT_PROC,
                flags: libc::EV_ADD | libc::EV_ONESHOT,
                fflags: libc::NOTE_EXIT,
                data: 0,
                udata: std::ptr::null_mut(),
            };
            // SAFETY: registers a single valid kevent struct with no output buffer.
            let reg =
                unsafe { libc::kevent(kq, &change, 1, std::ptr::null_mut(), 0, std::ptr::null()) };
            if reg < 0 {
                let err = io::Error::last_os_error();
                unsafe { libc::close(kq) };
                if err.raw_os_error() == Some(libc::ESRCH) {
                    std::process::exit(0);
                }
                return;
            }
            // Re-check after registration to close the fork/exit race window.
            if unsafe { libc::getppid() } as u32 != host_pid {
                unsafe { libc::close(kq) };
                std::process::exit(0);
            }
            // SAFETY: `out` is fully initialized before passing to kevent.
            let mut out = unsafe { std::mem::zeroed::<libc::kevent>() };
            loop {
                // SAFETY: blocks on the registered NOTE_EXIT event with null timeout.
                let rc =
                    unsafe { libc::kevent(kq, std::ptr::null(), 0, &mut out, 1, std::ptr::null()) };
                if rc > 0 {
                    unsafe { libc::close(kq) };
                    std::process::exit(0);
                }
                if rc < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                unsafe { libc::close(kq) };
                return;
            }
        });
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn spawn_parent_exit_watcher(_host_pid: u32) {}

/// True when Win32 reports that the GUI window stopped pumping messages.
#[cfg(windows)]
pub(crate) fn is_hwnd_hung(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    // SAFETY: `IsHungAppWindow` accepts any HWND safely and returns BOOL.
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::IsHungAppWindow(
            hwnd as windows_sys::Win32::Foundation::HWND,
        ) != 0
    }
}

#[cfg(not(windows))]
pub(crate) fn is_hwnd_hung(_hwnd: isize) -> bool {
    false
}

/// Transfer foreground activation rights to the GUI child process when the user
/// clicks the tray icon or relaunches the program.
#[cfg(windows)]
pub(crate) fn allow_foreground(pid: u32) {
    if pid != 0 {
        // SAFETY: plain integer call; ignored if denied by OS foreground lock.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(pid);
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn allow_foreground(_pid: u32) {}

/// Watch `stdin` after reading bootstrap JSON: when the Host closes its write
/// end (normal exit or sudden crash), exit this GUI child immediately so no
/// orphan window ever remains behind.
pub(crate) fn spawn_stdin_eof_watcher(mut reader: impl Read + Send + 'static) {
    let _ = std::thread::Builder::new()
        .name("proxyfilter-parent-watch".into())
        .spawn(move || {
            let mut buf = [0u8; 64];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => std::process::exit(0),
                    Ok(_) => {}
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn bridge_round_trips_over_owner_only_endpoint() {
        let dir = tempfile::tempdir().unwrap();
        let name = super::super::protocol::endpoint_name(dir.path(), "uitest");
        let _server = BridgeServer::bind(
            &name,
            Arc::new(|req| {
                let mut out = b"echo:".to_vec();
                out.extend_from_slice(req);
                out
            }),
        )
        .unwrap();
        let reply = bridge_call(&name, b"hello", Duration::from_secs(5)).unwrap();
        assert_eq!(reply, b"echo:hello");
    }

    #[cfg(windows)]
    #[test]
    fn dropping_gui_job_terminates_assigned_child_process() {
        use std::process::Stdio;
        let job = GuiJob::new().unwrap();
        let mut child = Command::new("cmd")
            .args(["/C", "ping -n 30 127.0.0.1 >nul"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        job.assign(&child).unwrap();
        assert!(child.try_wait().unwrap().is_none());
        drop(job);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while child.try_wait().unwrap().is_none() {
            assert!(
                std::time::Instant::now() < deadline,
                "child survived GuiJob drop"
            );
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}
