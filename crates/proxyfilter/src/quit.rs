//! Closing a running copy for the installer and the uninstaller.
//!
//! `--quit-installed <program>` closes every copy started from that file in a
//! signed-in session, so the file can be replaced or removed; `--check` only
//! reports. Copies started from other folders, and the boot service in session
//! 0, are left alone. Nothing is printed: the exit code is the answer.
//!
//! A copy is asked to leave the way its tray menu would, then told that the
//! session is ending so it restores system settings, and only then ended. The
//! cleanup watcher of an ended copy gets time to undo the rest.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_INVALID_PARAMETER, HANDLE, HWND, WAIT_TIMEOUT,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, TerminateProcess,
    WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetWindowThreadProcessId, PostMessageW, SendMessageTimeoutW, SMTO_ABORTIFHUNG,
    WM_APP, WM_ENDSESSION,
};

/// The tray's hidden window, and the message that asks its program to exit.
/// Windows does not let a lower-privileged process send it to an elevated copy.
pub(crate) const TRAY_CLASS: &str = "ProxyFilterTrayWindow";
pub(crate) const TRAY_QUIT: u32 = WM_APP + 6;
/// The hidden window that hears the session end (`core::session_end`).
pub(crate) const SESSION_END_CLASS: &str = "ProxyFilterGUI.SessionEnd";

const COMMAND: &str = "--quit-installed";
/// Some copy from that file is still running.
const RUNNING: u8 = 3;
/// How long a copy gets to leave on its own.
const LEAVE: Duration = Duration::from_secs(10);
/// How long it gets to restore settings when told that the session is ending.
const RESTORE_MS: u32 = 20_000;

/// `None` when `args` are not this command.
pub(crate) fn run_command(args: &[OsString]) -> Option<ExitCode> {
    if args.first().is_none_or(|first| first != COMMAND) {
        return None;
    }
    let (program, check) = match args {
        [_, program] => (program, false),
        [_, program, flag] if flag == "--check" => (program, true),
        _ => return Some(ExitCode::from(2)),
    };
    let target = Target::new(Path::new(program));
    let left = if check {
        !target.running().is_empty() || !target.browsers().is_empty()
    } else {
        !(close(&target) && target.end_browsers())
    };
    Some(ExitCode::from(if left { RUNNING } else { 0 }))
}

struct Target {
    path: PathBuf,
}

/// One running copy. `handle` is null when this process may not even look at it.
struct Copy {
    id: u32,
    handle: HANDLE,
    may_end: bool,
    started: u64,
}

impl Drop for Copy {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: the handle is ours and closed once.
            unsafe { CloseHandle(self.handle) };
        }
    }
}

impl Target {
    fn new(program: &Path) -> Self {
        Self {
            path: std::fs::canonicalize(program).unwrap_or_else(|_| program.to_path_buf()),
        }
    }

    /// The processes of the browser installed beside the program. They hold
    /// its files open and keep a window on screen after the program has gone.
    fn browsers(&self) -> Vec<Copy> {
        let folder = self.path.with_file_name(crate::BROWSER_FOLDER);
        if !folder.is_dir() {
            return Vec::new();
        }
        let folder = std::fs::canonicalize(&folder).unwrap_or(folder);
        let folder = format!("{}\\", normalized_path(&folder).trim_end_matches('\\'));
        processes(|_| true)
            .into_iter()
            .filter(|&id| session_of(id) != Some(0))
            .filter_map(|id| {
                // SAFETY: a plain call; a null result is handled.
                let rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE;
                let handle = unsafe { OpenProcess(rights, 0, id) };
                if handle.is_null() {
                    return None;
                }
                let copy = Copy {
                    id,
                    handle,
                    may_end: true,
                    started: 0,
                };
                let image = image_of(copy.handle)?;
                let image = std::fs::canonicalize(&image).unwrap_or(image);
                normalized_path(&image).starts_with(&folder).then_some(copy)
            })
            .collect()
    }

    /// End the bundled browser. It only shows this program's window, so it has
    /// nothing to save. Whether all of it is gone afterwards.
    fn end_browsers(&self) -> bool {
        let deadline = Instant::now() + LEAVE;
        loop {
            let left = self.browsers();
            if left.is_empty() || Instant::now() >= deadline {
                return left.is_empty();
            }
            for copy in &left {
                // SAFETY: the handle was opened with the right to terminate.
                unsafe { TerminateProcess(copy.handle, 0) };
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// Copies from this file outside session 0, oldest first, without this one.
    fn running(&self) -> Vec<Copy> {
        let Some(name) = self.path.file_name().and_then(|name| name.to_str()) else {
            return Vec::new();
        };
        let mut found: Vec<Copy> = processes(|exe| exe.eq_ignore_ascii_case(name))
            .into_iter()
            .filter(|&id| id != std::process::id() && session_of(id) != Some(0))
            .filter_map(|id| self.open(id))
            .collect();
        found.sort_by_key(|copy| copy.started);
        found
    }

    /// `None` when the process runs from another file or has just ended.
    fn open(&self, id: u32) -> Option<Copy> {
        const LOOK: u32 = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
        // SAFETY: plain calls; a null result is handled.
        let (mut handle, mut may_end) = (
            unsafe { OpenProcess(LOOK | PROCESS_TERMINATE, 0, id) },
            true,
        );
        if handle.is_null() {
            may_end = false;
            // SAFETY: as above.
            handle = unsafe { OpenProcess(LOOK, 0, id) };
            // A process that ended after it was listed no longer opens. It is
            // not another account's copy, so it must not count as one.
            // SAFETY: reads the calling thread's last error.
            if handle.is_null() && unsafe { GetLastError() } == ERROR_INVALID_PARAMETER {
                return None;
            }
        }
        let mut copy = Copy {
            id,
            handle,
            may_end,
            started: 0,
        };
        // Another account's copy cannot be identified. Count it, so that files
        // are not replaced under it.
        if copy.handle.is_null() {
            return Some(copy);
        }
        let image = image_of(copy.handle)?;
        let image = std::fs::canonicalize(&image).unwrap_or(image);
        if !same_path(&image, &self.path) {
            return None;
        }
        let mut times = [Default::default(); 4];
        let [created, exited, kernel, user] = &mut times;
        // SAFETY: the handle may query and all four results are writable.
        if unsafe { GetProcessTimes(copy.handle, created, exited, kernel, user) } != 0 {
            copy.started =
                u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime);
        }
        Some(copy)
    }

    /// Wait up to `limit` for every copy to go; what is left otherwise.
    fn wait(&self, limit: Duration) -> Vec<Copy> {
        let deadline = Instant::now() + limit;
        loop {
            let left = self.running();
            if left.is_empty() || Instant::now() >= deadline {
                return left;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

/// End the browser that shipped beside this program, if it did.
#[cfg(feature = "web-shell")]
pub(crate) fn end_bundled_browser() {
    if let Ok(program) = std::env::current_exe() {
        Target::new(&program).end_browsers();
    }
}

/// Whether every copy is gone afterwards.
fn close(target: &Target) -> bool {
    let copies = target.running();
    if copies.is_empty() {
        return true;
    }
    // A copy run as administrator can only be closed by one of us run the same.
    if copies.iter().all(|copy| !copy.may_end) {
        return false;
    }
    for window in windows_of(TRAY_CLASS, &copies) {
        // SAFETY: posting a message without pointers to a window that exists or
        // has just gone.
        unsafe { PostMessageW(window, TRAY_QUIT, 0, 0) };
    }
    let copies = target.wait(LEAVE);
    let restore_deadline = Instant::now() + Duration::from_millis(u64::from(RESTORE_MS));
    for window in windows_of(SESSION_END_CLASS, &copies) {
        let remaining = restore_deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let timeout_ms = remaining.as_millis().min(u128::from(u32::MAX)) as u32;
        let mut reply = 0usize;
        // SAFETY: no pointers are passed and `reply` is writable.
        unsafe {
            SendMessageTimeoutW(
                window,
                WM_ENDSESSION,
                1,
                0,
                SMTO_ABORTIFHUNG,
                timeout_ms,
                &mut reply,
            )
        };
    }
    // The oldest is the program itself; its watcher is younger and leaves by
    // itself once it has cleaned up. Skip copies we may not terminate so other
    // reachable copies are still closed, then report whether any remain.
    let mut copies = copies;
    for _ in 0..4 {
        if copies.is_empty() {
            return true;
        }
        let mut ended_any = false;
        for copy in copies.iter().filter(|copy| copy.may_end) {
            ended_any = true;
            // SAFETY: the handle was opened with the right to terminate and wait.
            unsafe {
                TerminateProcess(copy.handle, 1);
                if WaitForSingleObject(copy.handle, 5_000) != WAIT_TIMEOUT {
                    break;
                }
            }
        }
        if !ended_any {
            return false;
        }
        copies = target.wait(LEAVE);
    }
    copies.is_empty()
}

fn normalized_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}").to_lowercase()
    } else {
        text.strip_prefix(r"\\?\").unwrap_or(&text).to_lowercase()
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    normalized_path(a) == normalized_path(b)
}

/// The processes whose program name `wanted` accepts.
fn processes(wanted: impl Fn(&str) -> bool) -> Vec<u32> {
    let mut found = Vec::new();
    // SAFETY: the snapshot is checked, `entry` carries its own size, and the
    // handle is closed once.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            return found;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry) != 0;
        while more {
            let end = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            if wanted(&String::from_utf16_lossy(&entry.szExeFile[..end])) {
                found.push(entry.th32ProcessID);
            }
            more = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    found
}

fn session_of(id: u32) -> Option<u32> {
    let mut session = 0;
    // SAFETY: `session` is writable.
    (unsafe { ProcessIdToSessionId(id, &mut session) } != 0).then_some(session)
}

fn image_of(process: HANDLE) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let mut text = vec![0u16; 32_768];
    let mut len = text.len() as u32;
    // SAFETY: `len` is the buffer's size and receives the length written.
    let ok = unsafe { QueryFullProcessImageNameW(process, 0, text.as_mut_ptr(), &mut len) };
    (ok != 0).then(|| OsString::from_wide(&text[..len as usize]).into())
}

/// The windows of `class` that belong to one of `copies`.
fn windows_of(class: &str, copies: &[Copy]) -> Vec<HWND> {
    let class = crate::wide(class);
    let mut found = Vec::new();
    let mut after: HWND = std::ptr::null_mut();
    loop {
        // SAFETY: the class name is NUL-terminated; a stale `after` ends the walk.
        after = unsafe {
            FindWindowExW(
                std::ptr::null_mut(),
                after,
                class.as_ptr(),
                std::ptr::null(),
            )
        };
        if after.is_null() {
            return found;
        }
        let mut owner = 0;
        // SAFETY: `owner` is writable.
        unsafe { GetWindowThreadProcessId(after, &mut owner) };
        if copies.iter().any(|copy| copy.id == owner) {
            found.push(after);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{close, Target};

    #[test]
    fn this_process_and_other_files_are_not_closed() {
        let dir = tempfile::tempdir().unwrap();
        let own = std::env::current_exe().unwrap();
        // The same name in another folder: nothing to report or close.
        let elsewhere = Target::new(&dir.path().join(own.file_name().unwrap()));
        assert!(elsewhere.running().is_empty());
        assert!(close(&elsewhere));
        // Other tests may be running from this file, so only look at it.
        let copies = Target::new(&own).running();
        assert!(copies.iter().all(|copy| copy.id != std::process::id()));
    }
}
