#![cfg_attr(not(feature = "desktop"), allow(dead_code))]
//! Sanctioned Windows UAC elevation with two-phase verification handshake,
//! post-elevation auto-activation handoff, and SHA-256-verified official
//! driver acquisition (Wintun 0.14.1 + WinDivert 2.2.2-A).
//!
//! Never bypasses OS access controls: always launches elevated handoff through
//! official `ShellExecuteExW("runas")` so Windows UAC prompts the user directly,
//! then verifies the elevated child's actual OS token (`TokenElevation`) before
//! handing off the single-instance data-directory lock.

use anyhow::{bail, ensure, Context, Result};
use proxyfilter_core::EngineMode;
use std::path::{Path, PathBuf};
#[cfg(any(windows, target_os = "linux", target_os = "macos", test))]
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(any(windows, target_os = "linux", target_os = "macos", test))]
use web_time::{SystemTime, UNIX_EPOCH};

/// What the elevated instance should automatically activate once secondary
/// administrator verification completes and the standard-user window hands off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ElevationTarget {
    Engine(EngineMode),
    StartActiveEngine,
    ElevateOnly,
}

impl ElevationTarget {
    #[cfg(any(
        windows,
        target_os = "linux",
        target_os = "macos",
        target_arch = "wasm32",
        test
    ))]
    pub(crate) fn as_token(self) -> &'static str {
        match self {
            Self::Engine(EngineMode::Tun) => "engine:tun",
            Self::Engine(EngineMode::WinDivert) => "engine:windivert",
            Self::Engine(EngineMode::WfpFirewall) => "engine:wfp",
            Self::Engine(EngineMode::MixedInbound) => "engine:mixed",
            Self::Engine(EngineMode::NftRedirect) => "engine:nft",
            Self::Engine(EngineMode::EbpfRedirect) => "engine:ebpf",
            Self::Engine(EngineMode::PfRedirect) => "engine:pf",
            Self::Engine(EngineMode::NetworkExtension) => "engine:ne",
            Self::Engine(EngineMode::NdisFilter) => "engine:ndis",
            Self::Engine(EngineMode::Gateway) => "engine:gateway",
            Self::ElevateOnly => "elevate",
            Self::StartActiveEngine => "engine:start",
        }
    }

    pub(crate) fn from_token(token: &str) -> Option<Self> {
        match token.trim() {
            "engine:tun" => Some(Self::Engine(EngineMode::Tun)),
            "engine:windivert" => Some(Self::Engine(EngineMode::WinDivert)),
            "engine:wfp" => Some(Self::Engine(EngineMode::WfpFirewall)),
            "engine:mixed" => Some(Self::Engine(EngineMode::MixedInbound)),
            "engine:nft" => Some(Self::Engine(EngineMode::NftRedirect)),
            "engine:ebpf" => Some(Self::Engine(EngineMode::EbpfRedirect)),
            "engine:pf" => Some(Self::Engine(EngineMode::PfRedirect)),
            "engine:ne" => Some(Self::Engine(EngineMode::NetworkExtension)),
            "engine:ndis" => Some(Self::Engine(EngineMode::NdisFilter)),
            "engine:gateway" => Some(Self::Engine(EngineMode::Gateway)),
            "engine:start" => Some(Self::StartActiveEngine),
            "elevate" => Some(Self::ElevateOnly),
            _ => None,
        }
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn display_name(self) -> &'static str {
        use crate::i18n::engines as e_tr;
        match self {
            Self::Engine(EngineMode::Tun) => e_tr::tun_name(),
            Self::Engine(EngineMode::WinDivert) => e_tr::divert_name(),
            Self::Engine(EngineMode::WfpFirewall) => e_tr::firewall_name(),
            Self::Engine(EngineMode::MixedInbound) => e_tr::mixed_name(),
            Self::Engine(EngineMode::NftRedirect) => e_tr::nft_name(),
            Self::Engine(EngineMode::EbpfRedirect) => e_tr::ebpf_name(),
            Self::Engine(EngineMode::PfRedirect) => e_tr::pf_name(),
            Self::Engine(EngineMode::NetworkExtension) => e_tr::ne_name(),
            Self::Engine(EngineMode::NdisFilter) => e_tr::ndis_name(),
            Self::Engine(EngineMode::Gateway) => e_tr::gateway_name(),
            Self::ElevateOnly => e_tr::host_elevated_yes(),
            Self::StartActiveEngine => e_tr::start(),
        }
    }
}

/// Live UI phase inside the centered elevation & secondary-verification modal.
/// Non-Windows only ever constructs `Ready` and `Failed`; the other phases exist
/// so the shared modal renders exhaustive states on every platform.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ElevationPhase {
    Ready,
    WaitingUac,
    Verifying,
    Verified,
    Cancelled,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ElevationModal {
    pub(crate) target: ElevationTarget,
    pub(crate) phase: ElevationPhase,
    pub(crate) generation: u64,
}

impl ElevationModal {
    /// The system prompt or its result is still pending; the dialog stays.
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    pub(crate) fn is_busy(&self) -> bool {
        matches!(
            self.phase,
            ElevationPhase::WaitingUac | ElevationPhase::Verifying | ElevationPhase::Verified
        )
    }

    pub(crate) fn new(target: ElevationTarget, generation: u64) -> Self {
        Self {
            target,
            phase: ElevationPhase::Ready,
            generation,
        }
    }
}

/// Restrict verification nonces to short ASCII hex strings so no path traversal is possible.
pub(crate) fn is_valid_nonce(nonce: &str) -> bool {
    (8..=32).contains(&nonce.len()) && nonce.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(any(windows, target_os = "linux", target_os = "macos", test))]
pub(crate) fn fresh_nonce() -> String {
    let mut bytes = [0u8; 16];
    #[cfg(windows)]
    {
        #[link(name = "advapi32")]
        extern "system" {
            fn SystemFunction036(buffer: *mut u8, len: u32) -> u8;
        }
        // SAFETY: `bytes` is a valid mutable 16-byte buffer.
        let ok = unsafe { SystemFunction036(bytes.as_mut_ptr(), bytes.len() as u32) };
        if ok != 0 {
            return bytes.iter().map(|b| format!("{b:02x}")).collect();
        }
    }
    #[cfg(unix)]
    {
        use std::io::Read;
        if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
            if f.read_exact(&mut bytes).is_ok() {
                return bytes.iter().map(|b| format!("{b:02x}")).collect();
            }
        }
    }
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = u64::from(std::process::id());
    format!("{:016x}{:08x}", nanos ^ (pid << 17), seq as u32)
}

pub(crate) fn verify_file_path(data_dir: &Path, nonce: &str) -> Result<PathBuf> {
    ensure!(
        is_valid_nonce(nonce),
        "invalid elevation verification nonce"
    );
    Ok(data_dir.join(format!(".elevation_verify_{nonce}.json")))
}

#[derive(serde::Serialize, serde::Deserialize)]
struct VerifyPayload {
    verified: bool,
    is_elevated: bool,
    pid: u32,
}

/// Create `path` anew, never through a link. `mode` is applied to the open file:
/// the folder belongs to the user, so by the time a root process looked the name
/// up again it could lead to any other file.
fn write_new_regular(path: &Path, body: &[u8], mode: Option<u32>) -> Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = opts
        .open(path)
        .context("unable to create elevation verification file")?;
    file.write_all(body)?;
    #[cfg(unix)]
    if let Some(mode) = mode {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(std::fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    let _ = mode;
    Ok(())
}

/// Prepare a pending verification slot in `data_dir` before invoking OS elevation.
#[cfg(any(windows, target_os = "linux", target_os = "macos", test))]
pub(crate) fn init_verify_file(data_dir: &Path, nonce: &str) -> Result<PathBuf> {
    let path = verify_file_path(data_dir, nonce)?;
    let body = serde_json::to_vec(&VerifyPayload {
        verified: false,
        is_elevated: false,
        pid: std::process::id(),
    })?;
    write_new_regular(&path, &body, None)?;
    Ok(path)
}

/// Called by the newly elevated child process immediately on startup after probing its own token.
pub(crate) fn write_verified_result(data_dir: &Path, nonce: &str, is_elevated: bool) -> Result<()> {
    let path = verify_file_path(data_dir, nonce)?;
    let tmp = path.with_extension("json.tmp");
    let body = serde_json::to_vec(&VerifyPayload {
        verified: true,
        is_elevated,
        pid: std::process::id(),
    })?;
    let _ = std::fs::remove_file(&tmp);
    // The non-root parent has to read this non-secret status even under umask 0077.
    write_new_regular(&tmp, &body, Some(0o644))?;
    if let Err(err) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(anyhow::Error::new(err).context("unable to commit elevation verification"));
    }
    Ok(())
}

/// Poll the verification file written by the elevated child.
/// Returns `Some(true)` if secondary admin verification succeeded,
/// `Some(false)` if the child reported non-elevated, or `None` while still pending.
#[cfg(any(windows, target_os = "linux", target_os = "macos", test))]
pub(crate) fn read_verified_result(data_dir: &Path, nonce: &str) -> Option<bool> {
    let path = verify_file_path(data_dir, nonce).ok()?;
    let raw = std::fs::read_to_string(path).ok()?;
    let payload: VerifyPayload = serde_json::from_str(&raw).ok()?;
    payload.verified.then_some(payload.is_elevated)
}

pub(crate) fn cleanup_verify_file(data_dir: &Path, nonce: &str) {
    if let Ok(path) = verify_file_path(data_dir, nonce) {
        let _ = std::fs::remove_file(path);
    }
}

/// Outcome of requesting OS elevation (Windows UAC, Linux `pkexec`, macOS `osascript`).
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(crate) enum UacLaunchOutcome {
    /// Prompt launched and elevated child spawned; caller runs secondary verification.
    Spawned(ElevatedChild),
    /// User declined or dismissed the OS authorization prompt.
    #[cfg_attr(not(windows), allow(dead_code))]
    Cancelled,
    /// OS launch failed before verification could begin.
    Failed(String),
}

/// Result of inspecting the spawned elevation helper/child while waiting for
/// the verified token handshake file.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(crate) enum ChildState {
    Running,
    #[cfg_attr(windows, allow(dead_code))]
    Cancelled,
    Exited,
}

#[cfg(windows)]
pub(crate) struct ElevatedChild {
    handle: usize,
}

#[cfg(windows)]
impl ElevatedChild {
    /// Returns the child's exit state while polling the verification file.
    pub(crate) fn poll_state(&self) -> ChildState {
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        if self.handle == 0 {
            return ChildState::Running;
        }
        // WAIT_OBJECT_0 == 0
        if unsafe { WaitForSingleObject(self.handle as _, 0) == 0 } {
            ChildState::Exited
        } else {
            ChildState::Running
        }
    }

    /// Wait for the child to end and return its exit status.
    fn wait(&self) -> Option<u32> {
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, WaitForSingleObject, INFINITE,
        };
        if self.handle == 0 {
            return None;
        }
        let mut code = 1u32;
        // SAFETY: the handle is open and `code` is a valid out pointer.
        let read = unsafe {
            WaitForSingleObject(self.handle as _, INFINITE) == 0
                && GetExitCodeProcess(self.handle as _, &mut code) != 0
        };
        read.then_some(code)
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) struct ElevatedChild {
    child: parking_lot::Mutex<std::process::Child>,
    /// On macOS `osascript` returns exit 0 immediately after backgrounding the
    /// elevated child, so exit 0 must not abort handshake polling.
    background_launcher: bool,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl ElevatedChild {
    pub(crate) fn poll_state(&self) -> ChildState {
        let mut guard = self.child.lock();
        match guard.try_wait() {
            Ok(Some(status)) => {
                let code = status.code();
                if self.background_launcher && status.success() {
                    return ChildState::Running;
                }
                if code == Some(126) {
                    return ChildState::Cancelled;
                }
                #[cfg(target_os = "macos")]
                if self.background_launcher {
                    use std::io::Read as _;
                    let mut text = String::new();
                    if let Some(mut err) = guard.stderr.take() {
                        let _ = err.read_to_string(&mut text);
                    }
                    if is_osascript_cancel(&text) {
                        return ChildState::Cancelled;
                    }
                }
                ChildState::Exited
            }
            Ok(None) => ChildState::Running,
            Err(_) => ChildState::Exited,
        }
    }
}

#[cfg(any(target_os = "macos", test))]
fn escape_applescript_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\r' | '\n' => out.push(' '),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(any(target_os = "macos", test))]
fn is_osascript_cancel(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("-128") || lower.contains("user canceled") || lower.contains("user cancelled")
}

#[cfg(any(target_os = "linux", test))]
const LINUX_DISPLAY_ENV_KEYS: [&str; 7] = [
    "DISPLAY",
    "XAUTHORITY",
    "WAYLAND_DISPLAY",
    "XDG_RUNTIME_DIR",
    "DBUS_SESSION_BUS_ADDRESS",
    "LANG",
    "LC_ALL",
];

#[cfg(any(target_os = "linux", test))]
fn build_pkexec_env_args(pairs: impl IntoIterator<Item = (String, String)>) -> Vec<String> {
    pairs
        .into_iter()
        .filter(|(k, v)| {
            LINUX_DISPLAY_ENV_KEYS.contains(&k.as_str())
                && !v.is_empty()
                && !v.contains('\0')
                && !v.contains('\n')
        })
        .map(|(k, v)| format!("{k}={v}"))
        .collect()
}

/// Launch the current executable with Polkit (`pkexec`) preserving only
/// allowlisted display session variables so the elevated window can attach.
#[cfg(target_os = "linux")]
pub(crate) fn launch_elevated_uac(
    data_dir: &Path,
    nonce: &str,
    target: ElevationTarget,
) -> UacLaunchOutcome {
    let Ok(exe) = std::env::current_exe() else {
        return UacLaunchOutcome::Failed("Unable to locate current executable".into());
    };
    let Some(pkexec) = proxyfilter_engine::os_compat::find_in_path("pkexec") else {
        return UacLaunchOutcome::Failed("pkexec is not installed".into());
    };
    let mut cmd = std::process::Command::new(pkexec);
    cmd.arg("/usr/bin/env");
    cmd.args(build_pkexec_env_args(
        LINUX_DISPLAY_ENV_KEYS
            .into_iter()
            .filter_map(|key| std::env::var(key).ok().map(|val| (key.to_owned(), val))),
    ));
    cmd.arg(&exe)
        .arg("--data-dir")
        .arg(data_dir)
        .arg("--elevated-verify")
        .arg(nonce)
        .arg("--auto-activate")
        .arg(target.as_token())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    match cmd.spawn() {
        Ok(child) => UacLaunchOutcome::Spawned(ElevatedChild {
            child: parking_lot::Mutex::new(child),
            background_launcher: false,
        }),
        Err(err) => UacLaunchOutcome::Failed(err.to_string()),
    }
}

/// Run a boot-service admin command through `pkexec`. Returns `Err(())` when
/// `pkexec` is unavailable so the caller can show the manual `sudo` command.
#[cfg(target_os = "linux")]
pub(crate) fn run_service_command(flag: &str, data_dir: &Path) -> Result<Option<u32>, ()> {
    let exe = std::env::current_exe().map_err(|_| ())?;
    let pkexec = proxyfilter_engine::os_compat::find_in_path("pkexec").ok_or(())?;
    let status = std::process::Command::new(pkexec)
        .arg(&exe)
        .arg(flag)
        .arg(data_dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|_| ())?;
    Ok(status.code().map(|c| c as u32))
}

/// Build the macOS `osascript` command line invoking `shell_cmd` with
/// Authorization Services.
#[cfg(any(target_os = "macos", test))]
fn build_osascript_script(shell_cmd: &str) -> String {
    format!(
        "do shell script \"{}\" with administrator privileges",
        escape_applescript_string(shell_cmd)
    )
}

/// Launch the current executable via macOS Authorization Services (`osascript`)
/// in the background so handshake polling runs without blocking the dialog.
#[cfg(target_os = "macos")]
pub(crate) fn launch_elevated_uac(
    data_dir: &Path,
    nonce: &str,
    target: ElevationTarget,
) -> UacLaunchOutcome {
    let Ok(exe) = std::env::current_exe() else {
        return UacLaunchOutcome::Failed("Unable to locate current executable".into());
    };
    let q = crate::service::shell_single_quote;
    let shell_cmd = format!(
        "{} --data-dir {} --elevated-verify {} --auto-activate {} >/dev/null 2>&1 </dev/null &",
        q(&exe.to_string_lossy()),
        q(&data_dir.to_string_lossy()),
        q(nonce),
        q(target.as_token()),
    );
    match std::process::Command::new("/usr/bin/osascript")
        .args(["-e", &build_osascript_script(&shell_cmd)])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
    {
        Ok(child) => UacLaunchOutcome::Spawned(ElevatedChild {
            child: parking_lot::Mutex::new(child),
            background_launcher: true,
        }),
        Err(err) => UacLaunchOutcome::Failed(err.to_string()),
    }
}

/// Run a boot-service admin command via macOS `osascript`. Returns `Err(())`
/// when `osascript` cannot run so the caller falls back to the manual `sudo` command.
#[cfg(target_os = "macos")]
pub(crate) fn run_service_command(flag: &str, data_dir: &Path) -> Result<Option<u32>, ()> {
    let exe = std::env::current_exe().map_err(|_| ())?;
    let q = crate::service::shell_single_quote;
    let shell_cmd = format!(
        "{} {} {}",
        q(&exe.to_string_lossy()),
        q(flag),
        q(&data_dir.to_string_lossy()),
    );
    let output = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", &build_osascript_script(&shell_cmd)])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|_| ())?;
    if output.status.success() {
        return Ok(Some(0));
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    if is_osascript_cancel(&stderr) {
        return Ok(Some(126));
    }
    Ok(output.status.code().map(|c| c as u32))
}

#[cfg(windows)]
impl Drop for ElevatedChild {
    fn drop(&mut self) {
        if self.handle != 0 {
            use windows_sys::Win32::Foundation::CloseHandle;
            unsafe {
                CloseHandle(self.handle as _);
            }
        }
    }
}

/// Launch the current executable with official Windows UAC (`runas`) passing
/// `--data-dir`, `--elevated-verify <nonce>`, and `--auto-activate <target>`.
#[cfg(windows)]
pub(crate) fn launch_elevated_uac(
    data_dir: &Path,
    nonce: &str,
    target: ElevationTarget,
) -> UacLaunchOutcome {
    let params = format!(
        "--data-dir {} --elevated-verify {} --auto-activate {}",
        crate::service::quote_windows_arg(&data_dir.to_string_lossy()),
        nonce,
        target.as_token()
    );
    run_as_administrator(&params)
}

/// Run one of the service commands of this program with administrator rights
/// and wait for its exit status. `None` when it did not run.
#[cfg(windows)]
pub(crate) fn run_service_command(flag: &str, data_dir: &Path) -> Option<u32> {
    let params = format!(
        "{flag} {}",
        crate::service::quote_windows_arg(&data_dir.to_string_lossy())
    );
    match run_as_administrator(&params) {
        UacLaunchOutcome::Spawned(child) => child.wait(),
        _ => None,
    }
}

/// Start this program through the Windows elevation prompt.
#[cfg(windows)]
fn run_as_administrator(params: &str) -> UacLaunchOutcome {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_CANCELLED};
    use windows_sys::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let Ok(exe) = std::env::current_exe() else {
        return UacLaunchOutcome::Failed("Unable to locate current executable".into());
    };
    let wide = |s: &str| -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    };
    let verb = wide("runas");
    let file = wide(&exe.to_string_lossy());
    let parameters = wide(params);
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = parameters.as_ptr();
    info.nShow = SW_SHOWNORMAL;

    let ok = unsafe { ShellExecuteExW(&mut info) };
    if ok != 0 {
        UacLaunchOutcome::Spawned(ElevatedChild {
            handle: info.hProcess as usize,
        })
    } else {
        let code = unsafe { GetLastError() };
        if code == ERROR_CANCELLED {
            UacLaunchOutcome::Cancelled
        } else {
            UacLaunchOutcome::Failed(format!("Windows ShellExecuteExW failed (code {code})"))
        }
    }
}

/// Hand `pipe` to `sink` as it fills and return everything it carried.
#[cfg(windows)]
fn forward(pipe: Option<impl std::io::Read>, sink: &(dyn Fn(&[u8]) + Sync)) -> Vec<u8> {
    let mut all = Vec::new();
    let Some(mut pipe) = pipe else { return all };
    let mut buffer = [0; 4096];
    while let Ok(read @ 1..) = pipe.read(&mut buffer) {
        sink(&buffer[..read]);
        all.extend_from_slice(&buffer[..read]);
    }
    all
}

/// Download and SHA-256-verify official WHQL-signed Wintun 0.14.1 and WinDivert 2.2.2-A
/// directly into `<data_dir>/drivers/<arch>/` (no administrator privilege required).
pub(crate) fn download_verified_drivers(
    data_dir: &Path,
    sink: &(dyn Fn(&[u8]) + Sync),
) -> Result<()> {
    #[cfg(windows)]
    {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStringExt;
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let arch = proxyfilter_engine::driver_arch_dir();
        let target_dir = data_dir.join("drivers").join(arch);
        std::fs::create_dir_all(&target_dir).context("failed to create drivers directory")?;

        let mut buf = [0u16; 260];
        let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
        if len == 0 || len >= buf.len() {
            bail!("unable to locate Windows System32 directory");
        }
        let powershell = PathBuf::from(OsString::from_wide(&buf[..len]))
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe");

        let script = build_driver_download_script();
        let mut child = std::process::Command::new(powershell)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                script,
            ])
            .env("PF_DRIVER_OUT_DIR", &target_dir)
            .env("PF_DRIVER_ARCH", arch)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .context("unable to invoke PowerShell for driver download")?;
        // Both pipes are read at once so neither can fill up and stall the script.
        let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
        let (stdout, stderr) = std::thread::scope(|scope| {
            let errors = scope.spawn(|| forward(stderr, sink));
            let printed = forward(stdout, sink);
            (printed, errors.join().unwrap_or_default())
        });
        let status = child.wait().context("driver helper did not finish")?;
        if !status.success() {
            let stderr = String::from_utf8_lossy(&stderr).trim().to_owned();
            let stdout = String::from_utf8_lossy(&stdout).trim().to_owned();
            let detail = if !stderr.is_empty() { stderr } else { stdout };
            bail!(
                "{}",
                if detail.is_empty() {
                    format!("driver helper exited with {status}")
                } else {
                    detail.lines().next().unwrap_or(&detail).to_owned()
                }
            );
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (data_dir, sink);
        bail!("Windows driver download is only applicable on Windows")
    }
}

#[cfg(windows)]
fn build_driver_download_script() -> &'static str {
    r#"$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
try { [Console]::OutputEncoding = [System.Text.Encoding]::UTF8 } catch {}
$arch = $env:PF_DRIVER_ARCH
$outDir = $env:PF_DRIVER_OUT_DIR
if ([string]::IsNullOrWhiteSpace($outDir) -or [string]::IsNullOrWhiteSpace($arch)) { throw 'Missing driver env vars' }
New-Item -ItemType Directory -Force -Path $outDir | Out-Null
$tmp = Join-Path $env:TEMP ('pf-drv-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $tmp | Out-Null

function Assert-Sha([string]$p, [string]$exp) {
  $got = (Get-FileHash -Path $p -Algorithm SHA256).Hash.ToUpperInvariant()
  if ($got -ne $exp.ToUpperInvariant()) { throw "SHA-256 mismatch for $p" }
}
function Fetch([string[]]$urls, [string]$dst, [string]$sha) {
  $last = $null
  foreach ($u in $urls) {
    try {
      Write-Output "GET $u"
      $curl = (Get-Command curl.exe -ErrorAction SilentlyContinue).Source
      if ($curl) {
        & $curl -fsSL --connect-timeout 15 --max-time 60 $u -o $dst
        if ($LASTEXITCODE -ne 0) { throw "curl exit $LASTEXITCODE" }
      } else {
        Invoke-WebRequest -UseBasicParsing -Uri $u -OutFile $dst
      }
      Assert-Sha $dst $sha
      Write-Output "SHA-256 OK $(Split-Path -Leaf $dst)"
      return
    } catch {
      $last = $_
      Write-Output "FAILED $_"
      Remove-Item -Force $dst -ErrorAction SilentlyContinue
    }
  }
  throw "Download failed: $last"
}

$wintunShas = @{
  amd64 = 'E5DA8447DC2C320EDC0FC52FA01885C103DE8C118481F683643CACC3220DAFCE'
  arm64 = 'F7BA89005544BE9D85231A9E0D5F23B2D15B3311667E2DAD0DEBD344918A3F80'
  x86   = 'D694FA46AB4CFEBCB2632D094C7AA97278EEF2F8052438621766D863AE98A931'
}
try {
  if ($wintunShas.ContainsKey($arch)) {
    $dstWintun = Join-Path $outDir 'wintun.dll'
    $need = $true
    if (Test-Path $dstWintun) { try { Assert-Sha $dstWintun $wintunShas[$arch]; $need = $false } catch {} }
    if ($need) {
      $zip = Join-Path $tmp 'wintun.zip'
      Fetch @('https://www.wintun.net/builds/wintun-0.14.1.zip') $zip '07C256185D6EE3652E09FA55C0B673E2624B565E02C4B9091C79CA7D2F24EF51'
      Expand-Archive -Force $zip (Join-Path $tmp 'wintun')
      $src = Join-Path $tmp "wintun\wintun\bin\$arch\wintun.dll"
      Assert-Sha $src $wintunShas[$arch]
      Copy-Item -Force $src $dstWintun
    }
  }
  if ($arch -eq 'amd64' -or $arch -eq 'x86') {
    $sub = if ($arch -eq 'amd64') { 'x64' } else { 'x86' }
    $sysName = if ($arch -eq 'amd64') { 'WinDivert64.sys' } else { 'WinDivert32.sys' }
    $dllSha = if ($arch -eq 'amd64') { 'C1E060EE19444A259B2162F8AF0F3FE8C4428A1C6F694DCE20DE194AC8D7D9A2' } else { 'A321649090C21AAA7529CE5D019D242B1D5F2A2AFF04BC3224DB409641604A83' }
    $sysSha = if ($arch -eq 'amd64') { '8DA085332782708D8767BCACE5327A6EC7283C17CFB85E40B03CD2323A90DDC2' } else { '2F43F4251BE4D72DD56C91BF6CCE475D379EB9BA6C4DDA2BE3022EA633D5E807' }
    $dstDll = Join-Path $outDir 'WinDivert.dll'
    $dstSys = Join-Path $outDir $sysName
    $need = $true
    if ((Test-Path $dstDll) -and (Test-Path $dstSys)) {
      try { Assert-Sha $dstDll $dllSha; Assert-Sha $dstSys $sysSha; $need = $false } catch {}
    }
    if ($need) {
      $zip = Join-Path $tmp 'windivert.zip'
      Fetch @(
        'https://reqrypt.org/download/WinDivert-2.2.2-A.zip',
        'https://github.com/basil00/WinDivert/releases/download/v2.2.2/WinDivert-2.2.2-A.zip'
      ) $zip '63CB41763BB4B20F600B6DE04E991A9C2BE73279E317D4D82F237B150C5F3F15'
      Expand-Archive -Force $zip (Join-Path $tmp 'divert')
      $srcDll = Join-Path $tmp "divert\WinDivert-2.2.2-A\$sub\WinDivert.dll"
      $srcSys = Join-Path $tmp "divert\WinDivert-2.2.2-A\$sub\$sysName"
      Assert-Sha $srcDll $dllSha
      Assert-Sha $srcSys $sysSha
      Copy-Item -Force $srcDll $dstDll
      Copy-Item -Force $srcSys $dstSys
    }
  }
  # NT KERNEL's own WinpkFilter installer, as installer/fetch_drivers.ps1 takes it.
  # The NDIS mode checks it again and runs it on first start.
  $ndis = @{
    amd64 = @('x64',   '9C388C0B7F189F7FA98720BAE2CAECF7D64F30910838B80B438ECF8956B8502C')
    arm64 = @('ARM64', 'B13C6832C9E5C0C14948BBF5C17CCBE65DFF55C0F6069DF01494D97EBD1F3D69')
    x86   = @('x86',   'FF882C295F9BB0C4465B179E912AD2D2C41EADC053142BD2F125F49A85EE4E1F')
  }
  if ($ndis.ContainsKey($arch)) {
    $dstMsi = Join-Path $outDir 'WinpkFilter.msi'
    $need = $true
    if (Test-Path $dstMsi) { try { Assert-Sha $dstMsi $ndis[$arch][1]; $need = $false } catch {} }
    if ($need) {
      $msi = Join-Path $tmp 'WinpkFilter.msi'
      Fetch @("https://github.com/wiresock/ndisapi/releases/download/v3.6.2/Windows.Packet.Filter.3.6.2.1.$($ndis[$arch][0]).msi") $msi $ndis[$arch][1]
      Copy-Item -Force $msi $dstMsi
    }
  }
  Write-Output "Drivers ready in $outDir"
} finally {
  Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}
"#
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elevation_target_round_trips_all_tokens() {
        let cases = [
            ElevationTarget::Engine(EngineMode::Tun),
            ElevationTarget::Engine(EngineMode::WinDivert),
            ElevationTarget::Engine(EngineMode::WfpFirewall),
            ElevationTarget::StartActiveEngine,
            ElevationTarget::ElevateOnly,
        ];
        for target in cases {
            assert_eq!(ElevationTarget::from_token(target.as_token()), Some(target));
        }
        assert_eq!(ElevationTarget::from_token("invalid"), None);
    }

    #[test]
    fn verify_handshake_round_trips_and_rejects_traversal_nonces() {
        let dir = tempfile::tempdir().unwrap();
        let traversal = ["..", "evil"].join("/");
        let short = "x".repeat(5);
        assert!(verify_file_path(dir.path(), &traversal).is_err());
        assert!(verify_file_path(dir.path(), &short).is_err());

        let nonce = fresh_nonce();
        assert!(is_valid_nonce(&nonce));
        init_verify_file(dir.path(), &nonce).unwrap();
        assert_eq!(read_verified_result(dir.path(), &nonce), None);

        write_verified_result(dir.path(), &nonce, true).unwrap();
        assert_eq!(read_verified_result(dir.path(), &nonce), Some(true));

        cleanup_verify_file(dir.path(), &nonce);
        assert_eq!(read_verified_result(dir.path(), &nonce), None);
    }

    #[test]
    fn unix_elevation_escaping_and_env_filtering_stay_safe() {
        let escaped = escape_applescript_string("a\"b\\c\nd");
        assert_eq!(escaped, "a\\\"b\\\\c d");
        assert!(build_osascript_script("'/tmp/a'b'").contains("with administrator privileges"));
        assert!(is_osascript_cancel(
            "execution error: User canceled. (-128)"
        ));
        assert!(!is_osascript_cancel("permission denied"));
        let env = build_pkexec_env_args([
            ("DISPLAY".into(), ":0".into()),
            ("LD_PRELOAD".into(), "/tmp/evil.so".into()),
            ("WAYLAND_DISPLAY".into(), "wayland-0\nBAD".into()),
            ("XDG_RUNTIME_DIR".into(), "".into()),
        ]);
        assert_eq!(env, vec!["DISPLAY=:0"]);
    }
}
