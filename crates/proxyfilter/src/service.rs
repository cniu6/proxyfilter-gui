#![cfg_attr(not(feature = "desktop"), allow(dead_code))]
//! Cross-platform system-level pre-login boot service management:
//! - Windows: SCM `LocalSystem` (`SERVICE_WIN32_OWN_PROCESS` + `SERVICE_AUTO_START`, 1s/5s/15s restart)
//! - Linux: systemd unit (`/etc/systemd/system/proxyfilter.service`)
//! - macOS: LaunchDaemon (`/Library/LaunchDaemons/com.proxyfiltergui.daemon.plist`)
//!
//! All write actions strictly require OS administrator / root permissions and never
//! bypass access controls or tamper with Winlogon hijack keys. Standard users can
//! still inspect service state and copy an administrator install command.
//!
//! The service runs with full rights, so it runs only a program and startup
//! scripts that take those rights to change (see `protected`).
use std::io;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

mod protected;
#[cfg(feature = "console")]
pub(crate) use protected::pending as pending_changes;
pub(crate) use protected::{
    admin_only, dir as protected_dir, prepare_dir as prepare_protected_dir,
};

/// The hidden commands behind the copied administrator command lines, and what
/// the elevated copy of the program is started with to change the service.
pub(crate) const INSTALL_FLAG: &str = "--install-boot-service";
pub(crate) const UNINSTALL_FLAG: &str = "--uninstall-boot-service";
/// What an installer runs after it has replaced the program.
pub(crate) const REFRESH_FLAG: &str = "--refresh-boot-service";

#[cfg(windows)]
pub(crate) const SERVICE_NAME: &str = "ProxyFilterService";
#[cfg(windows)]
const SERVICE_DISPLAY: &str = "ProxyFilterService";

#[cfg(target_os = "linux")]
pub(crate) const SYSTEMD_UNIT_NAME: &str = "proxyfilter.service";
#[cfg(target_os = "linux")]
pub(crate) const SYSTEMD_UNIT_PATH: &str = "/etc/systemd/system/proxyfilter.service";
#[cfg(target_os = "linux")]
const SYSTEMD_WANTS_LINK: &str = "/etc/systemd/system/multi-user.target.wants/proxyfilter.service";

#[cfg(any(target_os = "macos", test))]
pub(crate) const LAUNCHD_LABEL: &str = "com.proxyfiltergui.daemon";
#[cfg(target_os = "macos")]
pub(crate) const LAUNCHD_PLIST_PATH: &str =
    "/Library/LaunchDaemons/com.proxyfiltergui.daemon.plist";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ServiceState {
    NotInstalled,
    Stopped,
    Running,
    Pending,
    Unknown,
}

#[derive(Debug)]
pub(crate) enum ServiceError {
    /// The sign-in entry of this account could not be written.
    Entry,
    AccessDenied,
    EncryptedProfile,
    UnsafePath,
    #[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
    Unsupported,
    Io(io::Error),
}

impl ServiceError {
    /// The number of the code that names this failure. The elevated copy of the
    /// program exits with it, for the window that asked for the rights.
    #[cfg(windows)]
    fn number(&self) -> u32 {
        match self {
            Self::EncryptedProfile => 1048,
            Self::Entry => 5301,
            Self::AccessDenied => 5303,
            Self::Io(_) => 5304,
            Self::UnsafePath => 5307,
            Self::Unsupported => 5308,
        }
    }

    #[cfg(windows)]
    fn from_number(number: u32) -> Self {
        match number {
            1048 => Self::EncryptedProfile,
            5303 => Self::AccessDenied,
            5307 => Self::UnsafePath,
            5308 => Self::Unsupported,
            _ => Self::Io(io::Error::other("the service command failed")),
        }
    }

    /// The failure as the windows, the console and the command line report it.
    pub(crate) fn report(self) -> anyhow::Error {
        use crate::problem::Problem;
        let failed = Problem::new(crate::i18n::cli::service_failed, "PF5304");
        match self {
            Self::EncryptedProfile => {
                proxyfilter_core::CryptoError::ServiceNeedsPassphraseFile.into()
            }
            #[cfg(feature = "console")]
            Self::Entry => Problem::new(crate::i18n::settings::autostart_failed, "PF5301").into(),
            #[cfg(feature = "console")]
            Self::AccessDenied => {
                Problem::new(crate::i18n::settings::service_admin_required, "PF5303").into()
            }
            #[cfg(feature = "console")]
            Self::UnsafePath => {
                Problem::new(crate::i18n::settings::service_unsafe_path, "PF5307").into()
            }
            #[cfg(feature = "console")]
            Self::Unsupported => {
                Problem::new(crate::i18n::settings::service_unsupported, "PF5308").into()
            }
            Self::Io(error) => Problem::from_error(&anyhow::Error::new(error))
                .or(failed)
                .into(),
            // Without the console, only the command line's sentence exists.
            #[cfg(not(feature = "console"))]
            _ => failed.into(),
        }
    }
}

/// What turning "start with the computer" on or off left undone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub(crate) enum BootStart {
    Done,
    /// This account may not change the service: the command to run does.
    NeedsAdmin,
    /// The profile is encrypted, so nothing can open it before sign-in.
    SignInOnly,
}

/// Outcome of trying to invoke the OS privilege prompt for service changes.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
enum ElevateOutcome {
    Done,
    /// No interactive elevation helper (`pkexec`/`osascript`) available; fall
    /// back to showing the manual administrator command.
    #[cfg(unix)]
    Unavailable,
}

/// Whether the tray program of this account starts at sign-in.
pub(crate) fn sign_in_entry() -> bool {
    #[cfg(any(feature = "desktop", feature = "web-shell"))]
    {
        crate::system::autostart_enabled()
    }
    #[cfg(not(any(feature = "desktop", feature = "web-shell")))]
    {
        false
    }
}

fn set_sign_in_entry(on: bool, data_dir: &Path) -> Result<(), ServiceError> {
    #[cfg(any(feature = "desktop", feature = "web-shell"))]
    {
        crate::system::set_autostart(on, data_dir).map_err(|_| ServiceError::Entry)
    }
    // A build without a window has nothing to start at sign-in.
    #[cfg(not(any(feature = "desktop", feature = "web-shell")))]
    {
        let _ = (on, data_dir);
        Ok(())
    }
}

/// Turn "start with the computer" on or off: the service that runs before
/// sign-in, and this account's sign-in entry for the tray program. Turning it
/// on again replaces the service's copy of the program and scripts. Blocks
/// while Windows asks for administrator rights.
pub(crate) fn set_boot_start(on: bool, data_dir: &Path) -> Result<BootStart, ServiceError> {
    let data_dir = std::path::absolute(data_dir).map_err(ServiceError::Io)?;
    let elevated = proxyfilter_engine::is_process_elevated();
    let encrypted = on && is_encrypted_profile(&data_dir);
    let change_service = if on {
        !encrypted
    } else {
        query_status() != ServiceState::NotInstalled
    };
    // Ask the OS for rights on Windows (UAC), Linux (pkexec), and macOS
    // (osascript). If a Unix desktop lacks an interactive helper, fall back to
    // the manual command.
    #[cfg_attr(windows, allow(unused_mut))]
    let mut outcome = if encrypted {
        BootStart::SignInOnly
    } else if change_service
        && !elevated
        && !cfg!(any(windows, target_os = "linux", target_os = "macos"))
    {
        BootStart::NeedsAdmin
    } else {
        BootStart::Done
    };
    if change_service {
        if elevated {
            if on {
                install_and_start(&data_dir)?;
            } else {
                uninstall()?;
            }
        } else {
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            match elevate(on, &data_dir)? {
                ElevateOutcome::Done => {}
                #[cfg(unix)]
                ElevateOutcome::Unavailable => {
                    outcome = BootStart::NeedsAdmin;
                }
            }
        }
    }
    // Under `sudo` this account is root, whose sign-in starts nothing.
    if !(cfg!(unix) && elevated) {
        set_sign_in_entry(on, &data_dir)?;
    }
    Ok(outcome)
}

/// Have an elevated copy of this program change the service.
#[cfg(windows)]
fn elevate(on: bool, data_dir: &Path) -> Result<ElevateOutcome, ServiceError> {
    let flag = if on { INSTALL_FLAG } else { UNINSTALL_FLAG };
    match crate::elevation::run_service_command(flag, data_dir) {
        Some(0) => Ok(ElevateOutcome::Done),
        Some(number) => Err(ServiceError::from_number(number)),
        // The elevation prompt was declined.
        None => Err(ServiceError::AccessDenied),
    }
}

/// Ask Polkit (`pkexec`) or macOS Authorization Services (`osascript`) to run
/// the service command once; after installation, future boots run as root with
/// no prompt.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn elevate(on: bool, data_dir: &Path) -> Result<ElevateOutcome, ServiceError> {
    let flag = if on { INSTALL_FLAG } else { UNINSTALL_FLAG };
    match crate::elevation::run_service_command(flag, data_dir) {
        Ok(Some(0)) => Ok(ElevateOutcome::Done),
        // User cancelled the OS authorization dialog.
        Ok(Some(126)) => Err(ServiceError::AccessDenied),
        // Helper missing or no GUI authentication agent (headless/SSH).
        Ok(Some(127)) | Err(()) => Ok(ElevateOutcome::Unavailable),
        Ok(Some(_)) | Ok(None) => Err(ServiceError::Io(io::Error::other(
            "the elevated service command failed",
        ))),
    }
}

fn is_encrypted_profile(data_dir: &Path) -> bool {
    proxyfilter_core::PersistenceStore::new(data_dir)
        .is_encrypted()
        .unwrap_or(false)
}

/// Quote one argument for Windows `CommandLineToArgvW` / `CreateProcessW`,
/// escaping embedded quotes and doubling trailing backslashes before the closing `"`.
#[cfg(any(windows, test))]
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

#[cfg(any(windows, test))]
pub(crate) fn service_command(exe: &Path, data_dir: &Path) -> String {
    format!(
        "{} --service --data-dir {}",
        quote_windows_arg(&exe.to_string_lossy()),
        quote_windows_arg(&data_dir.to_string_lossy())
    )
}

/// Quote one argument for a systemd `ExecStart=` directive, escaping backslashes,
/// quotes, environment variable sigils (`$`) and unit specifiers (`%`).
#[cfg(any(target_os = "linux", test))]
pub(crate) fn quote_systemd_arg(arg: &str) -> String {
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    for c in arg.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '$' => out.push_str("$$"),
            '%' => out.push_str("%%"),
            '\r' | '\n' => out.push(' '),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Generate a systemd unit file for pre-login boot execution.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn systemd_unit_text(exe: &Path, data_dir: &Path) -> String {
    format!(
        "[Unit]\n\
Description=ProxyFilterGUI Background Service\n\
After=network-online.target\n\
Wants=network-online.target\n\
ConditionFileIsExecutable={}\n\
\n\
[Service]\n\
Type=simple\n\
ExecStart={} --service --data-dir {}\n\
Restart=on-failure\n\
RestartSec=3\n\
\n\
[Install]\n\
WantedBy=multi-user.target\n",
        // Taken as it stands, spaces included; only `%` means something. With
        // the package removed the unit is skipped, not restarted for ever.
        exe.to_string_lossy().replace('%', "%%"),
        quote_systemd_arg(&exe.to_string_lossy()),
        quote_systemd_arg(&data_dir.to_string_lossy()),
    )
}

/// Escape text for safe inclusion inside an XML element.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

/// Generate a macOS LaunchDaemon plist for pre-login boot execution. Restarted
/// after a failure only, so a user who shuts the service down keeps it down
/// until the next start of the computer, as on Windows and Linux.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn launch_daemon_plist(exe: &Path, data_dir: &Path) -> String {
    format!(
        concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
            "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n",
            "<plist version=\"1.0\">\n",
            "<dict>\n",
            "    <key>Label</key>\n",
            "    <string>{label}</string>\n",
            "    <key>ProgramArguments</key>\n",
            "    <array>\n",
            "        <string>{exe}</string>\n",
            "        <string>--service</string>\n",
            "        <string>--data-dir</string>\n",
            "        <string>{data_dir}</string>\n",
            "    </array>\n",
            "    <key>RunAtLoad</key>\n",
            "    <true/>\n",
            "    <key>KeepAlive</key>\n",
            "    <dict>\n",
            "        <key>SuccessfulExit</key>\n",
            "        <false/>\n",
            "    </dict>\n",
            "</dict>\n",
            "</plist>\n",
        ),
        label = xml_escape(LAUNCHD_LABEL),
        exe = xml_escape(&exe.to_string_lossy()),
        data_dir = xml_escape(&data_dir.to_string_lossy()),
    )
}

#[cfg(unix)]
fn is_system_link(meta: &std::fs::Metadata) -> bool {
    std::os::unix::fs::MetadataExt::uid(meta) == 0
}

#[cfg(not(unix))]
fn is_system_link(_: &std::fs::Metadata) -> bool {
    false
}

/// Refuse any path whose leaf or existing ancestor directory is a symbolic link
/// or mount-point junction (`FileType::is_symlink` inspects reparse tags on
/// Windows so OneDrive Cloud Filter / Dedup files are not falsely rejected).
/// Above the leaf, a link owned by root is accepted on Unix: nobody else can
/// repoint it, and macOS keeps `/var`, `/tmp` and `/etc` behind such links.
#[cfg(any(windows, unix, test))]
fn ensure_no_symlink_ancestors(path: &Path) -> Result<(), ServiceError> {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut checked_any = false;
    for part in abs.ancestors() {
        match std::fs::symlink_metadata(part) {
            Ok(meta) => {
                checked_any = true;
                if meta.file_type().is_symlink() && (part == abs || !is_system_link(&meta)) {
                    return Err(ServiceError::UnsafePath);
                }
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => return Err(ServiceError::Io(err)),
        }
    }
    if !checked_any {
        return Err(ServiceError::Io(io::Error::from(io::ErrorKind::NotFound)));
    }
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
pub(crate) fn shell_single_quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('\'');
    for c in text.chars() {
        if c == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn manual_command(program: &Path, flag: &str, data_dir: &Path) -> String {
    format!(
        "sudo {} {flag} {}",
        shell_single_quote(&program.to_string_lossy()),
        shell_single_quote(&data_dir.to_string_lossy()),
    )
}

/// Bring an installed service up to this program after an upgrade: replace its
/// copy, or restart it when it runs this very file. Its data folder, startup
/// scripts and whether it is running stay as they are. Does nothing when no
/// service is installed or it runs some other program.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn refresh() -> Result<(), ServiceError> {
    let exe = std::env::current_exe().map_err(ServiceError::Io)?;
    let copy = protected::program_copy().ok_or(ServiceError::Unsupported)?;
    let copied = imp::runs(&copy);
    if !copied && !imp::runs(&exe) {
        return Ok(());
    }
    let running = matches!(
        query_status(),
        ServiceState::Running | ServiceState::Pending
    );
    if running {
        imp::stop_for_update()?;
    }
    let replaced = if copied && exe != copy {
        protected::update_program(&exe)
    } else {
        Ok(())
    };
    // The old copy is still there when replacing it failed: run that one.
    if running {
        imp::start()?;
    }
    replaced
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn refresh() -> Result<(), ServiceError> {
    Ok(())
}

/// `--install-boot-service <data folder>` installs and starts the service,
/// `--uninstall-boot-service <data folder>` removes it, and
/// `--refresh-boot-service` updates it in place. All need administrator or root
/// rights and touch nothing of the calling account's.
pub(crate) fn run_admin_command(args: &[std::ffi::OsString]) -> Option<anyhow::Result<()>> {
    let outcome = match args {
        [flag] if flag == REFRESH_FLAG => refresh(),
        [flag, data_dir] => match flag.to_str()? {
            INSTALL_FLAG => std::path::absolute(data_dir)
                .map_err(ServiceError::Io)
                .and_then(|dir| install_and_start(&dir)),
            UNINSTALL_FLAG => uninstall(),
            _ => return None,
        },
        _ => return None,
    };
    Some(outcome.map_err(|error| {
        #[cfg(windows)]
        {
            std::process::exit(error.number() as i32)
        }
        #[cfg(not(windows))]
        {
            error.report()
        }
    }))
}

/// Set for the watcher process a boot service starts, which has no other way to
/// know whom it works for.
pub(crate) const SERVICE_ENV: &str = "PROXYFILTER_BOOT_SERVICE";
static IS_SERVICE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(any(windows, unix))]
fn mark_service_process() {
    IS_SERVICE.store(true, std::sync::atomic::Ordering::Release);
}

/// Whether this process, or the one it watches, is the boot service.
pub(crate) fn is_service_process() -> bool {
    IS_SERVICE.load(std::sync::atomic::Ordering::Acquire) || std::env::var_os(SERVICE_ENV).is_some()
}

/// Whether the system proxy of the signed-in user is out of reach here: Windows
/// and the Linux desktops keep it per account, and the boot service runs as
/// another one. macOS keeps it for the whole computer.
pub(crate) fn system_proxy_is_elsewhere() -> bool {
    !cfg!(target_os = "macos") && is_service_process()
}

/// How long a freed folder is left alone before the service takes it: the
/// program restarting itself with administrator rights lets go of it for a
/// moment, and has to get it back.
const HANDOVER_GRACE: std::time::Duration = std::time::Duration::from_secs(3);

/// Open the profile once nothing else holds its folder: a service installed
/// from the running program takes over when that program closes, and no second
/// listener ever starts. `None` when asked to stop while waiting. The flag says
/// whether it had to wait.
fn boot_when_free(
    data_dir: &Path,
    passphrase: Option<&str>,
    stopped: &dyn Fn() -> bool,
) -> anyhow::Result<Option<(std::sync::Arc<crate::core::UnifiedCore>, bool)>> {
    let mut waited = false;
    loop {
        // Checked when the service was installed, but its user can put a link
        // there at any time since.
        #[cfg(any(windows, unix))]
        ensure_no_symlink_ancestors(data_dir).map_err(ServiceError::report)?;
        match crate::core::UnifiedCore::boot_process_with_passphrase(
            data_dir.to_path_buf(),
            passphrase,
        ) {
            Ok(core) => return Ok(Some((core, waited))),
            // Another instance holds the folder.
            Err(error) if crate::problem::Problem::from_error(&error).code() == "PF1001" => {
                waited = true;
                loop {
                    if stopped() {
                        return Ok(None);
                    }
                    std::thread::sleep(std::time::Duration::from_secs(1));
                    if crate::core::directory_is_free(data_dir) {
                        break;
                    }
                }
                std::thread::sleep(HANDOVER_GRACE);
                // An update may have asked for a stop during the pause.
                if stopped() {
                    return Ok(None);
                }
            }
            Err(error) => return Err(error),
        }
    }
}

#[cfg(unix)]
mod unix_common {
    use super::ServiceError;
    use std::io::{self, Read, Write};
    use std::path::{Path, PathBuf};
    use std::process::{Command, ExitStatus, Stdio};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use zeroize::Zeroizing;

    pub(super) fn require_root() -> Result<(), ServiceError> {
        // SAFETY: `geteuid` has no preconditions and never fails.
        if unsafe { libc::geteuid() } != 0 {
            Err(ServiceError::AccessDenied)
        } else {
            Ok(())
        }
    }

    pub(super) fn ensure_not_symlink(path: &Path) -> Result<(), ServiceError> {
        super::ensure_no_symlink_ancestors(path)
    }

    pub(super) fn write_atomic_0644(path: &Path, content: &str) -> Result<(), ServiceError> {
        use std::os::unix::fs::OpenOptionsExt;
        let parent = path
            .parent()
            .ok_or_else(|| ServiceError::Io(io::Error::from(io::ErrorKind::InvalidInput)))?;
        let pid = std::process::id();
        let tmp = parent.join(format!(
            ".{}.{}.tmp",
            path.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("proxyfilter"),
            pid
        ));
        let _ = std::fs::remove_file(&tmp);
        let write_res = (|| -> io::Result<()> {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o644)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&tmp)?;
            file.write_all(content.as_bytes())?;
            file.sync_all()?;
            Ok(())
        })();
        if let Err(err) = write_res {
            let _ = std::fs::remove_file(&tmp);
            return Err(ServiceError::Io(err));
        }
        if let Err(err) = std::fs::rename(&tmp, path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(ServiceError::Io(err));
        }
        Ok(())
    }

    pub(super) fn run_bounded(
        mut cmd: Command,
        timeout: Duration,
        capture_stdout: bool,
    ) -> io::Result<(ExitStatus, String)> {
        const MAX_STDOUT_BYTES: usize = 64 * 1024;
        const STDOUT_DRAIN_GRACE: Duration = Duration::from_millis(250);

        cmd.stdin(Stdio::null());
        cmd.stderr(Stdio::null());
        if capture_stdout {
            cmd.stdout(Stdio::piped());
        } else {
            cmd.stdout(Stdio::null());
        }
        let mut child = cmd.spawn()?;
        let stdout_rx = if capture_stdout {
            child.stdout.take().map(|mut pipe| {
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let mut kept = Vec::new();
                    let mut chunk = [0u8; 4096];
                    loop {
                        match pipe.read(&mut chunk) {
                            Ok(0) => break,
                            Ok(n) => {
                                if kept.len() < MAX_STDOUT_BYTES {
                                    let take = n.min(MAX_STDOUT_BYTES - kept.len());
                                    kept.extend_from_slice(&chunk[..take]);
                                }
                            }
                            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                            Err(_) => break,
                        }
                    }
                    let _ = tx.send(String::from_utf8_lossy(&kept).into_owned());
                });
                rx
            })
        } else {
            None
        };
        let deadline = Instant::now() + timeout;
        let status = loop {
            match child.try_wait()? {
                Some(status) => break status,
                None if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Some(rx) = stdout_rx {
                        let _ = rx.recv_timeout(STDOUT_DRAIN_GRACE);
                    }
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "service command timed out",
                    ));
                }
                None => std::thread::sleep(Duration::from_millis(20)),
            }
        };
        let stdout = stdout_rx
            .and_then(|rx| rx.recv_timeout(STDOUT_DRAIN_GRACE).ok())
            .unwrap_or_default();
        Ok((status, stdout))
    }

    pub(super) fn run_dispatcher(
        data_dir: PathBuf,
        passphrase: Option<Zeroizing<String>>,
    ) -> anyhow::Result<()> {
        super::mark_service_process();
        let mut pw = passphrase;
        if pw.is_none() && super::is_encrypted_profile(&data_dir) {
            pw = Some(crate::core::passphrase::resolve_cli_passphrase(true)?);
        }
        // A stop signal ends the wait: nothing is open yet.
        let boot = super::boot_when_free(&data_dir, pw.as_deref().map(String::as_str), &|| false);
        drop(pw);
        let Some((core, waited)) = boot? else {
            return Ok(());
        };
        let weak = Arc::downgrade(&core);
        let server = crate::ipc::serve(
            &core,
            proxyfilter_core::ipc::RunMode::Service,
            Arc::new(move || {
                if let Some(core) = weak.upgrade() {
                    core.request_exit();
                }
            }),
        );
        // Boot scripts belong to the start of the computer, not to taking
        // over from a program the user just closed.
        if !waited {
            crate::core::startup_scripts::spawn_boot_scripts(data_dir, true);
        }
        let wait_result = core.wait_for_exit(None);
        drop(server);
        let shutdown_result = core.shutdown();
        wait_result?;
        shutdown_result
    }
}

#[cfg(windows)]
mod imp {
    use super::{
        is_encrypted_profile, protected, service_command, ServiceError, ServiceState,
        SERVICE_DISPLAY, SERVICE_NAME,
    };
    use std::io;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Condvar, Mutex, OnceLock};
    use windows_sys::Win32::Foundation::{
        GetLastError, ERROR_ACCESS_DENIED, ERROR_SERVICE_ALREADY_RUNNING,
        ERROR_SERVICE_DOES_NOT_EXIST, NO_ERROR,
    };
    use windows_sys::Win32::System::Services::{
        ChangeServiceConfig2W, ChangeServiceConfigW, CloseServiceHandle, ControlService,
        CreateServiceW, DeleteService, OpenSCManagerW, OpenServiceW, QueryServiceConfigW,
        QueryServiceStatusEx, RegisterServiceCtrlHandlerExW, SetServiceStatus,
        StartServiceCtrlDispatcherW, StartServiceW, QUERY_SERVICE_CONFIGW, SC_ACTION,
        SC_ACTION_RESTART, SC_HANDLE, SC_MANAGER_CONNECT, SC_MANAGER_CREATE_SERVICE,
        SC_STATUS_PROCESS_INFO, SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP, SERVICE_AUTO_START,
        SERVICE_CHANGE_CONFIG, SERVICE_CONFIG_DESCRIPTION, SERVICE_CONFIG_FAILURE_ACTIONS,
        SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP, SERVICE_DESCRIPTIONW, SERVICE_ERROR_NORMAL,
        SERVICE_FAILURE_ACTIONSW, SERVICE_QUERY_CONFIG, SERVICE_QUERY_STATUS, SERVICE_RUNNING,
        SERVICE_START, SERVICE_START_PENDING, SERVICE_STATUS, SERVICE_STATUS_HANDLE,
        SERVICE_STATUS_PROCESS, SERVICE_STOP, SERVICE_STOPPED, SERVICE_STOP_PENDING,
        SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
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

    pub(crate) fn is_boot_service_enabled() -> bool {
        let Ok(scm) = open_manager(SC_MANAGER_CONNECT) else {
            return false;
        };
        let Ok(Some(svc)) = open_service(&scm, SERVICE_QUERY_CONFIG) else {
            return false;
        };
        let mut needed = 0u32;
        // SAFETY: probing required buffer size with null output and 0 length.
        unsafe { QueryServiceConfigW(svc.0, std::ptr::null_mut(), 0, &mut needed) };
        if needed == 0 || needed as usize > 64 * 1024 {
            return false;
        }
        let words = (needed as usize).div_ceil(std::mem::size_of::<u64>());
        let mut buf = vec![0u64; words];
        let cfg_ptr = buf.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
        // SAFETY: `buf` is 8-byte aligned and at least `needed` bytes long.
        let ok = unsafe { QueryServiceConfigW(svc.0, cfg_ptr, needed, &mut needed) };
        if ok == 0 {
            return false;
        }
        // SAFETY: `QueryServiceConfigW` initialized the struct at `cfg_ptr`.
        let cfg = unsafe { &*cfg_ptr };
        cfg.dwStartType == SERVICE_AUTO_START
    }

    /// Refuse a program or data path when it or any ancestor is a symbolic link
    /// or junction, while allowing cloud-synced / deduplicated user folders.
    fn ensure_not_reparse_point(path: &Path) -> Result<(), ServiceError> {
        super::ensure_no_symlink_ancestors(path)
    }

    fn install(data_dir: &Path) -> Result<(), ServiceError> {
        let exe = std::env::current_exe().map_err(ServiceError::Io)?;
        ensure_not_reparse_point(&exe)?;
        ensure_not_reparse_point(data_dir)?;
        // Encrypted profiles require PROXYFILTER_PASSPHRASE_FILE and cannot start unattended via SCM.
        if is_encrypted_profile(data_dir) {
            return Err(ServiceError::EncryptedProfile);
        }
        // Fails here without administrator rights, before anything is copied.
        let scm = open_manager(SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE)?;
        let program = protected::program(&exe)?;
        protected::apply(data_dir, &exe, &program)?;
        let command = wide(&service_command(&program, data_dir));
        let name = wide(SERVICE_NAME);
        let display = wide(SERVICE_DISPLAY);
        // If already registered, update its executable path, data_dir, start type, and recovery policy.
        if let Some(existing) = open_service(&scm, SERVICE_QUERY_STATUS | SERVICE_CHANGE_CONFIG)? {
            // SAFETY: strings are NUL-terminated UTF-16 buffers; null fields mean unchanged.
            let ok = unsafe {
                ChangeServiceConfigW(
                    existing.0,
                    SERVICE_WIN32_OWN_PROCESS,
                    SERVICE_AUTO_START,
                    SERVICE_ERROR_NORMAL,
                    command.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                    display.as_ptr(),
                )
            };
            if ok == 0 {
                return Err(last_error());
            }
            configure_recovery(&existing);
            return Ok(());
        }
        // SAFETY: strings are NUL-terminated UTF-16 buffers; null account uses LocalSystem (Session 0).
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

    pub(crate) fn install_and_start(data_dir: &Path) -> Result<(), ServiceError> {
        let exe = std::env::current_exe().map_err(ServiceError::Io)?;
        ensure_not_reparse_point(&exe)?;
        ensure_not_reparse_point(data_dir)?;
        if is_encrypted_profile(data_dir) {
            return Err(ServiceError::EncryptedProfile);
        }
        let _scm = open_manager(SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE)?;
        if matches!(
            query_status(),
            ServiceState::Running | ServiceState::Pending
        ) {
            stop_and_wait()?;
        }
        install(data_dir)?;
        start()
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
        let mut desc_buf = wide("ProxyFilterGUI Service");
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

    /// Whether the registered service starts `program`.
    pub(super) fn runs(program: &Path) -> bool {
        let Some(command) = registered_command() else {
            return false;
        };
        let wanted = super::quote_windows_arg(&program.to_string_lossy());
        command.to_lowercase().starts_with(&wanted.to_lowercase())
    }

    /// The command line the service manager holds for the service.
    fn registered_command() -> Option<String> {
        let scm = open_manager(SC_MANAGER_CONNECT).ok()?;
        let svc = open_service(&scm, SERVICE_QUERY_CONFIG).ok()??;
        let mut needed = 0u32;
        // SAFETY: probing required buffer size with null output and 0 length.
        unsafe { QueryServiceConfigW(svc.0, std::ptr::null_mut(), 0, &mut needed) };
        if needed == 0 || needed as usize > 64 * 1024 {
            return None;
        }
        let words = (needed as usize).div_ceil(std::mem::size_of::<u64>());
        let mut buf = vec![0u64; words];
        let cfg_ptr = buf.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
        // SAFETY: `buf` is 8-byte aligned and at least `needed` bytes long.
        if unsafe { QueryServiceConfigW(svc.0, cfg_ptr, needed, &mut needed) } == 0 {
            return None;
        }
        // SAFETY: the call initialized the struct, whose path is NUL-terminated
        // and points into `buf`.
        unsafe {
            let text = (*cfg_ptr).lpBinaryPathName;
            if text.is_null() {
                return None;
            }
            let mut len = 0;
            while *text.add(len) != 0 {
                len += 1;
            }
            Some(String::from_utf16_lossy(std::slice::from_raw_parts(
                text, len,
            )))
        }
    }

    pub(super) fn stop_for_update() -> Result<(), ServiceError> {
        stop_and_wait()
    }

    pub(super) fn start() -> Result<(), ServiceError> {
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

    fn stop() -> Result<(), ServiceError> {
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

    /// Ask the service to stop and wait until it has, so that its files can be
    /// replaced or removed.
    fn stop_and_wait() -> Result<(), ServiceError> {
        const ERROR_SERVICE_NOT_ACTIVE: i32 = 1062;
        match stop() {
            Ok(()) => {}
            Err(ServiceError::Io(err)) if err.raw_os_error() == Some(ERROR_SERVICE_NOT_ACTIVE) => {}
            Err(err) => return Err(err),
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        // An unknown state may still be running, so only these two end the wait.
        while !matches!(
            query_status(),
            ServiceState::Stopped | ServiceState::NotInstalled
        ) {
            if std::time::Instant::now() >= deadline {
                return Err(ServiceError::Io(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "timed out waiting for the service to stop",
                )));
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        Ok(())
    }

    pub(crate) fn uninstall() -> Result<(), ServiceError> {
        let scm = open_manager(SC_MANAGER_CONNECT)?;
        let Some(svc) = open_service(&scm, DELETE_ACCESS | SERVICE_STOP | SERVICE_QUERY_STATUS)?
        else {
            return Ok(());
        };
        // One that does not stop is still marked for removal below.
        let _ = stop_and_wait();
        // SAFETY: the handle was opened with the right to delete.
        if unsafe { DeleteService(svc.0) } == 0 {
            return Err(last_error());
        }
        protected::remove();
        Ok(())
    }

    /// Windows asks for administrator rights itself; there is nothing to copy.
    pub(crate) fn admin_command(_: &str, _: &Path) -> Option<String> {
        None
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
        if passphrase.is_none() && is_encrypted_profile(&ctx.data_dir) {
            match crate::core::passphrase::resolve_cli_passphrase(true) {
                Ok(pw) => passphrase = Some(pw),
                Err(_) => {
                    // ERROR_SERVICE_SPECIFIC_ERROR = 1066; report PF1048 cleanly to SCM.
                    set_state_specific(handle, SERVICE_STOPPED, 1066, 1048);
                    return;
                }
            }
        }
        // Running from here on, so a stop control can end a wait for the folder.
        set_state(handle, SERVICE_RUNNING, 0);
        let boot = super::boot_when_free(
            &ctx.data_dir,
            passphrase.as_deref().map(String::as_str),
            &|| ctx.stop_flag.load(Ordering::Acquire),
        );
        drop(passphrase);
        let (core, waited) = match boot {
            Ok(Some(found)) => found,
            Ok(None) => {
                set_state(handle, SERVICE_STOPPED, 0);
                return;
            }
            Err(_) => {
                set_state(handle, SERVICE_STOPPED, 1);
                return;
            }
        };
        if !waited {
            crate::core::startup_scripts::spawn_boot_scripts(ctx.data_dir.clone(), true);
        }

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
        passphrase: Option<Zeroizing<String>>,
    ) -> anyhow::Result<()> {
        super::mark_service_process();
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

#[cfg(target_os = "linux")]
mod imp {
    use super::unix_common::{
        ensure_not_symlink, require_root, run_bounded, run_dispatcher as unix_run_dispatcher,
        write_atomic_0644,
    };
    use super::{
        is_encrypted_profile, manual_command, protected, systemd_unit_text, ServiceError,
        ServiceState, SYSTEMD_UNIT_NAME, SYSTEMD_UNIT_PATH, SYSTEMD_WANTS_LINK,
    };
    use std::io;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::Duration;
    use zeroize::Zeroizing;

    const QUERY_TIMEOUT: Duration = Duration::from_secs(2);
    const ACTION_TIMEOUT: Duration = Duration::from_secs(10);

    fn has_systemd() -> bool {
        Path::new("/run/systemd/system").exists()
    }

    fn systemctl(
        args: &[&str],
        timeout: Duration,
        capture: bool,
    ) -> io::Result<(std::process::ExitStatus, String)> {
        let bin = ["/usr/bin/systemctl", "/bin/systemctl"]
            .into_iter()
            .find(|p| Path::new(p).is_file())
            .unwrap_or("systemctl");
        let mut cmd = Command::new(bin);
        cmd.args(args);
        run_bounded(cmd, timeout, capture)
    }

    pub(crate) fn is_boot_service_enabled() -> bool {
        Path::new(SYSTEMD_UNIT_PATH).is_file() && Path::new(SYSTEMD_WANTS_LINK).exists()
    }

    pub(crate) fn query_status() -> ServiceState {
        if !has_systemd() {
            return ServiceState::NotInstalled;
        }
        if !Path::new(SYSTEMD_UNIT_PATH).is_file() {
            return ServiceState::NotInstalled;
        }
        let Ok((_status, stdout)) =
            systemctl(&["is-active", SYSTEMD_UNIT_NAME], QUERY_TIMEOUT, true)
        else {
            return ServiceState::Unknown;
        };
        match stdout.trim() {
            "active" => ServiceState::Running,
            "inactive" | "failed" => ServiceState::Stopped,
            "activating" | "deactivating" | "reloading" => ServiceState::Pending,
            _ => ServiceState::Unknown,
        }
    }

    fn install(data_dir: &Path) -> Result<(), ServiceError> {
        require_root()?;
        if !has_systemd() {
            return Err(ServiceError::Unsupported);
        }
        let exe = std::env::current_exe().map_err(ServiceError::Io)?;
        ensure_not_symlink(&exe)?;
        ensure_not_symlink(data_dir)?;
        if is_encrypted_profile(data_dir) {
            return Err(ServiceError::EncryptedProfile);
        }
        let program = protected::program(&exe)?;
        protected::apply(data_dir, &exe, &program)?;
        let unit = systemd_unit_text(&program, data_dir);
        write_atomic_0644(Path::new(SYSTEMD_UNIT_PATH), &unit)?;
        let (reload_status, _) =
            systemctl(&["daemon-reload"], ACTION_TIMEOUT, false).map_err(ServiceError::Io)?;
        if !reload_status.success() {
            return Err(ServiceError::Io(io::Error::other(
                "systemctl daemon-reload failed",
            )));
        }
        let (enable_status, _) = systemctl(&["enable", SYSTEMD_UNIT_NAME], ACTION_TIMEOUT, false)
            .map_err(ServiceError::Io)?;
        if !enable_status.success() {
            return Err(ServiceError::Io(io::Error::other(
                "systemctl enable failed",
            )));
        }
        Ok(())
    }

    pub(crate) fn install_and_start(data_dir: &Path) -> Result<(), ServiceError> {
        install(data_dir)?;
        if matches!(
            query_status(),
            ServiceState::Running | ServiceState::Pending
        ) {
            let (status, _) = systemctl(&["restart", SYSTEMD_UNIT_NAME], ACTION_TIMEOUT, false)
                .map_err(ServiceError::Io)?;
            if !status.success() {
                return Err(ServiceError::Io(io::Error::other(
                    "systemctl restart failed",
                )));
            }
            return Ok(());
        }
        start()
    }

    /// Whether the installed unit starts `program`.
    pub(super) fn runs(program: &Path) -> bool {
        let wanted = format!(
            "\nExecStart={} ",
            super::quote_systemd_arg(&program.to_string_lossy())
        );
        std::fs::read_to_string(SYSTEMD_UNIT_PATH).is_ok_and(|unit| unit.contains(&wanted))
    }

    pub(super) fn stop_for_update() -> Result<(), ServiceError> {
        require_root()?;
        let (status, _) = systemctl(&["stop", SYSTEMD_UNIT_NAME], ACTION_TIMEOUT, false)
            .map_err(ServiceError::Io)?;
        if !status.success() {
            return Err(ServiceError::Io(io::Error::other("systemctl stop failed")));
        }
        Ok(())
    }

    pub(super) fn start() -> Result<(), ServiceError> {
        require_root()?;
        if !has_systemd() {
            return Err(ServiceError::Unsupported);
        }
        let (status, _) = systemctl(&["start", SYSTEMD_UNIT_NAME], ACTION_TIMEOUT, false)
            .map_err(ServiceError::Io)?;
        if !status.success() {
            return Err(ServiceError::Io(io::Error::other("systemctl start failed")));
        }
        Ok(())
    }

    pub(crate) fn uninstall() -> Result<(), ServiceError> {
        require_root()?;
        if has_systemd() {
            let _ = systemctl(
                &["disable", "--now", SYSTEMD_UNIT_NAME],
                ACTION_TIMEOUT,
                false,
            );
        }
        match std::fs::remove_file(SYSTEMD_UNIT_PATH) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(ServiceError::Io(err)),
        }
        if has_systemd() {
            let _ = systemctl(&["daemon-reload"], ACTION_TIMEOUT, false);
        }
        protected::remove();
        Ok(())
    }

    pub(crate) fn admin_command(flag: &str, data_dir: &Path) -> Option<String> {
        let exe = std::env::current_exe().ok()?;
        // Root cannot read inside this user's AppImage mount: run the image.
        #[cfg(feature = "desktop")]
        let exe = crate::core::update::install::appimage_file(
            &exe,
            std::env::var_os("APPIMAGE"),
            std::env::var_os("APPDIR"),
        )
        .unwrap_or(exe);
        Some(manual_command(&exe, flag, data_dir))
    }

    pub(crate) fn run_dispatcher(
        data_dir: PathBuf,
        passphrase: Option<Zeroizing<String>>,
    ) -> anyhow::Result<()> {
        unix_run_dispatcher(data_dir, passphrase)
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::unix_common::{
        ensure_not_symlink, require_root, run_bounded, run_dispatcher as unix_run_dispatcher,
        write_atomic_0644,
    };
    use super::{
        is_encrypted_profile, launch_daemon_plist, manual_command, protected, ServiceError,
        ServiceState, LAUNCHD_LABEL, LAUNCHD_PLIST_PATH,
    };
    use std::io;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::Duration;
    use zeroize::Zeroizing;

    const QUERY_TIMEOUT: Duration = Duration::from_secs(2);
    const ACTION_TIMEOUT: Duration = Duration::from_secs(10);

    fn launchctl(
        args: &[&str],
        timeout: Duration,
        capture: bool,
    ) -> io::Result<(std::process::ExitStatus, String)> {
        let bin = if Path::new("/bin/launchctl").is_file() {
            "/bin/launchctl"
        } else {
            "launchctl"
        };
        let mut cmd = Command::new(bin);
        cmd.args(args);
        run_bounded(cmd, timeout, capture)
    }

    fn service_target() -> String {
        format!("system/{LAUNCHD_LABEL}")
    }

    pub(crate) fn is_boot_service_enabled() -> bool {
        Path::new(LAUNCHD_PLIST_PATH).is_file()
    }

    pub(crate) fn query_status() -> ServiceState {
        if !Path::new(LAUNCHD_PLIST_PATH).is_file() {
            return ServiceState::NotInstalled;
        }
        let target = service_target();
        let Ok((status, stdout)) = launchctl(&["print", &target], QUERY_TIMEOUT, true) else {
            return ServiceState::Unknown;
        };
        if !status.success() {
            return ServiceState::Stopped;
        }
        if stdout.contains("state = running") || stdout.contains("\tpid = ") {
            ServiceState::Running
        } else if stdout.contains("state = waiting")
            || stdout.contains("state = spawn scheduled")
            || stdout.contains("state = starting")
        {
            ServiceState::Pending
        } else {
            ServiceState::Stopped
        }
    }

    fn install(data_dir: &Path) -> Result<(), ServiceError> {
        require_root()?;
        let exe = std::env::current_exe().map_err(ServiceError::Io)?;
        ensure_not_symlink(&exe)?;
        ensure_not_symlink(data_dir)?;
        if is_encrypted_profile(data_dir) {
            return Err(ServiceError::EncryptedProfile);
        }
        let program = protected::program(&exe)?;
        protected::apply(data_dir, &exe, &program)?;
        let plist = launch_daemon_plist(&program, data_dir);
        write_atomic_0644(Path::new(LAUNCHD_PLIST_PATH), &plist)?;
        Ok(())
    }

    pub(crate) fn install_and_start(data_dir: &Path) -> Result<(), ServiceError> {
        install(data_dir)?;
        unload()?;
        start()
    }

    /// Take the job out of launchd and wait until it is gone. `bootout` can
    /// return, or outlast our patience, while the program is still leaving, and
    /// a `bootstrap` made meanwhile fails.
    fn unload() -> Result<(), ServiceError> {
        let target = service_target();
        let _ = launchctl(&["bootout", &target], ACTION_TIMEOUT, false);
        // launchd kills what has not left after 20 seconds.
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while launchctl(&["print", &target], QUERY_TIMEOUT, false)
            .is_ok_and(|(status, _)| status.success())
        {
            if std::time::Instant::now() >= deadline {
                return Err(ServiceError::Io(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "timed out waiting for the service to stop",
                )));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        Ok(())
    }

    /// Whether the installed LaunchDaemon starts `program`.
    pub(super) fn runs(program: &Path) -> bool {
        let wanted = format!(
            "<string>{}</string>",
            super::xml_escape(&program.to_string_lossy())
        );
        std::fs::read_to_string(LAUNCHD_PLIST_PATH).is_ok_and(|plist| plist.contains(&wanted))
    }

    pub(super) fn stop_for_update() -> Result<(), ServiceError> {
        require_root()?;
        unload()
    }

    pub(super) fn start() -> Result<(), ServiceError> {
        require_root()?;
        let (status, _) = launchctl(
            &["bootstrap", "system", LAUNCHD_PLIST_PATH],
            ACTION_TIMEOUT,
            false,
        )
        .map_err(ServiceError::Io)?;
        if !status.success() {
            let target = service_target();
            let (kick_status, _) = launchctl(&["kickstart", &target], ACTION_TIMEOUT, false)
                .map_err(ServiceError::Io)?;
            if !kick_status.success() {
                return Err(ServiceError::Io(io::Error::other(
                    "launchctl bootstrap failed",
                )));
            }
        }
        Ok(())
    }

    pub(crate) fn uninstall() -> Result<(), ServiceError> {
        require_root()?;
        let target = service_target();
        let _ = launchctl(&["bootout", &target], ACTION_TIMEOUT, false);
        match std::fs::remove_file(LAUNCHD_PLIST_PATH) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(ServiceError::Io(err)),
        }
        protected::remove();
        Ok(())
    }

    pub(crate) fn admin_command(flag: &str, data_dir: &Path) -> Option<String> {
        let exe = std::env::current_exe().ok()?;
        Some(manual_command(&exe, flag, data_dir))
    }

    pub(crate) fn run_dispatcher(
        data_dir: PathBuf,
        passphrase: Option<Zeroizing<String>>,
    ) -> anyhow::Result<()> {
        unix_run_dispatcher(data_dir, passphrase)
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod imp {
    use super::{ServiceError, ServiceState};
    use std::io;
    use std::path::{Path, PathBuf};
    use zeroize::Zeroizing;

    pub(crate) fn query_status() -> ServiceState {
        ServiceState::NotInstalled
    }
    pub(crate) fn is_boot_service_enabled() -> bool {
        false
    }
    pub(crate) fn install_and_start(_: &Path) -> Result<(), ServiceError> {
        Err(ServiceError::Unsupported)
    }
    pub(crate) fn uninstall() -> Result<(), ServiceError> {
        Err(ServiceError::Unsupported)
    }
    pub(crate) fn admin_command(_: &str, _: &Path) -> Option<String> {
        None
    }
    pub(crate) fn run_dispatcher(_: PathBuf, _: Option<Zeroizing<String>>) -> anyhow::Result<()> {
        Err(io::Error::from(io::ErrorKind::Unsupported).into())
    }
}

pub(crate) fn query_status() -> ServiceState {
    imp::query_status()
}
pub(crate) fn is_boot_service_enabled() -> bool {
    imp::is_boot_service_enabled()
}
pub(crate) fn install_and_start(data_dir: &Path) -> Result<(), ServiceError> {
    imp::install_and_start(data_dir)
}
pub(crate) fn uninstall() -> Result<(), ServiceError> {
    imp::uninstall()
}
pub(crate) fn manual_install_command(data_dir: &Path) -> Option<String> {
    imp::admin_command(INSTALL_FLAG, data_dir)
}
pub(crate) fn manual_uninstall_command(data_dir: &Path) -> Option<String> {
    imp::admin_command(UNINSTALL_FLAG, data_dir)
}
pub(crate) fn run_dispatcher(
    data_dir: PathBuf,
    passphrase: Option<Zeroizing<String>>,
) -> anyhow::Result<()> {
    imp::run_dispatcher(data_dir, passphrase)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn service_command_binds_service_flag_and_data_dir() {
        let exe = PathBuf::from(r"C:\Program Files\ProxyFilterGUI\proxyfilter.exe");
        let dir = PathBuf::from(r"C:\Data\Proxy Filter");
        assert_eq!(
            service_command(&exe, &dir),
            r#""C:\Program Files\ProxyFilterGUI\proxyfilter.exe" --service --data-dir "C:\Data\Proxy Filter""#
        );
    }

    #[test]
    fn systemd_unit_quotes_and_escapes_exec_start() {
        let exe = PathBuf::from("/opt/Proxy Filter/proxyfilter");
        let dir = PathBuf::from(r#"/var/lib/pf "1" $HOME %u\data"#);
        let unit = systemd_unit_text(&exe, &dir);
        assert!(unit.contains("After=network-online.target\n"));
        assert!(unit.contains("Wants=network-online.target\n"));
        assert!(
            unit.contains("\nConditionFileIsExecutable=/opt/Proxy Filter/proxyfilter\n\n[Service]")
        );
        assert!(unit.contains("Type=simple\n"));
        assert!(unit.contains("Restart=on-failure\n"));
        assert!(unit.contains("RestartSec=3\n"));
        assert!(unit.contains("WantedBy=multi-user.target\n"));
        assert!(unit.contains(
            r#"ExecStart="/opt/Proxy Filter/proxyfilter" --service --data-dir "/var/lib/pf \"1\" $$HOME %%u\\data""#
        ));
    }

    #[test]
    fn launch_daemon_plist_escapes_xml_and_sets_boot_keys() {
        let exe = PathBuf::from("/Applications/Proxy & Filter/proxyfilter");
        let dir = PathBuf::from("/Library/Application Support/PF <1> \"a\" 'b'");
        let plist = launch_daemon_plist(&exe, &dir);
        assert!(plist.contains("<key>Label</key>\n    <string>com.proxyfiltergui.daemon</string>"));
        assert!(plist.contains("<key>RunAtLoad</key>\n    <true/>"));
        assert!(plist.contains(
            "<key>KeepAlive</key>\n    <dict>\n        <key>SuccessfulExit</key>\n        <false/>\n    </dict>"
        ));
        assert!(plist.contains("<string>/Applications/Proxy &amp; Filter/proxyfilter</string>"));
        assert!(plist.contains("<string>--service</string>"));
        assert!(plist.contains("<string>--data-dir</string>"));
        assert!(plist.contains(
            "<string>/Library/Application Support/PF &lt;1&gt; &quot;a&quot; &apos;b&apos;</string>"
        ));
    }

    #[test]
    fn a_held_folder_is_waited_for_and_never_shared() {
        let dir = std::env::temp_dir().join(format!("pf-standby-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let held = std::fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join(".proxyfilter.lock"))
            .unwrap();
        held.try_lock().unwrap();
        assert!(!crate::core::directory_is_free(&dir));
        // Asked to stop while waiting: nothing was opened.
        assert!(boot_when_free(&dir, None, &|| true).unwrap().is_none());
        drop(held);
        assert!(crate::core::directory_is_free(&dir));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn manual_command_quotes_single_quotes_safely() {
        let command = manual_command(
            &PathBuf::from("/opt/it's/proxyfilter"),
            INSTALL_FLAG,
            &PathBuf::from("/var/lib/pf"),
        );
        assert_eq!(
            command,
            "sudo '/opt/it'\\''s/proxyfilter' --install-boot-service '/var/lib/pf'"
        );
        assert_eq!(shell_single_quote("it's"), "'it'\\''s'");
    }

    #[test]
    fn symlink_ancestor_guard_accepts_regular_dirs_and_rejects_links() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real");
        std::fs::create_dir_all(&real).unwrap();
        let cfg = real.join("config.toml");
        std::fs::write(&cfg, "").unwrap();
        assert!(ensure_no_symlink_ancestors(&cfg).is_ok());

        let link = tmp.path().join("linked");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&real, &link).unwrap();
        #[cfg(windows)]
        {
            let status = std::process::Command::new("cmd")
                .args(["/d", "/c", "mklink", "/J"])
                .arg(&link)
                .arg(&real)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success());
        }
        // A link made by root is a system link, so this needs an ordinary user.
        #[cfg(unix)]
        let ordinary = std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(&real).unwrap()) != 0;
        #[cfg(not(unix))]
        let ordinary = true;
        if ordinary {
            assert!(matches!(
                ensure_no_symlink_ancestors(&link.join("config.toml")),
                Err(ServiceError::UnsafePath)
            ));
        }
        assert!(matches!(
            ensure_no_symlink_ancestors(&link),
            Err(ServiceError::UnsafePath)
        ));
        #[cfg(windows)]
        let _ = std::fs::remove_dir(&link);
    }
}
