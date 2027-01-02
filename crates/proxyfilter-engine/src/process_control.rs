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
    let child = command.spawn()?;
    #[cfg(windows)]
    drop(child);
    #[cfg(not(windows))]
    {
        let mut child = child;
        // Collect the exit status, or the finished child stays listed until we quit.
        std::thread::spawn(move || child.wait());
    }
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
fn query_win_dir(query: unsafe fn(Option<&mut [u16]>) -> u32) -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    let mut buf = vec![0u16; 260];
    // SAFETY: `buf` is a writable UTF-16 slice passed to the Win32 directory query.
    let len = unsafe { query(Some(&mut buf)) } as usize;
    if len == 0 {
        return None;
    }
    if len >= buf.len() {
        buf.resize(len + 1, 0);
        // SAFETY: resized `buf` to hold the full path and NUL terminator.
        let retry = unsafe { query(Some(&mut buf)) } as usize;
        if retry == 0 || retry >= buf.len() {
            return None;
        }
        buf.truncate(retry);
    } else {
        buf.truncate(len);
    }
    (!buf.is_empty()).then(|| PathBuf::from(OsString::from_wide(&buf)))
}

#[cfg(windows)]
fn windows_dir() -> Result<PathBuf> {
    use windows::Win32::System::SystemInformation::{
        GetSystemWindowsDirectoryW, GetWindowsDirectoryW,
    };
    query_win_dir(GetSystemWindowsDirectoryW)
        .or_else(|| query_win_dir(GetWindowsDirectoryW))
        .ok_or_else(|| anyhow::anyhow!("unable to resolve Windows directory"))
}

#[cfg(windows)]
fn relaunch_command(_pid: u32, exe: &Path) -> Result<std::process::Command> {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    let mut command = if crate::is_process_elevated() {
        // The shell starts it with the signed-in user's rights (and asks for
        // elevation itself if the program's manifest wants it). Resolve the
        // real Windows directory through Win32 instead of trusting `SystemRoot`.
        let explorer = windows_dir()?.join("explorer.exe");
        ensure!(
            explorer.is_file(),
            "explorer.exe not found in Windows directory"
        );
        let mut shell = std::process::Command::new(explorer);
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

#[cfg(target_os = "linux")]
#[derive(Debug, Clone, PartialEq, Eq)]
struct ProcIds {
    ruid: u32,
    euid: u32,
    suid: u32,
    rgid: u32,
    egid: u32,
    sgid: u32,
    groups: Vec<u32>,
}

#[cfg(target_os = "linux")]
impl ProcIds {
    fn is_pure_root(&self) -> bool {
        self.ruid == 0 && self.euid == 0 && self.suid == 0
    }

    fn needs_drop(&self) -> bool {
        !self.is_pure_root() || self.rgid != 0 || self.egid != 0 || self.sgid != 0
    }

    /// Least-privileged UID to drop to when any of real/effective/saved UID is non-zero.
    fn target_uid(&self) -> u32 {
        if self.euid != 0 {
            self.euid
        } else if self.ruid != 0 {
            self.ruid
        } else {
            self.suid
        }
    }

    /// Effective/real/saved GID matching the target's unprivileged credentials.
    fn target_gid(&self) -> u32 {
        if self.egid != 0 {
            self.egid
        } else if self.rgid != 0 {
            self.rgid
        } else {
            self.sgid
        }
    }
}

#[cfg(target_os = "linux")]
fn relaunch_command(pid: u32, exe: &Path) -> Result<std::process::Command> {
    use std::os::unix::process::CommandExt;
    let mut command = plain_command(exe);
    if !crate::is_process_elevated() {
        return Ok(command);
    }
    let status = std::fs::read_to_string(format!("/proc/{pid}/status"))?;
    let ids = parse_ids(&status).ok_or_else(|| anyhow::anyhow!("process owner unavailable"))?;
    // Never inherit ProxyFilter's own environment when relaunching as root or
    // after dropping privileges: always clear and adopt the target's environment.
    let environ = std::fs::read(format!("/proc/{pid}/environ"))?;
    command.env_clear().envs(parse_environ(&environ));
    if ids.needs_drop() {
        let uid = ids.target_uid();
        let gid = ids.target_gid();
        let groups = ids.groups;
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

/// Real, effective and saved UID/GID plus supplementary groups from `/proc/<pid>/status`.
#[cfg(target_os = "linux")]
fn parse_ids(status: &str) -> Option<ProcIds> {
    let field = |name: &str| status.lines().find_map(|l| l.strip_prefix(name));
    let triple = |name: &str| -> Option<(u32, u32, u32)> {
        let mut cols = field(name)?.split_whitespace();
        let real = cols.next()?.parse().ok()?;
        let eff = cols.next()?.parse().ok()?;
        let saved = cols.next()?.parse().ok()?;
        Some((real, eff, saved))
    };
    let (ruid, euid, suid) = triple("Uid:")?;
    let (rgid, egid, sgid) = triple("Gid:")?;
    let groups = field("Groups:")?
        .split_whitespace()
        .map(str::parse)
        .collect::<Result<Vec<u32>, _>>()
        .ok()?;
    Some(ProcIds {
        ruid,
        euid,
        suid,
        rgid,
        egid,
        sgid,
        groups,
    })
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

#[cfg(target_os = "linux")]
fn verify_linux_proc_identity(pid: u32, expected_name: &str, expected_path: &str) -> Result<()> {
    if let Ok(exe) = std::fs::read_link(format!("/proc/{pid}/exe")) {
        let raw = exe.to_string_lossy();
        let live_path = raw.strip_suffix(" (deleted)").unwrap_or(&raw);
        let live_name = live_path.rsplit('/').next().unwrap_or(live_path);
        if is_protected_process(pid, live_name)
            || !identity_matches(expected_name, expected_path, live_name, live_path)
        {
            bail!("process identity changed; aborting for safety");
        }
        return Ok(());
    }
    let Some(live) = crate::process::process_by_pid(pid, "") else {
        bail!("process no longer running");
    };
    if is_protected_process(pid, &live.name)
        || !identity_matches(expected_name, expected_path, &live.name, &live.path)
    {
        bail!("process identity changed; aborting for safety");
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn terminate_verified(pid: u32, expected_name: &str, expected_path: &str) -> Result<()> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    let raw = libc::pid_t::try_from(pid).map_err(|_| anyhow::anyhow!("invalid pid"))?;
    let flags: libc::c_uint = 0;
    // SAFETY: `pidfd_open(pid, 0)` pins the exact process instance to avoid PID reuse races.
    let pidfd_rc = unsafe { libc::syscall(libc::SYS_pidfd_open, raw, flags) };
    if pidfd_rc >= 0 {
        // SAFETY: `pidfd_rc` is a newly created valid pidfd owned exclusively here.
        let pidfd = unsafe { OwnedFd::from_raw_fd(pidfd_rc as std::os::fd::RawFd) };
        // Re-verify identity AFTER holding `pidfd` so an earlier PID reuse is rejected.
        verify_linux_proc_identity(pid, expected_name, expected_path)?;
        // SAFETY: `pidfd` is live and `info` is null (default siginfo).
        let rc = unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                pidfd.as_raw_fd(),
                libc::SIGTERM,
                std::ptr::null::<libc::siginfo_t>(),
                flags,
            )
        };
        if rc == 0 {
            return Ok(());
        }
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() != Some(libc::ENOSYS) {
            return Err(err.into());
        }
    } else {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() != Some(libc::ENOSYS) {
            return Err(err.into());
        }
    }
    // Older kernels without pidfd support: re-verify `/proc/<pid>/exe` immediately before kill.
    verify_linux_proc_identity(pid, expected_name, expected_path)?;
    // SAFETY: `pid` is > 1, not self, and re-verified immediately before signaling.
    let rc = unsafe { libc::kill(raw, libc::SIGTERM) };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().into())
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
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
        let ids = parse_ids(status).unwrap();
        assert_eq!(
            ids,
            ProcIds {
                ruid: 1000,
                euid: 1000,
                suid: 1000,
                rgid: 985,
                egid: 985,
                sgid: 985,
                groups: vec![4, 27, 985],
            }
        );
        assert!(ids.needs_drop());
        assert_eq!(ids.target_uid(), 1000);
        assert_eq!(ids.target_gid(), 985);
        assert_eq!(parse_ids("Name:\tapp\n"), None);
        assert_eq!(parse_ids("Uid:\t1000\nGid:\t985\nGroups:\t\n"), None);

        let dropped_euid =
            parse_ids("Uid:\t0\t1000\t0\t1000\nGid:\t0\t1000\t0\t1000\nGroups:\t1000\n").unwrap();
        assert!(dropped_euid.needs_drop());
        assert_eq!(dropped_euid.target_uid(), 1000);
        assert_eq!(dropped_euid.target_gid(), 1000);

        let setuid_caller =
            parse_ids("Uid:\t1000\t0\t0\t0\nGid:\t1000\t0\t0\t0\nGroups:\t1000\n").unwrap();
        assert!(setuid_caller.needs_drop());
        assert_eq!(setuid_caller.target_uid(), 1000);

        let pure_root = parse_ids("Uid:\t0\t0\t0\t0\nGid:\t0\t0\t0\t0\nGroups:\t0\n").unwrap();
        assert!(pure_root.is_pure_root());
        assert!(!pure_root.needs_drop());

        let env: Vec<_> = parse_environ(b"HOME=/home/a\0EMPTY=\0=odd\0junk\0").collect();
        assert_eq!(env.len(), 2);
        assert_eq!(env[0].1, "/home/a");
        assert_eq!(env[1].0, "EMPTY");
    }

    #[cfg(windows)]
    #[test]
    fn windows_dir_resolves_real_windows_directory_with_explorer() {
        let dir = windows_dir().unwrap();
        assert!(dir.is_absolute() && dir.is_dir(), "got {}", dir.display());
        assert!(
            dir.join("explorer.exe").is_file(),
            "explorer.exe missing under {}",
            dir.display()
        );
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
