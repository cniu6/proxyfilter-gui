//! Clean up after a run that ended without stopping: killed, crashed, logged
//! off or powered down.
//!
//! What the kernel drops with a dead process needs nothing here (WinDivert and
//! dynamic WFP filters, Wintun adapters, eBPF links, the Linux TUN device).
//! Temporary routes, pf and nftables entries and the system proxy stay. A
//! small watcher process holds the read end of a pipe from this one; when the
//! pipe closes without the word "stop" it undoes them at once. A reboot takes
//! the watcher with it, so while the system proxy points at us a logon entry
//! runs the same recovery once.

use super::lock_directory;
use proxyfilter_engine::SystemProxyManager;
use std::ffi::OsString;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::time::Duration;

const LAUNCH: &str = "--cleanup-guard-launch";
const GUARD: &str = "--cleanup-guard";
const RECOVER: &str = "--recover";
const STOP: &str = "stop";

/// The watcher of this run.
pub(super) struct ExitGuard(parking_lot::Mutex<Option<ChildStdin>>);

impl ExitGuard {
    /// Start the watcher for `data_dir`. Without it the next start still
    /// cleans up, so a failure is only logged.
    pub(super) fn spawn(data_dir: &Path) -> Self {
        let pipe = launch(data_dir).unwrap_or_else(|error| {
            tracing::warn!(%error, "cleanup watcher could not start");
            None
        });
        Self(parking_lot::Mutex::new(pipe))
    }

    /// Everything was undone here; let the watcher leave quietly.
    pub(super) fn disarm(&self) {
        if let Some(mut pipe) = self.0.lock().take() {
            let _ = writeln!(pipe, "{STOP}");
        }
    }
}

fn own_command(mode: &str, data_dir: &Path) -> std::io::Result<Command> {
    let mut command = Command::new(std::env::current_exe()?);
    command
        .arg(mode)
        .arg(data_dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    detach(&mut command);
    Ok(command)
}

#[cfg(unix)]
fn detach(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    // A Ctrl+C or group kill aimed at the app must not take the watcher.
    command.process_group(0);
}

#[cfg(windows)]
fn detach(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
}

#[cfg(not(any(unix, windows)))]
fn detach(_: &mut Command) {}

/// Start the watcher through a short-lived go-between, so that ending the
/// app's process tree does not end the watcher as well.
fn launch(data_dir: &Path) -> std::io::Result<Option<ChildStdin>> {
    let mut child = own_command(LAUNCH, data_dir)?
        .stdin(Stdio::piped())
        .spawn()?;
    let pipe = child.stdin.take();
    let status = child.wait()?;
    Ok(pipe.filter(|_| status.success()))
}

/// Handle the hidden command lines above. `None` means `args` are not ours.
pub(crate) fn run_hidden_command(args: &[OsString]) -> Option<bool> {
    let [mode, dir] = args else { return None };
    let dir = PathBuf::from(dir);
    Some(match mode.to_str()? {
        LAUNCH => own_command(GUARD, &dir)
            .and_then(|mut command| command.stdin(Stdio::inherit()).spawn())
            .is_ok(),
        GUARD => {
            ignore_terminal_signals();
            let mut line = String::new();
            let read = std::io::stdin().lock().read_line(&mut line);
            if !(read.is_ok() && line.trim() == STOP) {
                recover(&dir);
            }
            true
        }
        RECOVER => {
            recover(&dir);
            true
        }
        _ => return None,
    })
}

#[cfg(unix)]
fn ignore_terminal_signals() {
    // SAFETY: setting a signal to "ignore" installs no handler code.
    unsafe {
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
        libc::signal(libc::SIGINT, libc::SIG_IGN);
        libc::signal(libc::SIGTERM, libc::SIG_IGN);
    }
}

#[cfg(not(unix))]
fn ignore_terminal_signals() {}

/// Undo what a dead run left, unless another run already holds the directory.
fn recover(data_dir: &Path) {
    // The dead process releases the lock as it goes; give it a moment.
    let mut lock = None;
    for _ in 0..50 {
        match lock_directory(data_dir) {
            Ok(file) => {
                lock = Some(file);
                break;
            }
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    let Some(_lock) = lock else { return };
    proxyfilter_engine::leftovers::init(data_dir);
    proxyfilter_engine::leftovers::sweep();
    if let Err(error) = system_proxy(data_dir).recover_leftover() {
        tracing::warn!(%error, "system proxy of the ended run not restored");
    }
}

/// The system proxy manager of a run on `data_dir`, which also keeps the
/// logon entry in step with whether the proxy points at us.
pub(super) fn system_proxy(data_dir: &Path) -> SystemProxyManager {
    let dir = data_dir.to_path_buf();
    SystemProxyManager::with_journal(data_dir.join("leftovers").join("system-proxy.json"))
        .on_hold_change(move |held| {
            if let Err(error) = logon::set(held.then_some(dir.as_path())) {
                tracing::warn!(%error, "logon recovery entry not updated");
            }
        })
}

/// A one-time "run at next logon" entry, for a proxy setting that outlives a
/// reboot or power loss.
mod logon {
    use std::path::Path;

    #[cfg(windows)]
    pub(super) fn set(data_dir: Option<&Path>) -> std::io::Result<()> {
        use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
        use windows_sys::Win32::System::Registry::{
            RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ,
        };
        let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0]).collect() };
        let key = wide(r"Software\Microsoft\Windows\CurrentVersion\RunOnce");
        let name = wide("ProxyFilterGUIRecover");
        let code = match data_dir {
            Some(dir) => {
                let exe = std::env::current_exe()?;
                let value = wide(&super::windows_run_once_command(&exe, dir));
                // SAFETY: every string is NUL-terminated and the size is in bytes.
                unsafe {
                    RegSetKeyValueW(
                        HKEY_CURRENT_USER,
                        key.as_ptr(),
                        name.as_ptr(),
                        REG_SZ,
                        value.as_ptr().cast(),
                        (value.len() * 2) as u32,
                    )
                }
            }
            // SAFETY: both strings are NUL-terminated.
            None => unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) },
        };
        match code {
            ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
            other => Err(std::io::Error::from_raw_os_error(other as i32)),
        }
    }

    #[cfg(unix)]
    pub(super) fn set(data_dir: Option<&Path>) -> std::io::Result<()> {
        let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) else {
            return Ok(());
        };
        let mac = cfg!(target_os = "macos");
        let path = if mac {
            home.join("Library/LaunchAgents/io.github.cniu6.proxyfilter.recover.plist")
        } else {
            home.join(".config/autostart/proxyfilter-recover.desktop")
        };
        let Some(dir) = data_dir else {
            return match std::fs::remove_file(path) {
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
                other => other,
            };
        };
        let exe = std::env::current_exe()?;
        let entry = if mac {
            super::launch_agent(&exe, dir)?
        } else {
            super::desktop_entry(&exe, dir)?
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        crate::core::write_private(&path, entry.as_bytes())
    }

    #[cfg(not(any(unix, windows)))]
    pub(super) fn set(_: Option<&Path>) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(any(windows, test))]
fn windows_run_once_command(exe: &Path, data_dir: &Path) -> String {
    format!(
        "{} {RECOVER} {}",
        crate::service::quote_windows_arg(&exe.to_string_lossy()),
        crate::service::quote_windows_arg(&data_dir.to_string_lossy()),
    )
}

#[cfg_attr(not(unix), allow(dead_code))]
fn reject_control_chars(path: &Path) -> std::io::Result<String> {
    let text = path.to_string_lossy().into_owned();
    if text.chars().any(|c| matches!(c, '\r' | '\n' | '\0')) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "path contains control characters",
        ));
    }
    Ok(text)
}

/// XDG autostart entry, quoted as the desktop entry specification asks.
#[cfg_attr(not(unix), allow(dead_code))]
fn desktop_entry(exe: &Path, data_dir: &Path) -> std::io::Result<String> {
    let exe_text = reject_control_chars(exe)?;
    let dir_text = reject_control_chars(data_dir)?;
    let quote = |text: &str| {
        let mut out = String::from("\"");
        for c in text.chars() {
            match c {
                '"' | '`' | '$' | '\\' => {
                    out.push_str("\\\\");
                    out.push(c);
                }
                '%' => out.push_str("%%"),
                other => out.push(other),
            }
        }
        out.push('"');
        out
    };
    Ok(format!(
        "[Desktop Entry]\nType=Application\nName=ProxyFilterGUI Recovery\nExec={} {RECOVER} {}\nNoDisplay=true\n",
        quote(&exe_text),
        quote(&dir_text)
    ))
}

#[cfg_attr(not(unix), allow(dead_code))]
fn launch_agent(exe: &Path, data_dir: &Path) -> std::io::Result<String> {
    let exe_text = reject_control_chars(exe)?;
    let dir_text = reject_control_chars(data_dir)?;
    let xml = |text: &str| {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict>\
         <key>Label</key><string>io.github.cniu6.proxyfilter.recover</string>\
         <key>ProgramArguments</key><array><string>{}</string><string>{RECOVER}</string>\
         <string>{}</string></array><key>RunAtLoad</key><true/></dict></plist>\n",
        xml(&exe_text),
        xml(&dir_text)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logon_entries_keep_awkward_paths_intact() {
        let exe = Path::new("/opt/My Apps/proxy%filter");
        let dir = Path::new("/home/a&b/data");
        let desktop = desktop_entry(exe, dir).unwrap();
        assert!(desktop.contains("Exec=\"/opt/My Apps/proxy%%filter\" --recover"));
        assert!(launch_agent(exe, dir)
            .unwrap()
            .contains("<string>/home/a&amp;b/data</string>"));
    }

    #[test]
    fn logon_entries_escape_windows_trailing_backslashes_and_reject_newlines() {
        let cmd = windows_run_once_command(
            Path::new(r"C:\Program Files\ProxyFilter\proxyfilter.exe"),
            Path::new(r"C:\Data\dir\"),
        );
        assert_eq!(
            cmd,
            r#""C:\Program Files\ProxyFilter\proxyfilter.exe" --recover "C:\Data\dir\\""#
        );
        assert!(desktop_entry(Path::new("/opt/app\nExec=evil"), Path::new("/tmp/d")).is_err());
        assert!(desktop_entry(Path::new("/opt/app"), Path::new("/tmp/d\r\nx")).is_err());
        assert!(launch_agent(Path::new("/opt/app\n"), Path::new("/tmp/d")).is_err());
    }

    #[test]
    fn only_the_hidden_commands_are_taken() {
        let args = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();
        assert!(run_hidden_command(&args(&["--headless"])).is_none());
        assert!(run_hidden_command(&args(&["--data-dir", "/tmp/x"])).is_none());
        assert!(run_hidden_command(&args(&[])).is_none());
    }
}
