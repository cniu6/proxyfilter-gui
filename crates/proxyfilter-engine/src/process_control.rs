//! Platform-gated process control for the Connections page.
//!
//! Guards against terminating the app itself, critical OS processes, or a
//! recycled PID whose running identity no longer matches what the user saw.

use anyhow::{bail, ensure, Result};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Reason a process cannot be stopped or restarted safely.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlBlock {
    UnknownPid,
    SelfProcess,
    ProtectedSystem,
    MissingExecutable,
}

/// Validates whether stopping `pid` / `name` is allowed.
pub fn stop_blocker(pid: u32, name: &str) -> Option<ControlBlock> {
    if pid == 0 {
        return Some(ControlBlock::UnknownPid);
    }
    if pid == std::process::id() {
        return Some(ControlBlock::SelfProcess);
    }
    if is_protected_process(pid, name) {
        return Some(ControlBlock::ProtectedSystem);
    }
    None
}

/// Validates whether restarting `pid` / `name` / `path` is allowed.
pub fn restart_blocker(pid: u32, name: &str, path: &str) -> Option<ControlBlock> {
    if let Some(block) = stop_blocker(pid, name) {
        return Some(block);
    }
    let candidate = Path::new(path);
    if path.trim().is_empty() || !candidate.is_absolute() || !candidate.is_file() {
        return Some(ControlBlock::MissingExecutable);
    }
    None
}

/// Returns `true` for OS kernel/session processes that must never be killed.
pub fn is_protected_process(pid: u32, name: &str) -> bool {
    let base = file_stem_lower(name);
    #[cfg(windows)]
    {
        if pid <= 4 {
            return true;
        }
        matches!(
            base.as_str(),
            "system"
                | "idle"
                | "registry"
                | "memory compression"
                | "smss.exe"
                | "csrss.exe"
                | "wininit.exe"
                | "winlogon.exe"
                | "services.exe"
                | "lsass.exe"
                | "lsaiso.exe"
                | "dwm.exe"
                | "fontdrvhost.exe"
                | "svchost.exe"
                | "explorer.exe"
                | "winpeshl.exe"
                | "sihost.exe"
        )
    }
    #[cfg(unix)]
    {
        if pid <= 1 {
            return true;
        }
        matches!(
            base.as_str(),
            "systemd"
                | "init"
                | "launchd"
                | "kernel_task"
                | "windowserver"
                | "loginwindow"
                | "dbus-daemon"
                | "sshd"
        )
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (pid, base);
        true
    }
}

fn file_stem_lower(raw: &str) -> String {
    raw.rsplit(['/', '\\'])
        .next()
        .unwrap_or(raw)
        .trim()
        .to_ascii_lowercase()
}

fn identity_matches(
    expected_name: &str,
    expected_path: &str,
    live_name: &str,
    live_path: &str,
) -> bool {
    if !expected_path.trim().is_empty() && !live_path.trim().is_empty() {
        let same = if cfg!(windows) {
            expected_path.eq_ignore_ascii_case(live_path)
        } else {
            expected_path == live_path
        };
        if same {
            return true;
        }
        return false;
    }
    let exp = file_stem_lower(expected_name);
    let live = file_stem_lower(live_name);
    !exp.is_empty() && exp == live
}

fn verify_live_target(
    pid: u32,
    expected_name: &str,
    expected_path: &str,
) -> Result<Option<PathBuf>> {
    if let Some(reason) = stop_blocker(pid, expected_name) {
        bail!("cannot control process ({reason:?})");
    }
    let Some(live) = crate::process::process_by_pid(pid, "") else {
        bail!("process no longer running");
    };
    if is_protected_process(pid, &live.name) {
        bail!("cannot control protected system process");
    }
    ensure!(
        identity_matches(expected_name, expected_path, &live.name, &live.path),
        "process identity changed; aborting for safety"
    );
    let exe = (!live.path.trim().is_empty())
        .then(|| PathBuf::from(&live.path))
        .or_else(|| (!expected_path.trim().is_empty()).then(|| PathBuf::from(expected_path)))
        .filter(|p| p.is_absolute() && p.is_file());
    Ok(exe)
}

/// Terminates the process matching `(pid, expected_name, expected_path)`.
pub fn stop_process(pid: u32, expected_name: &str, expected_path: &str) -> Result<()> {
    let _ = verify_live_target(pid, expected_name, expected_path)?;
    terminate_verified(pid, expected_name, expected_path)
}

/// Terminates the matching process, waits briefly for exit, then relaunches
/// its executable directly (without a shell and without copying original args).
///
/// The new copy never gets more rights than the old one had: while this program
/// runs elevated, the relaunch is handed back to the desktop user.
pub fn restart_process(pid: u32, expected_name: &str, expected_path: &str) -> Result<()> {
    let exe = verify_live_target(pid, expected_name, expected_path)?
        .ok_or_else(|| anyhow::anyhow!("executable path unavailable"))?;
    // Built while the old process is alive: its user and environment are read
    // from it, and a restart that cannot be done must not stop anything.
    let mut command = relaunch_command(pid, &exe)?;
    terminate_verified(pid, expected_name, expected_path)?;
    let deadline = Instant::now() + Duration::from_secs(3);
    while !exited(pid) {
        ensure!(
            Instant::now() < deadline,
            "process did not exit; not starting a second copy"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let mut child = command.spawn()?;
    // Collect the exit status, or the finished child stays listed until we quit.
    std::thread::spawn(move || child.wait());
    Ok(())
}

fn exited(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    if std::fs::read_to_string(format!("/proc/{pid}/status"))
        .is_ok_and(|status| status.lines().any(|l| l.starts_with("State:\tZ")))
    {
        return true;
    }
    crate::process::process_by_pid(pid, "").is_none()
}

fn plain_command(exe: &Path) -> std::process::Command {
    let mut command = std::process::Command::new(exe);
    if let Some(parent) = exe.parent() {
        command.current_dir(parent);
    }
    command
}

#[cfg(windows)]
fn relaunch_command(_pid: u32, exe: &Path) -> Result<std::process::Command> {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    let mut command = if crate::is_process_elevated() {
        // The shell starts it with the signed-in user's rights (and asks for
        // elevation itself if the program's manifest wants it).
        let mut shell = std::process::Command::new(windows_dir()?.join("explorer.exe"));
        // Unquoted, Explorer splits the path at ',' and '=' and opens a folder
        // instead. A Windows path cannot contain a quote.
        shell.raw_arg(format!("\"{}\"", exe.display()));
        shell
    } else {
        plain_command(exe)
    };
    command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    Ok(command)
}

/// The Windows folder, asked from the system: the `SystemRoot` variable can be
/// set by the signed-in user, and this path is run with full rights.
#[cfg(windows)]
fn windows_dir() -> Result<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
    let mut dir = [0u16; 260];
    // SAFETY: the API writes at most the buffer's length.
    let len = unsafe { GetSystemWindowsDirectoryW(Some(&mut dir)) } as usize;
    ensure!(len > 0 && len < dir.len(), "找不到系统目录");
    Ok(std::ffi::OsString::from_wide(&dir[..len]).into())
}

#[cfg(target_os = "linux")]
fn relaunch_command(pid: u32, exe: &Path) -> Result<std::process::Command> {
    use std::os::unix::process::CommandExt;
    let mut command = plain_command(exe);
    if !crate::is_process_elevated() {
        return Ok(command);
    }
    let status = std::fs::read_to_string(format!("/proc/{pid}/status"))?;
    let (uid, gid, groups) =
        parse_ids(&status).ok_or_else(|| anyhow::anyhow!("process owner unavailable"))?;
    if uid == 0 {
        return Ok(command);
    }
    let environ = std::fs::read(format!("/proc/{pid}/environ"))?;
    command.env_clear().envs(parse_environ(&environ));
    // SAFETY: only async-signal-safe system calls on data owned by the closure.
    unsafe {
        command.pre_exec(move || {
            if libc::setgroups(groups.len(), groups.as_ptr()) != 0
                || libc::setgid(gid) != 0
                || libc::setuid(uid) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(command)
}

#[cfg(all(unix, not(target_os = "linux")))]
fn relaunch_command(_pid: u32, exe: &Path) -> Result<std::process::Command> {
    ensure!(
        !crate::is_process_elevated(),
        "cannot restart another user's program while running as administrator"
    );
    Ok(plain_command(exe))
}

#[cfg(not(any(windows, unix)))]
fn relaunch_command(_pid: u32, _exe: &Path) -> Result<std::process::Command> {
    bail!("unsupported platform")
}

/// Real user, real group and supplementary groups from `/proc/<pid>/status`.
#[cfg(target_os = "linux")]
fn parse_ids(status: &str) -> Option<(u32, u32, Vec<u32>)> {
    let field = |name: &str| status.lines().find_map(|l| l.strip_prefix(name));
    let first = |name: &str| field(name)?.split_whitespace().next()?.parse().ok();
    let groups = field("Groups:")?
        .split_whitespace()
        .map(str::parse)
        .collect::<Result<Vec<u32>, _>>()
        .ok()?;
    Some((first("Uid:")?, first("Gid:")?, groups))
}

#[cfg(target_os = "linux")]
fn parse_environ(raw: &[u8]) -> impl Iterator<Item = (&std::ffi::OsStr, &std::ffi::OsStr)> + '_ {
    use std::os::unix::ffi::OsStrExt;
    raw.split(|byte| *byte == 0).filter_map(|entry| {
        let at = entry
            .iter()
            .position(|byte| *byte == b'=')
            .filter(|at| *at > 0)?;
        Some((
            std::ffi::OsStr::from_bytes(&entry[..at]),
            std::ffi::OsStr::from_bytes(&entry[at + 1..]),
        ))
    })
}

#[cfg(windows)]
fn terminate_verified(pid: u32, expected_name: &str, expected_path: &str) -> Result<()> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, TerminateProcess, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    };
    // SAFETY: `pid` was validated immediately above and the handle is closed once.
    let handle = unsafe {
        OpenProcess(
            PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
            0,
            pid,
        )
    };
    if handle.is_null() {
        return Err(std::io::Error::last_os_error().into());
    }
    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` is valid for `len` UTF-16 code units.
    let queried = unsafe {
        QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len)
    };
    if queried == 0 {
        let err = std::io::Error::last_os_error();
        unsafe { CloseHandle(handle) };
        return Err(err.into());
    }
    let live_path = String::from_utf16_lossy(&buf[..len as usize]);
    let live_name = live_path.rsplit(['/', '\\']).next().unwrap_or(&live_path);
    if is_protected_process(pid, live_name)
        || !identity_matches(expected_name, expected_path, live_name, &live_path)
    {
        unsafe { CloseHandle(handle) };
        bail!("process identity changed; aborting for safety");
    }
    // SAFETY: valid handle verified above and opened with PROCESS_TERMINATE.
    let ok = unsafe { TerminateProcess(handle, 1) };
    let err = (ok == 0).then(std::io::Error::last_os_error);
    // SAFETY: closing the handle owned by this function.
    unsafe { CloseHandle(handle) };
    match err {
        None => Ok(()),
        Some(err) => Err(err.into()),
    }
}

#[cfg(unix)]
fn terminate_verified(pid: u32, _expected_name: &str, _expected_path: &str) -> Result<()> {
    let raw = i32::try_from(pid).map_err(|_| anyhow::anyhow!("invalid pid"))?;
    // SAFETY: `pid` is > 1, not self, and identity-checked immediately before.
    let rc = unsafe { libc::kill(raw, libc::SIGTERM) };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().into())
    }
}

#[cfg(not(any(windows, unix)))]
fn terminate_verified(_pid: u32, _expected_name: &str, _expected_path: &str) -> Result<()> {
    bail!("unsupported platform")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_self_zero_and_protected_processes() {
        assert_eq!(stop_blocker(0, "app.exe"), Some(ControlBlock::UnknownPid));
        assert_eq!(
            stop_blocker(std::process::id(), "proxyfilter.exe"),
            Some(ControlBlock::SelfProcess)
        );
        #[cfg(windows)]
        {
            assert_eq!(
                stop_blocker(4, "System"),
                Some(ControlBlock::ProtectedSystem)
            );
            assert_eq!(
                stop_blocker(1234, "lsass.exe"),
                Some(ControlBlock::ProtectedSystem)
            );
            assert_eq!(
                stop_blocker(2345, r"C:\Windows\System32\svchost.exe"),
                Some(ControlBlock::ProtectedSystem)
            );
            assert_eq!(stop_blocker(5555, "notepad.exe"), None);
        }
        #[cfg(unix)]
        {
            assert_eq!(
                stop_blocker(1, "systemd"),
                Some(ControlBlock::ProtectedSystem)
            );
            assert_eq!(stop_blocker(5555, "curl"), None);
        }
    }

    #[test]
    fn identity_match_blocks_pid_reuse() {
        assert!(identity_matches(
            "curl.exe",
            r"C:\Apps\curl.exe",
            "curl.exe",
            r"C:\Apps\curl.exe"
        ));
        assert!(!identity_matches(
            "curl.exe",
            r"C:\Apps\curl.exe",
            "other.exe",
            r"C:\Apps\other.exe"
        ));
        assert!(identity_matches("curl.exe", "", "CURL.EXE", ""));
        assert!(!identity_matches("curl.exe", "", "other.exe", ""));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn reads_the_owner_and_environment_a_restart_must_keep() {
        let status = "Name:\tapp\nUid:\t1000\t1000\t1000\t1000\nGid:\t985\t985\t985\t985\nGroups:\t4 27 985 \n";
        assert_eq!(parse_ids(status), Some((1000, 985, vec![4, 27, 985])));
        assert_eq!(parse_ids("Name:\tapp\n"), None);
        let env: Vec<_> = parse_environ(b"HOME=/home/a\0EMPTY=\0=odd\0junk\0").collect();
        assert_eq!(env.len(), 2);
        assert_eq!(env[0].1, "/home/a");
        assert_eq!(env[1].0, "EMPTY");
    }

    #[test]
    fn restart_requires_existing_absolute_executable() {
        assert_eq!(
            restart_blocker(5555, "app.exe", ""),
            Some(ControlBlock::MissingExecutable)
        );
        assert_eq!(
            restart_blocker(5555, "app.exe", "relative/app.exe"),
            Some(ControlBlock::MissingExecutable)
        );
        let exe = std::env::current_exe().unwrap();
        let pid = std::process::id().wrapping_add(1).max(100);
        if pid != std::process::id() {
            assert_eq!(
                restart_blocker(pid, "test-app", &exe.to_string_lossy()),
                None
            );
        }
    }
}
