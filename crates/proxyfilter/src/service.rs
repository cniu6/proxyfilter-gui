#![cfg_attr(not(feature = "desktop"), allow(dead_code))]
//! Windows Service Control Manager integration for headless background execution.
//! All write actions strictly require OS administrator permissions and never try to
//! elevate or bypass access controls; standard users can still inspect service state.
#[cfg(windows)]
use std::io;
#[cfg(windows)]
use std::path::Path;
use std::path::PathBuf;
use zeroize::Zeroizing;

#[cfg(windows)]
pub(crate) const SERVICE_NAME: &str = "ProxyFilterService";
#[cfg(windows)]
const SERVICE_DISPLAY: &str = "ProxyFilterService";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ServiceState {
    NotInstalled,
    #[cfg(windows)]
    Stopped,
    #[cfg(windows)]
    Running,
    #[cfg(windows)]
    Pending,
    #[cfg(windows)]
    Unknown,
}

#[cfg(windows)]
#[derive(Debug)]
pub(crate) enum ServiceError {
    AccessDenied,
    EncryptedProfile,
    UnsafePath,
    Io(io::Error),
}

/// Quote one argument for Windows `CommandLineToArgvW` / `CreateProcessW`,
/// escaping embedded quotes and doubling trailing backslashes before the closing `"`.
#[cfg(windows)]
pub(crate) fn quote_windows_arg(arg: &str) -> String {
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                for _ in 0..(backslashes * 2 + 1) {
                    out.push('\\');
                }
                out.push('"');
                backslashes = 0;
            }
            _ => {
                for _ in 0..backslashes {
                    out.push('\\');
                }
                backslashes = 0;
                out.push(c);
            }
        }
    }
    for _ in 0..(backslashes * 2) {
        out.push('\\');
    }
    out.push('"');
    out
}

#[cfg(windows)]
pub(crate) fn service_command(exe: &Path, data_dir: &Path) -> String {
    format!(
        "{} --service --data-dir {}",
        quote_windows_arg(&exe.to_string_lossy()),
        quote_windows_arg(&data_dir.to_string_lossy())
    )
}

#[cfg(windows)]
mod imp {
    use super::{service_command, ServiceError, ServiceState, SERVICE_DISPLAY, SERVICE_NAME};
    use crate::core::UnifiedCore;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Condvar, Mutex, OnceLock};
    use windows_sys::Win32::Foundation::{
        GetLastError, ERROR_ACCESS_DENIED, ERROR_SERVICE_ALREADY_RUNNING,
        ERROR_SERVICE_DOES_NOT_EXIST, NO_ERROR,
    };
    use windows_sys::Win32::System::Services::{
        ChangeServiceConfig2W, CloseServiceHandle, ControlService, CreateServiceW, DeleteService,
        OpenSCManagerW, OpenServiceW, QueryServiceStatusEx, RegisterServiceCtrlHandlerExW,
        SetServiceStatus, StartServiceCtrlDispatcherW, StartServiceW, SC_ACTION, SC_ACTION_RESTART,
        SC_HANDLE, SC_MANAGER_CONNECT, SC_MANAGER_CREATE_SERVICE, SC_STATUS_PROCESS_INFO,
        SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP, SERVICE_AUTO_START, SERVICE_CHANGE_CONFIG,
        SERVICE_CONFIG_DESCRIPTION, SERVICE_CONFIG_FAILURE_ACTIONS, SERVICE_CONTROL_SHUTDOWN,
        SERVICE_CONTROL_STOP, SERVICE_DESCRIPTIONW, SERVICE_ERROR_NORMAL, SERVICE_FAILURE_ACTIONSW,
        SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START, SERVICE_START_PENDING,
        SERVICE_STATUS, SERVICE_STATUS_HANDLE, SERVICE_STATUS_PROCESS, SERVICE_STOP,
        SERVICE_STOPPED, SERVICE_STOP_PENDING, SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
    };
    use zeroize::Zeroizing;

    use crate::wide;

    const DELETE_ACCESS: u32 = 0x0001_0000;

    struct Handle(SC_HANDLE);

    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: handle was opened by `OpenSCManagerW` / `OpenServiceW` / `CreateServiceW`.
                unsafe { CloseServiceHandle(self.0) };
            }
        }
    }

    fn last_error() -> ServiceError {
        let code = unsafe { GetLastError() };
        if code == ERROR_ACCESS_DENIED {
            ServiceError::AccessDenied
        } else {
            ServiceError::Io(io::Error::from_raw_os_error(code as i32))
        }
    }

    fn open_manager(access: u32) -> Result<Handle, ServiceError> {
        // SAFETY: null strings open local active SCM database.
        let handle = unsafe { OpenSCManagerW(std::ptr::null(), std::ptr::null(), access) };
        if handle.is_null() {
            Err(last_error())
        } else {
            Ok(Handle(handle))
        }
    }

    fn open_service(scm: &Handle, access: u32) -> Result<Option<Handle>, ServiceError> {
        let name = wide(SERVICE_NAME);
        // SAFETY: `scm.0` is an open SCM handle and `name` is NUL-terminated.
        let svc = unsafe { OpenServiceW(scm.0, name.as_ptr(), access) };
        if svc.is_null() {
            let code = unsafe { GetLastError() };
            if code == ERROR_SERVICE_DOES_NOT_EXIST {
                Ok(None)
            } else if code == ERROR_ACCESS_DENIED {
                Err(ServiceError::AccessDenied)
            } else {
                Err(ServiceError::Io(io::Error::from_raw_os_error(code as i32)))
            }
        } else {
            Ok(Some(Handle(svc)))
        }
    }

    pub(crate) fn query_status() -> ServiceState {
        let Ok(scm) = open_manager(SC_MANAGER_CONNECT) else {
            return ServiceState::Unknown;
        };
        let svc = match open_service(&scm, SERVICE_QUERY_STATUS) {
            Ok(Some(svc)) => svc,
            Ok(None) => return ServiceState::NotInstalled,
            Err(_) => return ServiceState::Unknown,
        };
        let mut status = SERVICE_STATUS_PROCESS::default();
        let mut needed = 0u32;
        // SAFETY: buffer size matches `SERVICE_STATUS_PROCESS`.
        let ok = unsafe {
            QueryServiceStatusEx(
                svc.0,
                SC_STATUS_PROCESS_INFO,
                (&mut status as *mut SERVICE_STATUS_PROCESS).cast(),
                std::mem::size_of::<SERVICE_STATUS_PROCESS>() as u32,
                &mut needed,
            )
        };
        if ok == 0 {
            return ServiceState::Unknown;
        }
        match status.dwCurrentState {
            SERVICE_RUNNING => ServiceState::Running,
            SERVICE_STOPPED => ServiceState::Stopped,
            SERVICE_START_PENDING | SERVICE_STOP_PENDING => ServiceState::Pending,
            _ => ServiceState::Unknown,
        }
    }

    /// Verify `path` is not a reparse point and has a non-null DACL whose
    /// effective write/modify ACEs grant access only to LocalSystem,
    /// Builtin Administrators, or TrustedInstaller.
    fn is_trusted_writer_sid(sid: *mut core::ffi::c_void) -> bool {
        use windows_sys::Win32::Security::{
            CreateWellKnownSid, EqualSid, GetSidIdentifierAuthority, GetSidSubAuthority,
            GetSidSubAuthorityCount, IsValidSid, WinBuiltinAdministratorsSid, WinLocalSystemSid,
            SECURITY_MAX_SID_SIZE,
        };
        if sid.is_null() || unsafe { IsValidSid(sid) } == 0 {
            return false;
        }
        for well_known in [WinLocalSystemSid, WinBuiltinAdministratorsSid] {
            let mut buf = [0u8; SECURITY_MAX_SID_SIZE as usize];
            let mut size = buf.len() as u32;
            if unsafe {
                CreateWellKnownSid(
                    well_known,
                    std::ptr::null_mut(),
                    buf.as_mut_ptr().cast(),
                    &mut size,
                )
            } != 0
                && unsafe { EqualSid(sid, buf.as_mut_ptr().cast()) } != 0
            {
                return true;
            }
        }
        // NT SERVICE\TrustedInstaller: S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464
        const TI_SUBS: [u32; 6] = [
            80, 956008885, 3418522649, 1831038044, 1853292631, 2271478464,
        ];
        unsafe {
            let auth = GetSidIdentifierAuthority(sid);
            let count = GetSidSubAuthorityCount(sid);
            if auth.is_null() || count.is_null() || *count as usize != TI_SUBS.len() {
                return false;
            }
            if (*auth).Value != [0, 0, 0, 0, 0, 5] {
                return false;
            }
            for (i, expected) in TI_SUBS.iter().enumerate() {
                let sub = GetSidSubAuthority(sid, i as u32);
                if sub.is_null() || *sub != *expected {
                    return false;
                }
            }
        }
        true
    }

    fn ensure_admin_only_path(path: &Path) -> Result<(), ServiceError> {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Foundation::{GENERIC_ALL, GENERIC_WRITE};
        use windows_sys::Win32::Security::{
            AclSizeInformation, GetAce, GetAclInformation, GetFileSecurityW,
            GetSecurityDescriptorDacl, ACCESS_ALLOWED_ACE, ACL_SIZE_INFORMATION,
            DACL_SECURITY_INFORMATION, INHERIT_ONLY_ACE,
        };
        const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
        use windows_sys::Win32::Storage::FileSystem::{
            DELETE, FILE_APPEND_DATA, FILE_ATTRIBUTE_REPARSE_POINT, FILE_WRITE_ATTRIBUTES,
            FILE_WRITE_DATA, FILE_WRITE_EA, WRITE_DAC, WRITE_OWNER,
        };
        let meta = std::fs::symlink_metadata(path).map_err(ServiceError::Io)?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(ServiceError::UnsafePath);
        }
        let wpath = wide(&path.to_string_lossy());
        let mut needed = 0u32;
        unsafe {
            GetFileSecurityW(
                wpath.as_ptr(),
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                0,
                &mut needed,
            );
        }
        if needed == 0 {
            return Err(last_error());
        }
        let mut sd = vec![0u8; needed as usize];
        let ok = unsafe {
            GetFileSecurityW(
                wpath.as_ptr(),
                DACL_SECURITY_INFORMATION,
                sd.as_mut_ptr().cast(),
                needed,
                &mut needed,
            )
        };
        if ok == 0 {
            return Err(last_error());
        }
        let mut present = 0i32;
        let mut defaulted = 0i32;
        let mut dacl = std::ptr::null_mut();
        if unsafe {
            GetSecurityDescriptorDacl(
                sd.as_mut_ptr().cast(),
                &mut present,
                &mut dacl,
                &mut defaulted,
            )
        } == 0
        {
            return Err(last_error());
        }
        // A NULL DACL grants everyone full access.
        if present == 0 || dacl.is_null() {
            return Err(ServiceError::UnsafePath);
        }
        let mut size_info = ACL_SIZE_INFORMATION::default();
        if unsafe {
            GetAclInformation(
                dacl,
                (&mut size_info as *mut ACL_SIZE_INFORMATION).cast(),
                std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
                AclSizeInformation,
            )
        } == 0
        {
            return Err(last_error());
        }
        let write_mask = GENERIC_ALL
            | GENERIC_WRITE
            | FILE_WRITE_DATA
            | FILE_APPEND_DATA
            | FILE_WRITE_ATTRIBUTES
            | FILE_WRITE_EA
            | WRITE_DAC
            | WRITE_OWNER
            | DELETE;
        for i in 0..size_info.AceCount {
            let mut ace_ptr = std::ptr::null_mut();
            if unsafe { GetAce(dacl, i, &mut ace_ptr) } == 0 || ace_ptr.is_null() {
                return Err(ServiceError::UnsafePath);
            }
            let ace = unsafe { &*(ace_ptr as *const ACCESS_ALLOWED_ACE) };
            if ace.Header.AceType != ACCESS_ALLOWED_ACE_TYPE {
                continue;
            }
            if ace.Header.AceFlags & INHERIT_ONLY_ACE as u8 != 0 {
                continue;
            }
            if ace.Mask & write_mask == 0 {
                continue;
            }
            let sid = std::ptr::addr_of!(ace.SidStart) as *mut core::ffi::c_void;
            if !is_trusted_writer_sid(sid) {
                return Err(ServiceError::UnsafePath);
            }
        }
        Ok(())
    }

    pub(crate) fn install(data_dir: &Path) -> Result<(), ServiceError> {
        // Encrypted profiles require PROXYFILTER_PASSPHRASE_FILE and cannot start unattended via SCM.
        if proxyfilter_core::PersistenceStore::new(data_dir)
            .is_encrypted()
            .unwrap_or(false)
        {
            return Err(ServiceError::EncryptedProfile);
        }
        let exe = std::env::current_exe().map_err(ServiceError::Io)?;
        ensure_admin_only_path(&exe)?;
        if let Some(parent) = exe.parent() {
            ensure_admin_only_path(parent)?;
        }
        ensure_admin_only_path(data_dir)?;
        let scm = open_manager(SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE)?;
        let command = wide(&service_command(&exe, data_dir));
        let name = wide(SERVICE_NAME);
        let display = wide(SERVICE_DISPLAY);
        // If already registered, leave configuration intact and succeed cleanly.
        if let Some(_existing) = open_service(&scm, SERVICE_QUERY_STATUS)? {
            return Ok(());
        }
        // SAFETY: strings are NUL-terminated UTF-16 buffers.
        let svc = unsafe {
            CreateServiceW(
                scm.0,
                name.as_ptr(),
                display.as_ptr(),
                SERVICE_QUERY_STATUS | SERVICE_START | SERVICE_CHANGE_CONFIG,
                SERVICE_WIN32_OWN_PROCESS,
                SERVICE_AUTO_START,
                SERVICE_ERROR_NORMAL,
                command.as_ptr(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        if svc.is_null() {
            return Err(last_error());
        }
        let guard = Handle(svc);
        configure_recovery(&guard);
        Ok(())
    }

    /// Configures Windows SCM automatic service restart on unexpected termination
    /// (1s -> 5s -> 15s backoff, reset counter every 24h) and sets a human-readable description.
    fn configure_recovery(svc: &Handle) {
        let mut actions = [
            SC_ACTION {
                Type: SC_ACTION_RESTART,
                Delay: 1_000,
            },
            SC_ACTION {
                Type: SC_ACTION_RESTART,
                Delay: 5_000,
            },
            SC_ACTION {
                Type: SC_ACTION_RESTART,
                Delay: 15_000,
            },
        ];
        let failure = SERVICE_FAILURE_ACTIONSW {
            dwResetPeriod: 86_400,
            lpRebootMsg: std::ptr::null_mut(),
            lpCommand: std::ptr::null_mut(),
            cActions: actions.len() as u32,
            lpsaActions: actions.as_mut_ptr(),
        };
        // SAFETY: `failure` references `actions` on the stack for the duration of this call.
        unsafe {
            let _ = ChangeServiceConfig2W(
                svc.0,
                SERVICE_CONFIG_FAILURE_ACTIONS,
                (&failure as *const SERVICE_FAILURE_ACTIONSW).cast(),
            );
        }
        let mut desc_buf = wide("ProxyFilter background traffic routing service");
        let desc = SERVICE_DESCRIPTIONW {
            lpDescription: desc_buf.as_mut_ptr(),
        };
        unsafe {
            let _ = ChangeServiceConfig2W(
                svc.0,
                SERVICE_CONFIG_DESCRIPTION,
                (&desc as *const SERVICE_DESCRIPTIONW).cast(),
            );
        }
    }

    pub(crate) fn start() -> Result<(), ServiceError> {
        let scm = open_manager(SC_MANAGER_CONNECT)?;
        let Some(svc) = open_service(&scm, SERVICE_START | SERVICE_QUERY_STATUS)? else {
            return Err(ServiceError::Io(io::Error::from(io::ErrorKind::NotFound)));
        };
        // SAFETY: zero extra arguments passed.
        if unsafe { StartServiceW(svc.0, 0, std::ptr::null()) } == 0 {
            let code = unsafe { GetLastError() };
            if code != ERROR_SERVICE_ALREADY_RUNNING {
                return Err(if code == ERROR_ACCESS_DENIED {
                    ServiceError::AccessDenied
                } else {
                    ServiceError::Io(io::Error::from_raw_os_error(code as i32))
                });
            }
        }
        Ok(())
    }

    pub(crate) fn stop() -> Result<(), ServiceError> {
        let scm = open_manager(SC_MANAGER_CONNECT)?;
        let Some(svc) = open_service(&scm, SERVICE_STOP | SERVICE_QUERY_STATUS)? else {
            return Ok(());
        };
        let mut status = SERVICE_STATUS::default();
        // SAFETY: SCM writes updated state into `status`.
        if unsafe { ControlService(svc.0, SERVICE_CONTROL_STOP, &mut status) } == 0 {
            return Err(last_error());
        }
        Ok(())
    }

    pub(crate) fn uninstall() -> Result<(), ServiceError> {
        let scm = open_manager(SC_MANAGER_CONNECT)?;
        let Some(svc) = open_service(&scm, DELETE_ACCESS | SERVICE_STOP | SERVICE_QUERY_STATUS)?
        else {
            return Ok(());
        };
        let mut ignored = SERVICE_STATUS::default();
        // SAFETY: attempt stop first; `DeleteService` marks for removal either way.
        unsafe { ControlService(svc.0, SERVICE_CONTROL_STOP, &mut ignored) };
        if unsafe { DeleteService(svc.0) } == 0 {
            return Err(last_error());
        }
        Ok(())
    }

    struct DispatchContext {
        data_dir: PathBuf,
        passphrase: Mutex<Option<Zeroizing<String>>>,
        stop_flag: AtomicBool,
        pair: (Mutex<bool>, Condvar),
    }

    static DISPATCH: OnceLock<DispatchContext> = OnceLock::new();
    static STATUS_HANDLE: OnceLock<isize> = OnceLock::new();

    fn set_state_specific(
        handle: SERVICE_STATUS_HANDLE,
        state: u32,
        exit_code: u32,
        specific_code: u32,
    ) {
        let status = SERVICE_STATUS {
            dwServiceType: SERVICE_WIN32_OWN_PROCESS,
            dwCurrentState: state,
            dwControlsAccepted: if state == SERVICE_RUNNING {
                SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
            } else {
                0
            },
            dwWin32ExitCode: exit_code,
            dwServiceSpecificExitCode: specific_code,
            dwCheckPoint: 0,
            dwWaitHint: 2000,
        };
        // SAFETY: `handle` came from `RegisterServiceCtrlHandlerExW`.
        unsafe { SetServiceStatus(handle, &status) };
    }

    fn set_state(handle: SERVICE_STATUS_HANDLE, state: u32, exit_code: u32) {
        set_state_specific(handle, state, exit_code, 0);
    }

    unsafe extern "system" fn control_handler(
        control: u32,
        _event_type: u32,
        _event_data: *mut core::ffi::c_void,
        _context: *mut core::ffi::c_void,
    ) -> u32 {
        if matches!(control, SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN) {
            if let Some(handle) = STATUS_HANDLE.get() {
                set_state(*handle as SERVICE_STATUS_HANDLE, SERVICE_STOP_PENDING, 0);
            }
            if let Some(ctx) = DISPATCH.get() {
                ctx.stop_flag.store(true, Ordering::Release);
                let (lock, cv) = &ctx.pair;
                *lock.lock().unwrap_or_else(|e| e.into_inner()) = true;
                cv.notify_all();
            }
        }
        NO_ERROR
    }

    unsafe extern "system" fn service_main(_argc: u32, _argv: *mut windows_sys::core::PWSTR) {
        let name = wide(SERVICE_NAME);
        let handle = unsafe {
            RegisterServiceCtrlHandlerExW(name.as_ptr(), Some(control_handler), std::ptr::null())
        };
        if handle.is_null() {
            return;
        }
        let _ = STATUS_HANDLE.set(handle as isize);
        set_state(handle, SERVICE_START_PENDING, 0);

        let Some(ctx) = DISPATCH.get() else {
            set_state(handle, SERVICE_STOPPED, 1);
            return;
        };

        let mut passphrase = ctx
            .passphrase
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if passphrase.is_none()
            && proxyfilter_core::PersistenceStore::new(&ctx.data_dir)
                .is_encrypted()
                .unwrap_or(false)
        {
            match crate::core::passphrase::resolve_cli_passphrase(true) {
                Ok(pw) => passphrase = Some(pw),
                Err(_) => {
                    // ERROR_SERVICE_SPECIFIC_ERROR = 1066; report PF1048 cleanly to SCM.
                    set_state_specific(handle, SERVICE_STOPPED, 1066, 1048);
                    return;
                }
            }
        }
        let boot = UnifiedCore::boot_process_with_passphrase(
            ctx.data_dir.clone(),
            passphrase.as_deref().map(String::as_str),
        );
        drop(passphrase);
        let Ok(core) = boot else {
            set_state(handle, SERVICE_STOPPED, 1);
            return;
        };
        set_state(handle, SERVICE_RUNNING, 0);

        // A remote shutdown ends the service the same way a stop control does.
        let server = crate::ipc::serve(
            &core,
            proxyfilter_core::ipc::RunMode::Service,
            std::sync::Arc::new(|| {
                if let Some(ctx) = DISPATCH.get() {
                    ctx.stop_flag.store(true, Ordering::Release);
                    let (lock, cv) = &ctx.pair;
                    *lock.lock().unwrap_or_else(|e| e.into_inner()) = true;
                    cv.notify_all();
                }
            }),
        );
        let (lock, cv) = &ctx.pair;
        let mut stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
        while !*stopped && !ctx.stop_flag.load(Ordering::Acquire) {
            stopped = cv.wait(stopped).unwrap_or_else(|e| e.into_inner());
        }
        drop(stopped);
        drop(server);

        let exit_code = u32::from(core.shutdown().is_err());
        set_state(handle, SERVICE_STOPPED, exit_code);
    }

    pub(crate) fn run_dispatcher(
        data_dir: PathBuf,
        passphrase: Option<zeroize::Zeroizing<String>>,
    ) -> anyhow::Result<()> {
        let _ = DISPATCH.set(DispatchContext {
            data_dir,
            passphrase: Mutex::new(passphrase),
            stop_flag: AtomicBool::new(false),
            pair: (Mutex::new(false), Condvar::new()),
        });
        let name = wide(SERVICE_NAME);
        let table = [
            SERVICE_TABLE_ENTRYW {
                lpServiceName: name.as_ptr().cast_mut(),
                lpServiceProc: Some(service_main),
            },
            SERVICE_TABLE_ENTRYW {
                lpServiceName: std::ptr::null_mut(),
                lpServiceProc: None,
            },
        ];
        // SAFETY: terminated two-element `SERVICE_TABLE_ENTRYW` array as documented by Win32.
        if unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod imp {
    use super::ServiceState;
    use std::io;
    use std::path::PathBuf;

    pub(crate) fn query_status() -> ServiceState {
        ServiceState::NotInstalled
    }
    pub(crate) fn run_dispatcher(
        _: PathBuf,
        _: Option<zeroize::Zeroizing<String>>,
    ) -> anyhow::Result<()> {
        Err(io::Error::from(io::ErrorKind::Unsupported).into())
    }
}

pub(crate) fn query_status() -> ServiceState {
    imp::query_status()
}
#[cfg(windows)]
pub(crate) fn install(data_dir: &Path) -> Result<(), ServiceError> {
    imp::install(data_dir)
}
#[cfg(windows)]
pub(crate) fn start() -> Result<(), ServiceError> {
    imp::start()
}
#[cfg(windows)]
pub(crate) fn stop() -> Result<(), ServiceError> {
    imp::stop()
}
#[cfg(windows)]
pub(crate) fn uninstall() -> Result<(), ServiceError> {
    imp::uninstall()
}
pub(crate) fn run_dispatcher(
    data_dir: PathBuf,
    passphrase: Option<Zeroizing<String>>,
) -> anyhow::Result<()> {
    imp::run_dispatcher(data_dir, passphrase)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[cfg(windows)]
    #[test]
    fn service_command_binds_service_flag_and_data_dir() {
        let exe = PathBuf::from(r"C:\Program Files\ProxyFilterGUI\proxyfilter.exe");
        let dir = PathBuf::from(r"C:\Data\Proxy Filter");
        assert_eq!(
            service_command(&exe, &dir),
            r#""C:\Program Files\ProxyFilterGUI\proxyfilter.exe" --service --data-dir "C:\Data\Proxy Filter""#
        );
    }
}
