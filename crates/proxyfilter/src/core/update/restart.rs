//! Getting the program back after an update, and, on Windows, starting an
//! installer with the signed-in user's own rights rather than an
//! administrator's.

use std::{ffi::OsString, path::Path, path::PathBuf, process::Command, time::Duration};

/// What the next copy of the program should pick up.
#[derive(Debug, Clone, Default)]
pub(crate) struct Restart {
    /// The engine was running, so it is started again.
    pub(crate) engine_running: bool,
    /// Only when the program was told to use another data directory.
    pub(crate) data_dir: Option<PathBuf>,
}

impl Restart {
    /// The flags the replaced portable program is started with.
    pub(super) fn arguments(&self, waiting_for: u32) -> Vec<OsString> {
        let mut args: Vec<OsString> = vec!["--after-update".into(), waiting_for.to_string().into()];
        if self.engine_running {
            args.extend(["--auto-activate".into(), "engine:start".into()]);
        }
        if let Some(dir) = &self.data_dir {
            args.extend(["--data-dir".into(), dir.into()]);
        }
        args
    }

    /// The installer's own flags: `/UPDATE` skips its questions and opens the
    /// program again when it is done.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(super) fn installer_flags(&self, waiting_for: u32, as_admin: bool) -> String {
        let mut flags = format!("/UPDATE /WAITPID={waiting_for}");
        if as_admin {
            flags.push_str(" /ADMIN");
        }
        if self.engine_running {
            flags.push_str(" /ENGINE");
        }
        // A Windows path cannot hold a quote. Double trailing backslashes so
        // they cannot escape the closing quote under CommandLineToArgvW rules.
        if let Some(dir) = self.data_dir.as_ref().and_then(|dir| dir.to_str()) {
            let trailing = dir.bytes().rev().take_while(|b| *b == b'\\').count();
            flags.push_str(&format!(" /DATADIR=\"{dir}{}\"", "\\".repeat(trailing)));
        }
        flags
    }

    /// Start the program that now stands at `exe`.
    pub(super) fn launch(&self, exe: &Path) -> std::io::Result<()> {
        Command::new(exe)
            .args(self.arguments(std::process::id()))
            // The AppImage runtime sets these for the copy it mounts.
            .env_remove("APPIMAGE")
            .env_remove("APPDIR")
            .spawn()
            .map(drop)
    }
}

/// Wait for the copy that started this one to leave, so that the data
/// directory is free. Gives up after half a minute.
pub(crate) fn wait_for_exit(process: u32) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
        };
        // SAFETY: a handle is used only when it was opened, and closed once.
        unsafe {
            let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, process);
            if !handle.is_null() {
                WaitForSingleObject(handle, Duration::from_secs(30).as_millis() as u32);
                CloseHandle(handle);
            }
        }
    }
    #[cfg(unix)]
    {
        let Ok(process) = libc::pid_t::try_from(process) else {
            return;
        };
        for _ in 0..300 {
            // SAFETY: signal 0 only asks whether the process is there.
            if process <= 1 || unsafe { libc::kill(process, 0) } != 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Who an installer should run as when this process has administrator rights.
#[cfg(windows)]
pub(super) enum Signed {
    /// The desktop runs with fewer rights: start it as that user.
    Limited(ShellToken),
    /// The whole session has administrator rights (the built-in Administrator,
    /// or UAC switched off), so there is nothing lower to step down to.
    SameRights,
}

#[cfg(windows)]
pub(super) struct ShellToken(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for ShellToken {
    fn drop(&mut self) {
        // SAFETY: the token was opened by `signed_in_user` and is closed once.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

/// The rights of the desktop the user is signed in to, read from its shell.
/// `None` when there is no shell to ask.
#[cfg(windows)]
pub(super) fn signed_in_user() -> Option<Signed> {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{
        DuplicateTokenEx, GetTokenInformation, SecurityImpersonation, TokenElevation, TokenPrimary,
        TOKEN_ADJUST_DEFAULT, TOKEN_ADJUST_SESSIONID, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE,
        TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};

    // SAFETY: every handle is checked before use and closed on each path; the
    // out parameters are local values of the sizes the calls are told.
    unsafe {
        let window = GetShellWindow();
        if window.is_null() {
            return None;
        }
        let mut id = 0;
        GetWindowThreadProcessId(window, &mut id);
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if process.is_null() {
            return None;
        }
        let mut token: HANDLE = std::ptr::null_mut();
        let opened = OpenProcessToken(process, TOKEN_DUPLICATE | TOKEN_QUERY, &mut token);
        CloseHandle(process);
        if opened == 0 {
            return None;
        }
        let token = ShellToken(token);
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut size = 0;
        let read = GetTokenInformation(
            token.0,
            TokenElevation,
            (&raw mut elevation).cast(),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        );
        if read == 0 {
            return None;
        }
        if elevation.TokenIsElevated != 0 {
            return Some(Signed::SameRights);
        }
        let mut primary: HANDLE = std::ptr::null_mut();
        let access = TOKEN_QUERY
            | TOKEN_DUPLICATE
            | TOKEN_ASSIGN_PRIMARY
            | TOKEN_ADJUST_DEFAULT
            | TOKEN_ADJUST_SESSIONID;
        let copied = DuplicateTokenEx(
            token.0,
            access,
            std::ptr::null(),
            SecurityImpersonation,
            TokenPrimary,
            &mut primary,
        );
        (copied != 0).then(|| Signed::Limited(ShellToken(primary)))
    }
}

/// Start `program` as the holder of `token`. `flags` is the rest of the command
/// line, already quoted.
#[cfg(windows)]
pub(super) fn spawn_as(
    token: &ShellToken,
    program: &Path,
    flags: &str,
    directory: &Path,
) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        CreateProcessWithTokenW, PROCESS_INFORMATION, STARTUPINFOW,
    };

    let wide = |text: &std::ffi::OsStr| -> Vec<u16> { text.encode_wide().chain([0]).collect() };
    let application = wide(program.as_os_str());
    let mut line = OsString::from("\"");
    line.push(program);
    line.push("\" ");
    line.push(flags);
    let mut line = wide(&line);
    let directory = wide(directory.as_os_str());
    // SAFETY: the strings are terminated and outlive the call, the structures
    // are zeroed with their size set, and the returned handles are closed.
    unsafe {
        let mut startup: STARTUPINFOW = std::mem::zeroed();
        startup.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        let mut process: PROCESS_INFORMATION = std::mem::zeroed();
        let started = CreateProcessWithTokenW(
            token.0,
            0,
            application.as_ptr(),
            line.as_mut_ptr(),
            0,
            std::ptr::null(),
            directory.as_ptr(),
            &startup,
            &mut process,
        );
        if started == 0 {
            return Err(std::io::Error::last_os_error());
        }
        CloseHandle(process.hThread);
        CloseHandle(process.hProcess);
    }
    Ok(())
}
