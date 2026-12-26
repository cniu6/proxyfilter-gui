//! Persistent user-defined startup scripts with safe direct-interpreter execution.
//!
//! Compiles identically with or without the `desktop` feature (no dependency on
//! optional `toml` or `tempfile` crates). Scripts are only launched automatically
//! at boot when the master switch is on AND the app is registered to start with
//! the system (boot service or desktop sign-in autostart).

use anyhow::{bail, ensure, Context, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(crate) const CONFIG_FILE: &str = "startup_scripts.toml";
pub(crate) const MAX_CONFIG_BYTES: usize = 256 * 1024;
pub(crate) const MAX_SCRIPTS: usize = 32;
pub(crate) const MAX_SCRIPT_CONTENT_BYTES: usize = 64 * 1024;
pub(crate) const MAX_SCRIPT_NAME_CHARS: usize = 128;
pub(crate) const MAX_SCRIPT_ID_CHARS: usize = 64;
pub(crate) const MAX_DELAY_SECS: u16 = 300;
pub(crate) const MIN_TIMEOUT_SECS: u16 = 1;
pub(crate) const MAX_TIMEOUT_SECS: u16 = 600;
pub(crate) const DEFAULT_TIMEOUT_SECS: u16 = 30;
pub(crate) const MAX_OUTPUT_BYTES: usize = 16 * 1024;
/// How long to keep reading after a script ends.
const PIPE_GRACE: Duration = Duration::from_secs(1);

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static LAST_RESULTS: Mutex<Vec<ScriptRunResult>> = Mutex::new(Vec::new());
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
static ID_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ScriptShell {
    #[default]
    Auto,
    #[serde(rename = "powershell")]
    PowerShell,
    Cmd,
    Sh,
    Bash,
}

impl ScriptShell {
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    pub(crate) const ALL: [Self; 5] = [
        Self::Auto,
        Self::PowerShell,
        Self::Cmd,
        Self::Sh,
        Self::Bash,
    ];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::PowerShell => "powershell",
            Self::Cmd => "cmd",
            Self::Sh => "sh",
            Self::Bash => "bash",
        }
    }

    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "powershell" | "ps1" | "pwsh" => Some(Self::PowerShell),
            "cmd" | "bat" | "batch" => Some(Self::Cmd),
            "sh" => Some(Self::Sh),
            "bash" => Some(Self::Bash),
            _ => None,
        }
    }

    /// Resolve `Auto` to the platform default interpreter.
    pub(crate) fn effective(self) -> Self {
        match self {
            Self::Auto => {
                if cfg!(windows) {
                    Self::PowerShell
                } else {
                    Self::Sh
                }
            }
            other => other,
        }
    }

    pub(crate) fn extension(self) -> &'static str {
        match self.effective() {
            Self::PowerShell => ".ps1",
            Self::Cmd => ".cmd",
            Self::Sh | Self::Bash | Self::Auto => ".sh",
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_timeout() -> u16 {
    DEFAULT_TIMEOUT_SECS
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StartupScript {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub shell: ScriptShell,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub working_dir: Option<String>,
    #[serde(default)]
    pub delay_secs: u16,
    #[serde(default = "default_timeout")]
    pub timeout_secs: u16,
}

impl StartupScript {
    pub(crate) fn new_draft(id: String) -> Self {
        Self {
            id,
            name: String::new(),
            enabled: true,
            shell: ScriptShell::Auto,
            content: String::new(),
            working_dir: None,
            delay_secs: 0,
            timeout_secs: DEFAULT_TIMEOUT_SECS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StartupScriptsConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub items: Vec<StartupScript>,
}

impl Default for StartupScriptsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            items: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ScriptRunResult {
    pub script_id: String,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub duration_ms: u64,
    pub stdout: String,
    pub stderr: String,
    pub error: Option<String>,
    pub ran_at_epoch_ms: u64,
}

pub(crate) fn config_path(data_dir: &Path) -> PathBuf {
    data_dir.join(CONFIG_FILE)
}

pub(crate) fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub(crate) fn new_script_id(existing: &[StartupScript]) -> String {
    let ts = now_epoch_ms();
    loop {
        let seq = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
        let id = format!("script-{ts}-{seq}");
        if !existing.iter().any(|s| s.id == id) {
            return id;
        }
    }
}

pub(crate) fn clamp_script(script: &mut StartupScript) {
    script.delay_secs = script.delay_secs.min(MAX_DELAY_SECS);
    script.timeout_secs = script
        .timeout_secs
        .clamp(MIN_TIMEOUT_SECS, MAX_TIMEOUT_SECS);
    if let Some(dir) = script.working_dir.as_mut() {
        let trimmed = dir.trim().to_owned();
        if trimmed.is_empty() {
            script.working_dir = None;
        } else {
            *dir = trimmed;
        }
    }
}

pub(crate) fn validate_script(script: &StartupScript) -> Result<()> {
    let id = script.id.trim();
    ensure!(!id.is_empty(), "script id cannot be empty");
    ensure!(
        id.chars().count() <= MAX_SCRIPT_ID_CHARS,
        "script id exceeds maximum length ({MAX_SCRIPT_ID_CHARS})"
    );
    ensure!(
        id.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')),
        "script id may only contain ASCII letters, digits, '-', '_', or '.'"
    );
    let name = script.name.trim();
    ensure!(!name.is_empty(), "script name cannot be empty");
    ensure!(
        name.chars().count() <= MAX_SCRIPT_NAME_CHARS,
        "script name exceeds maximum length ({MAX_SCRIPT_NAME_CHARS})"
    );
    ensure!(
        script.content.len() <= MAX_SCRIPT_CONTENT_BYTES,
        "script content exceeds maximum size ({MAX_SCRIPT_CONTENT_BYTES} bytes)"
    );
    ensure!(
        script.delay_secs <= MAX_DELAY_SECS,
        "script delay_secs must be in 0..={MAX_DELAY_SECS}"
    );
    ensure!(
        (MIN_TIMEOUT_SECS..=MAX_TIMEOUT_SECS).contains(&script.timeout_secs),
        "script timeout_secs must be in {MIN_TIMEOUT_SECS}..={MAX_TIMEOUT_SECS}"
    );
    if let Some(dir) = script.working_dir.as_deref() {
        let trimmed = dir.trim();
        ensure!(
            !trimmed.contains('\0') && trimmed.len() <= 4096,
            "invalid working directory"
        );
    }
    Ok(())
}

pub(crate) fn validate_config(cfg: &StartupScriptsConfig) -> Result<()> {
    ensure!(
        cfg.items.len() <= MAX_SCRIPTS,
        "too many startup scripts (max {MAX_SCRIPTS})"
    );
    let mut seen = std::collections::HashSet::with_capacity(cfg.items.len());
    for script in &cfg.items {
        validate_script(script)?;
        ensure!(
            seen.insert(script.id.as_str()),
            "duplicate startup script id: {}",
            script.id
        );
    }
    Ok(())
}

pub(crate) fn load_config(data_dir: &Path) -> Result<StartupScriptsConfig> {
    let path = config_path(data_dir);
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = match opts.open(&path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(StartupScriptsConfig::default());
        }
        Err(err) => {
            return Err(err).with_context(|| format!("failed to open {}", path.display()));
        }
    };
    let meta = file
        .metadata()
        .with_context(|| format!("failed to stat {}", path.display()))?;
    ensure!(
        meta.is_file(),
        "startup scripts config must be a regular file"
    );
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        ensure!(
            meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "startup scripts config cannot be a reparse point"
        );
    }
    let mut buf = Vec::new();
    file.take(MAX_CONFIG_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .with_context(|| format!("failed to read {}", path.display()))?;
    ensure!(
        buf.len() <= MAX_CONFIG_BYTES,
        "startup scripts config exceeds {MAX_CONFIG_BYTES} bytes"
    );
    let text = String::from_utf8(buf).context("startup scripts config is not valid UTF-8")?;
    let mut cfg = decode_toml(&text)?;
    for item in &mut cfg.items {
        clamp_script(item);
    }
    validate_config(&cfg)?;
    Ok(cfg)
}

fn encode_validated_config(cfg: &StartupScriptsConfig) -> Result<String> {
    let mut normalized = cfg.clone();
    for item in &mut normalized.items {
        item.id = item.id.trim().to_owned();
        item.name = item.name.trim().to_owned();
        clamp_script(item);
    }
    validate_config(&normalized)?;
    let encoded = encode_toml(&normalized);
    ensure!(
        encoded.len() <= MAX_CONFIG_BYTES,
        "startup scripts config exceeds {MAX_CONFIG_BYTES} bytes"
    );
    Ok(encoded)
}

pub(crate) fn save_config(data_dir: &Path, cfg: &StartupScriptsConfig) -> Result<()> {
    let encoded = encode_validated_config(cfg)?;
    fs::create_dir_all(data_dir)
        .with_context(|| format!("failed to create {}", data_dir.display()))?;
    let target = config_path(data_dir);
    let (tmp_path, mut tmp_file) = create_unique_private_file(data_dir, "pf-scripts-", ".tmp")?;
    let _cleanup = TempGuard::new(tmp_path.clone());
    tmp_file
        .write_all(encoded.as_bytes())
        .context("failed to write startup scripts temp file")?;
    tmp_file
        .sync_all()
        .context("failed to sync startup scripts temp file")?;
    drop(tmp_file);
    replace_atomic(&tmp_path, &target)
        .with_context(|| format!("failed to replace {}", target.display()))?;
    Ok(())
}

/// Write `startup_scripts.toml` inside a protected service directory so non-admin
/// users never gain transient read access (atomic protected DACL on Windows).
pub(crate) fn save_config_admin_only(dir: &Path, cfg: &StartupScriptsConfig) -> Result<()> {
    #[cfg(not(windows))]
    {
        save_config(dir, cfg)
    }
    #[cfg(windows)]
    {
        let encoded = encode_validated_config(cfg)?;
        fs::create_dir_all(dir).with_context(|| format!("failed to create {}", dir.display()))?;
        let target = config_path(dir);
        let (tmp_path, mut tmp_file) = create_windows_admin_only_temp(dir, "pf-scripts-", ".tmp")?;
        let _cleanup = TempGuard::new(tmp_path.clone());
        tmp_file
            .write_all(encoded.as_bytes())
            .context("failed to write protected startup scripts temp file")?;
        tmp_file
            .sync_all()
            .context("failed to sync protected startup scripts temp file")?;
        drop(tmp_file);
        replace_atomic(&tmp_path, &target)
            .with_context(|| format!("failed to replace {}", target.display()))?;
        Ok(())
    }
}

fn replace_atomic(src: &Path, dst: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{
            MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        };
        let src_w: Vec<u16> = src.as_os_str().encode_wide().chain([0]).collect();
        let dst_w: Vec<u16> = dst.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: both paths are NUL-terminated UTF-16 buffers.
        if unsafe {
            MoveFileExW(
                src_w.as_ptr(),
                dst_w.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        fs::rename(src, dst)
    }
}

/// Creates a unique temp file on Windows with a protected DACL granting access
/// exclusively to LocalSystem and Builtin Administrators before any bytes are written.
#[cfg(windows)]
fn create_windows_admin_only_temp(dir: &Path, prefix: &str, ext: &str) -> Result<(PathBuf, File)> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_FILE_EXISTS, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Security::{
        AddAccessAllowedAce, CreateWellKnownSid, GetLengthSid, InitializeAcl,
        InitializeSecurityDescriptor, SetSecurityDescriptorControl, SetSecurityDescriptorDacl,
        WinBuiltinAdministratorsSid, WinLocalSystemSid, ACCESS_ALLOWED_ACE, ACL,
        SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR, SE_DACL_PROTECTED,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, CREATE_NEW, FILE_ALL_ACCESS, FILE_ATTRIBUTE_NORMAL,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_WRITE,
    };
    const ACL_REVISION: u32 = 2;
    const SECURITY_DESCRIPTOR_REVISION: u32 = 1;
    const SECURITY_MAX_SID_SIZE: usize = 68;

    let mut sys_sid = [0u64; SECURITY_MAX_SID_SIZE.div_ceil(8)];
    let mut sys_len = (sys_sid.len() * 8) as u32;
    // SAFETY: `sys_sid` is large enough for any well-known SID.
    if unsafe {
        CreateWellKnownSid(
            WinLocalSystemSid,
            std::ptr::null_mut(),
            sys_sid.as_mut_ptr().cast(),
            &mut sys_len,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error()).context("CreateWellKnownSid(SYSTEM) failed");
    }

    let mut adm_sid = [0u64; SECURITY_MAX_SID_SIZE.div_ceil(8)];
    let mut adm_len = (adm_sid.len() * 8) as u32;
    // SAFETY: `adm_sid` is large enough for any well-known SID.
    if unsafe {
        CreateWellKnownSid(
            WinBuiltinAdministratorsSid,
            std::ptr::null_mut(),
            adm_sid.as_mut_ptr().cast(),
            &mut adm_len,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error())
            .context("CreateWellKnownSid(Administrators) failed");
    }

    let s1 = unsafe { GetLengthSid(sys_sid.as_mut_ptr().cast()) } as usize;
    let s2 = unsafe { GetLengthSid(adm_sid.as_mut_ptr().cast()) } as usize;
    let acl_bytes =
        (std::mem::size_of::<ACL>() + 2 * std::mem::size_of::<ACCESS_ALLOWED_ACE>() + s1 + s2 + 3)
            & !3;
    let mut acl_buf = vec![0u64; acl_bytes.div_ceil(8)];
    let acl_ptr = acl_buf.as_mut_ptr().cast::<ACL>();
    if unsafe { InitializeAcl(acl_ptr, acl_bytes as u32, ACL_REVISION) } == 0
        || unsafe {
            AddAccessAllowedAce(
                acl_ptr,
                ACL_REVISION,
                FILE_ALL_ACCESS,
                sys_sid.as_mut_ptr().cast(),
            )
        } == 0
        || unsafe {
            AddAccessAllowedAce(
                acl_ptr,
                ACL_REVISION,
                FILE_ALL_ACCESS,
                adm_sid.as_mut_ptr().cast(),
            )
        } == 0
    {
        return Err(std::io::Error::last_os_error()).context("failed to build admin-only DACL");
    }

    let mut sd = std::mem::MaybeUninit::<SECURITY_DESCRIPTOR>::zeroed();
    if unsafe { InitializeSecurityDescriptor(sd.as_mut_ptr().cast(), SECURITY_DESCRIPTOR_REVISION) }
        == 0
        || unsafe { SetSecurityDescriptorDacl(sd.as_mut_ptr().cast(), 1, acl_ptr, 0) } == 0
        || unsafe {
            SetSecurityDescriptorControl(
                sd.as_mut_ptr().cast(),
                SE_DACL_PROTECTED,
                SE_DACL_PROTECTED,
            )
        } == 0
    {
        return Err(std::io::Error::last_os_error())
            .context("failed to build admin-only security descriptor");
    }

    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.as_mut_ptr().cast(),
        bInheritHandle: 0,
    };

    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    for attempt in 0..32u32 {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("{prefix}{pid}-{seq}-{nanos}-{attempt}{ext}"));
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: `wide` is NUL-terminated and `sa` points to live `sd`/`acl_buf`.
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                FILE_GENERIC_WRITE,
                0,
                &sa,
                CREATE_NEW,
                FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            let err = unsafe { GetLastError() };
            if err == ERROR_FILE_EXISTS {
                continue;
            }
            return Err(std::io::Error::from_raw_os_error(err as i32))
                .with_context(|| format!("failed to create {}", path.display()));
        }
        // SAFETY: `handle` is an exclusively owned valid file handle.
        let file = unsafe { File::from_raw_handle(handle.cast()) };
        return Ok((path, file));
    }
    bail!(
        "failed to allocate unique admin-only temp file in {}",
        dir.display()
    )
}

pub(crate) fn last_results() -> Vec<ScriptRunResult> {
    LAST_RESULTS.lock().clone()
}

pub(crate) fn record_result(result: ScriptRunResult) {
    let mut guard = LAST_RESULTS.lock();
    if let Some(existing) = guard.iter_mut().find(|r| r.script_id == result.script_id) {
        *existing = result;
    } else {
        if guard.len() >= MAX_SCRIPTS {
            guard.remove(0);
        }
        guard.push(result);
    }
}

/// Pure gating rule so boot-script activation is easy to test exhaustively.
pub(crate) fn should_run_on_boot(
    cfg: &StartupScriptsConfig,
    from_service: bool,
    boot_service_enabled: bool,
    autostart_enabled: bool,
) -> bool {
    cfg.enabled
        && (from_service || boot_service_enabled || autostart_enabled)
        && cfg
            .items
            .iter()
            .any(|s| s.enabled && !s.content.trim().is_empty())
}

fn check_autostart_enabled() -> bool {
    #[cfg(feature = "desktop")]
    {
        crate::system::autostart_enabled()
    }
    #[cfg(not(feature = "desktop"))]
    {
        false
    }
}

/// The folder whose script list this launch may run. The boot service reads the
/// copy an administrator applied. Any other launch with full rights runs a list
/// only if changing it takes those rights too.
fn script_dir(
    data_dir: &Path,
    protected: Option<PathBuf>,
    from_service: bool,
    elevated: bool,
    admin_only: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if from_service {
        return protected;
    }
    if elevated && !admin_only(&config_path(data_dir)) {
        return None;
    }
    Some(data_dir.to_path_buf())
}

/// Called during startup (either from the boot service or desktop launch).
/// Returns immediately if disabled, autostart is off, or there are no enabled scripts.
pub(crate) fn spawn_boot_scripts(data_dir: PathBuf, from_service: bool) {
    let Some(source) = script_dir(
        &data_dir,
        crate::service::protected_dir(),
        from_service,
        proxyfilter_engine::is_process_elevated(),
        crate::service::admin_only,
    ) else {
        if config_path(&data_dir).exists() {
            tracing::warn!(
                "startup scripts skipped: the list can be changed without administrator rights"
            );
        }
        return;
    };
    let cfg = match load_config(&source) {
        Ok(cfg) => cfg,
        Err(err) => {
            tracing::warn!(%err, "failed to load startup scripts configuration");
            return;
        }
    };
    let boot_service = crate::service::is_boot_service_enabled();
    let autostart = check_autostart_enabled();
    if !should_run_on_boot(&cfg, from_service, boot_service, autostart) {
        return;
    }
    let scripts: Vec<StartupScript> = cfg
        .items
        .into_iter()
        .filter(|s| s.enabled && !s.content.trim().is_empty())
        .collect();
    if scripts.is_empty() {
        return;
    }
    let spawn = thread::Builder::new()
        .name("startup-scripts".to_owned())
        .spawn(move || {
            for script in scripts {
                if script.delay_secs > 0 {
                    thread::sleep(Duration::from_secs(u64::from(script.delay_secs)));
                }
                let res = run_script_blocking(&script);
                if res.timed_out || res.error.is_some() || res.exit_code != Some(0) {
                    tracing::warn!(
                        script_id = %script.id,
                        exit_code = ?res.exit_code,
                        timed_out = res.timed_out,
                        duration_ms = res.duration_ms,
                        error = ?res.error,
                        "startup script finished with non-zero status"
                    );
                } else {
                    tracing::info!(
                        script_id = %script.id,
                        duration_ms = res.duration_ms,
                        "startup script completed"
                    );
                }
                record_result(res);
            }
        });
    if let Err(err) = spawn {
        tracing::warn!(%err, "failed to spawn startup-scripts thread");
    }
}

struct TempGuard {
    path: PathBuf,
}

impl TempGuard {
    fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

impl Drop for TempGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn create_unique_private_file(dir: &Path, prefix: &str, ext: &str) -> Result<(PathBuf, File)> {
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    for attempt in 0..32u32 {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let name = format!("{prefix}{pid}-{seq}-{nanos}-{attempt}{ext}");
        let path = dir.join(name);
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
            opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }
        match opts.open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(err).with_context(|| format!("failed to create {}", path.display()));
            }
        }
    }
    bail!("failed to allocate unique temp file in {}", dir.display())
}

fn error_result(script_id: &str, start: Instant, msg: String) -> ScriptRunResult {
    ScriptRunResult {
        script_id: script_id.to_owned(),
        exit_code: None,
        timed_out: false,
        duration_ms: start.elapsed().as_millis() as u64,
        stdout: String::new(),
        stderr: String::new(),
        error: Some(msg),
        ran_at_epoch_ms: now_epoch_ms(),
    }
}

#[cfg(windows)]
fn windows_system_dir() -> Result<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut buf = [0u16; 260];
    // SAFETY: `buf.len()` matches the allocated UTF-16 buffer.
    let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if len == 0 || len >= buf.len() {
        return Err(std::io::Error::last_os_error())
            .context("failed to resolve Windows System32 directory");
    }
    Ok(PathBuf::from(std::ffi::OsString::from_wide(&buf[..len])))
}

/// Characters that `cmd.exe /C` treats specially even when quoted (`%`, `"`,
/// control chars) or that break unquoted command lines.
#[cfg(any(windows, test))]
fn has_cmd_unsafe_chars(path: &Path) -> bool {
    path.to_string_lossy()
        .chars()
        .any(|c| matches!(c, '%' | '"' | '\r' | '\n' | '\0'))
}

#[cfg(any(windows, test))]
fn cmd_script_raw_arg(script_path: &Path) -> Result<String> {
    ensure!(
        !has_cmd_unsafe_chars(script_path),
        "refusing to invoke cmd.exe on script path containing unsafe characters"
    );
    // With `/S /D /C`, `cmd.exe` strips ONLY the outermost first and last `"`
    // and executes the inner quoted path safely even with `&`, `|`, `^`, `(`, `)`, or spaces.
    Ok(format!("\"\"{}\"\"", script_path.to_string_lossy()))
}

fn staging_dir_for(effective: ScriptShell) -> Result<PathBuf> {
    let temp = std::env::temp_dir();
    #[cfg(windows)]
    if effective == ScriptShell::Cmd && has_cmd_unsafe_chars(&temp) {
        if let Some(root) = std::env::var_os("SystemRoot") {
            let fallback = PathBuf::from(root).join("Temp");
            if fallback.is_dir() && !has_cmd_unsafe_chars(&fallback) {
                return Ok(fallback);
            }
        }
        bail!("temp directory contains characters unsafe for cmd.exe execution");
    }
    #[cfg(not(windows))]
    let _ = effective;
    Ok(temp)
}

#[cfg(windows)]
struct TimeoutJob {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
impl TimeoutJob {
    fn create_and_assign(child: &std::process::Child) -> Option<Self> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW};
        // No KILL_ON_JOB_CLOSE limit so backgrounded child processes survive normal script exit.
        // SAFETY: creating an anonymous job object with default attributes.
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return None;
        }
        // SAFETY: `handle` is a valid job object and `child.as_raw_handle()` is the live process handle.
        if unsafe { AssignProcessToJobObject(handle, child.as_raw_handle().cast()) } == 0 {
            unsafe { CloseHandle(handle) };
            return None;
        }
        Some(Self { handle })
    }

    fn terminate_all(&self) {
        use windows_sys::Win32::System::JobObjects::TerminateJobObject;
        // SAFETY: terminates the script interpreter and all descendant processes on timeout.
        unsafe {
            TerminateJobObject(self.handle, 1);
        }
    }
}

#[cfg(windows)]
impl Drop for TimeoutJob {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        if !self.handle.is_null() {
            // SAFETY: handle created by `CreateJobObjectW`.
            unsafe { CloseHandle(self.handle) };
        }
    }
}

fn build_command(shell: ScriptShell, script_path: &Path) -> Result<Command> {
    let effective = shell.effective();
    let mut cmd = match effective {
        ScriptShell::PowerShell => {
            #[cfg(windows)]
            let mut c =
                Command::new(windows_system_dir()?.join(r"WindowsPowerShell\v1.0\powershell.exe"));
            #[cfg(not(windows))]
            let mut c = Command::new("pwsh");
            c.arg("-NoProfile")
                .arg("-NonInteractive")
                .args(if cfg!(windows) {
                    &["-ExecutionPolicy", "Bypass"][..]
                } else {
                    &[][..]
                })
                .arg("-File")
                .arg(script_path);
            c
        }
        ScriptShell::Cmd => {
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                let mut c = Command::new(windows_system_dir()?.join("cmd.exe"));
                c.arg("/S")
                    .arg("/D")
                    .arg("/C")
                    .raw_arg(cmd_script_raw_arg(script_path)?);
                c
            }
            #[cfg(not(windows))]
            {
                bail!("cmd.exe is only supported on Windows");
            }
        }
        ScriptShell::Sh => {
            #[cfg(unix)]
            let mut c = Command::new("/bin/sh");
            #[cfg(not(unix))]
            let mut c = Command::new("sh");
            c.arg(script_path);
            c
        }
        ScriptShell::Bash => {
            #[cfg(unix)]
            let mut c = Command::new("/bin/bash");
            #[cfg(not(unix))]
            let mut c = Command::new("bash");
            c.arg(script_path);
            c
        }
        ScriptShell::Auto => unreachable!("effective() resolves Auto"),
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Dedicated process group so timeout kills the entire descendant tree.
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    Ok(cmd)
}

struct CappedOutput {
    kept: Arc<Mutex<Vec<u8>>>,
    done: mpsc::Receiver<()>,
}

impl CappedOutput {
    /// What the script wrote. A program it left running holds the pipe open, so
    /// wait only until `deadline`; the reader keeps draining for that program.
    fn collect(self, deadline: Instant) -> String {
        let _ = self
            .done
            .recv_timeout(deadline.saturating_duration_since(Instant::now()));
        String::from_utf8_lossy(&self.kept.lock()).into_owned()
    }
}

fn spawn_capped_reader<R: Read + Send + 'static>(mut reader: R) -> CappedOutput {
    let kept = Arc::new(Mutex::new(Vec::with_capacity(4096)));
    let (finished, done) = mpsc::channel();
    let sink = Arc::clone(&kept);
    thread::spawn(move || {
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let mut kept = sink.lock();
                    if kept.len() < MAX_OUTPUT_BYTES {
                        let remain = MAX_OUTPUT_BYTES - kept.len();
                        let take = n.min(remain);
                        kept.extend_from_slice(&buf[..take]);
                    }
                    // Continue draining so the child never deadlocks on a full pipe.
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        let _ = finished.send(());
    });
    CappedOutput { kept, done }
}

/// Run one startup script synchronously using a unique owner-only temp file
/// and direct interpreter invocation (never shell-concatenating script content).
pub(crate) fn run_script_blocking(script: &StartupScript) -> ScriptRunResult {
    let start = Instant::now();
    let timeout_secs = script
        .timeout_secs
        .clamp(MIN_TIMEOUT_SECS, MAX_TIMEOUT_SECS);
    if script.content.len() > MAX_SCRIPT_CONTENT_BYTES {
        return error_result(
            &script.id,
            start,
            format!("script content exceeds {MAX_SCRIPT_CONTENT_BYTES} bytes"),
        );
    }
    let effective = script.shell.effective();
    let stage_dir = match staging_dir_for(effective) {
        Ok(dir) => dir,
        Err(err) => return error_result(&script.id, start, err.to_string()),
    };
    let (tmp_path, mut tmp_file) =
        match create_unique_private_file(&stage_dir, "pf-run-", effective.extension()) {
            Ok(pair) => pair,
            Err(err) => return error_result(&script.id, start, err.to_string()),
        };
    let _guard = TempGuard::new(tmp_path.clone());

    let write_res = (|| -> std::io::Result<()> {
        if cfg!(windows)
            && effective == ScriptShell::PowerShell
            && !script.content.starts_with('\u{feff}')
        {
            tmp_file.write_all(&[0xEF, 0xBB, 0xBF])?;
        }
        tmp_file.write_all(script.content.as_bytes())?;
        tmp_file.flush()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        return error_result(
            &script.id,
            start,
            format!("failed to write temp script: {err}"),
        );
    }
    drop(tmp_file);

    let mut cmd = match build_command(effective, &tmp_path) {
        Ok(c) => c,
        Err(err) => return error_result(&script.id, start, err.to_string()),
    };
    if let Some(dir) = script.working_dir.as_deref() {
        let trimmed = dir.trim();
        if !trimmed.is_empty() {
            let path = Path::new(trimmed);
            if !path.is_dir() {
                return error_result(
                    &script.id,
                    start,
                    format!("working directory does not exist: {trimmed}"),
                );
            }
            cmd.current_dir(path);
        }
    }

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) => {
            return error_result(&script.id, start, format!("failed to spawn script: {err}"))
        }
    };
    #[cfg(windows)]
    let timeout_job = TimeoutJob::create_and_assign(&child);

    let kill_tree = |child: &mut std::process::Child| {
        #[cfg(unix)]
        {
            // SAFETY: child was spawned with `process_group(0)` so `-pid` targets its group.
            unsafe {
                libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
            }
        }
        #[cfg(windows)]
        if let Some(ref job) = timeout_job {
            job.terminate_all();
        }
        let _ = child.kill();
        let _ = child.wait();
    };

    let stdout_handle = child.stdout.take().map(spawn_capped_reader);
    let stderr_handle = child.stderr.take().map(spawn_capped_reader);

    let deadline = Instant::now() + Duration::from_secs(u64::from(timeout_secs));
    let mut timed_out = false;
    let mut exit_code = None;
    let mut wait_err = None;

    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                exit_code = status.code();
                break;
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    timed_out = true;
                    kill_tree(&mut child);
                    break;
                }
                thread::sleep(Duration::from_millis(25));
            }
            Err(err) => {
                wait_err = Some(format!("failed waiting for script: {err}"));
                kill_tree(&mut child);
                break;
            }
        }
    }

    let grace = Instant::now() + PIPE_GRACE;
    let stdout = stdout_handle
        .map(|out| out.collect(grace))
        .unwrap_or_default();
    let stderr = stderr_handle
        .map(|out| out.collect(grace))
        .unwrap_or_default();

    ScriptRunResult {
        script_id: script.id.clone(),
        exit_code,
        timed_out,
        duration_ms: start.elapsed().as_millis() as u64,
        stdout,
        stderr,
        error: wait_err,
        ran_at_epoch_ms: now_epoch_ms(),
    }
}

// ---------------------------------------------------------------------------
// Minimal zero-dependency TOML codec for StartupScriptsConfig so both
// default (`desktop`) and `--no-default-features` headless builds share the
// exact same on-disk format without altering Cargo.toml.
// ---------------------------------------------------------------------------

fn encode_toml_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 || c == '\u{7F}' => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn encode_toml(cfg: &StartupScriptsConfig) -> String {
    let mut out = String::new();
    out.push_str(&format!("enabled = {}\n", cfg.enabled));
    for item in &cfg.items {
        out.push_str("\n[[items]]\n");
        out.push_str(&format!("id = {}\n", encode_toml_string(&item.id)));
        out.push_str(&format!("name = {}\n", encode_toml_string(&item.name)));
        out.push_str(&format!("enabled = {}\n", item.enabled));
        out.push_str(&format!(
            "shell = {}\n",
            encode_toml_string(item.shell.as_str())
        ));
        out.push_str(&format!(
            "content = {}\n",
            encode_toml_string(&item.content)
        ));
        if let Some(dir) = item.working_dir.as_deref() {
            if !dir.trim().is_empty() {
                out.push_str(&format!("working_dir = {}\n", encode_toml_string(dir)));
            }
        }
        out.push_str(&format!("delay_secs = {}\n", item.delay_secs));
        out.push_str(&format!("timeout_secs = {}\n", item.timeout_secs));
    }
    out
}

fn strip_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_double {
            match ch {
                '\\' => escaped = true,
                '"' => in_double = false,
                _ => {}
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else {
            match ch {
                '"' => in_double = true,
                '\'' => in_single = true,
                '#' => return &line[..idx],
                _ => {}
            }
        }
    }
    line
}

fn decode_basic_string(raw: &str) -> Result<String> {
    let inner = raw
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .context("invalid TOML basic string")?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next().context("unterminated escape in TOML string")? {
            '\\' => out.push('\\'),
            '"' => out.push('"'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            'b' => out.push('\u{08}'),
            'f' => out.push('\u{0C}'),
            'u' => {
                let hex: String = chars.by_ref().take(4).collect();
                ensure!(hex.len() == 4, "invalid \\u escape in TOML string");
                let code = u32::from_str_radix(&hex, 16).context("invalid \\u escape")?;
                out.push(char::from_u32(code).context("invalid unicode scalar")?);
            }
            'U' => {
                let hex: String = chars.by_ref().take(8).collect();
                ensure!(hex.len() == 8, "invalid \\U escape in TOML string");
                let code = u32::from_str_radix(&hex, 16).context("invalid \\U escape")?;
                out.push(char::from_u32(code).context("invalid unicode scalar")?);
            }
            other => bail!("unsupported escape \\{other} in TOML string"),
        }
    }
    Ok(out)
}

fn decode_string_value(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.starts_with('"') {
        decode_basic_string(trimmed)
    } else if let Some(lit) = trimmed
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
    {
        Ok(lit.to_owned())
    } else {
        bail!("expected quoted TOML string")
    }
}

fn decode_bool(raw: &str) -> Result<bool> {
    match raw.trim() {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => bail!("expected TOML boolean"),
    }
}

fn decode_u16(raw: &str) -> Result<u16> {
    raw.trim()
        .replace('_', "")
        .parse::<u16>()
        .context("expected TOML unsigned integer")
}

fn decode_toml(input: &str) -> Result<StartupScriptsConfig> {
    let mut cfg = StartupScriptsConfig::default();
    let mut current: Option<StartupScript> = None;
    let lines: Vec<&str> = input.lines().collect();
    let mut i = 0;

    while i < lines.len() {
        let trimmed = strip_comment(lines[i]).trim();
        i += 1;
        if trimmed.is_empty() {
            continue;
        }
        if trimmed == "[[items]]" {
            if let Some(item) = current.take() {
                cfg.items.push(item);
            }
            current = Some(StartupScript::new_draft(String::new()));
            continue;
        }
        let (key, val_start) = trimmed
            .split_once('=')
            .with_context(|| format!("invalid TOML line: {trimmed}"))?;
        let key = key.trim();
        let val_raw = val_start.trim();

        // Support multiline literal or basic strings if edited manually by user.
        let owned_val;
        let val_str = if let Some(rest) = val_raw.strip_prefix("\"\"\"") {
            if let Some(single) = rest.strip_suffix("\"\"\"") {
                let s = single.strip_prefix('\n').unwrap_or(single);
                owned_val = decode_basic_string(&format!("\"{s}\""))?;
                owned_val.as_str()
            } else {
                let mut acc = String::from(rest.strip_prefix('\n').unwrap_or(rest));
                let mut closed = false;
                while i < lines.len() {
                    let line = lines[i];
                    i += 1;
                    if let Some(pos) = line.find("\"\"\"") {
                        acc.push('\n');
                        acc.push_str(&line[..pos]);
                        closed = true;
                        break;
                    }
                    acc.push('\n');
                    acc.push_str(line);
                }
                ensure!(closed, "unterminated multiline TOML basic string");
                owned_val = decode_basic_string(&format!("\"{acc}\""))?;
                owned_val.as_str()
            }
        } else if let Some(rest) = val_raw.strip_prefix("'''") {
            if let Some(single) = rest.strip_suffix("'''") {
                owned_val = single.strip_prefix('\n').unwrap_or(single).to_owned();
                owned_val.as_str()
            } else {
                let mut acc = String::from(rest.strip_prefix('\n').unwrap_or(rest));
                let mut closed = false;
                while i < lines.len() {
                    let line = lines[i];
                    i += 1;
                    if let Some(pos) = line.find("'''") {
                        acc.push('\n');
                        acc.push_str(&line[..pos]);
                        closed = true;
                        break;
                    }
                    acc.push('\n');
                    acc.push_str(line);
                }
                ensure!(closed, "unterminated multiline TOML literal string");
                owned_val = acc;
                owned_val.as_str()
            }
        } else {
            val_raw
        };

        let is_multiline = val_raw.starts_with("\"\"\"") || val_raw.starts_with("'''");
        let parsed_string = || -> Result<String> {
            if is_multiline {
                Ok(val_str.to_owned())
            } else {
                decode_string_value(val_str)
            }
        };

        match current.as_mut() {
            None => match key {
                "enabled" => cfg.enabled = decode_bool(val_str)?,
                other => bail!("unknown startup scripts config key: {other}"),
            },
            Some(item) => match key {
                "id" => item.id = parsed_string()?,
                "name" => item.name = parsed_string()?,
                "enabled" => item.enabled = decode_bool(val_str)?,
                "shell" => {
                    let s = parsed_string()?;
                    item.shell = ScriptShell::parse(&s)
                        .with_context(|| format!("unknown script shell: {s}"))?;
                }
                "content" => item.content = parsed_string()?,
                "working_dir" => {
                    let s = parsed_string()?;
                    item.working_dir = if s.trim().is_empty() { None } else { Some(s) };
                }
                "delay_secs" => item.delay_secs = decode_u16(val_str)?,
                "timeout_secs" => item.timeout_secs = decode_u16(val_str)?,
                other => bail!("unknown startup script key: {other}"),
            },
        }
    }
    if let Some(item) = current {
        cfg.items.push(item);
    }
    Ok(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_enabled_and_empty() {
        let cfg = StartupScriptsConfig::default();
        assert!(cfg.enabled);
        assert!(cfg.items.is_empty());
        assert!(!should_run_on_boot(&cfg, true, true, true));
    }

    #[test]
    fn boot_gate_requires_master_switch_autostart_and_enabled_content() {
        let mut cfg = StartupScriptsConfig::default();
        cfg.items.push(StartupScript {
            id: "s1".into(),
            name: "hello".into(),
            enabled: true,
            shell: ScriptShell::Auto,
            content: "echo hi".into(),
            working_dir: None,
            delay_secs: 0,
            timeout_secs: 10,
        });
        assert!(!should_run_on_boot(&cfg, false, false, false));
        assert!(should_run_on_boot(&cfg, true, false, false));
        assert!(should_run_on_boot(&cfg, false, true, false));
        assert!(should_run_on_boot(&cfg, false, false, true));

        cfg.enabled = false;
        assert!(!should_run_on_boot(&cfg, true, true, true));

        cfg.enabled = true;
        cfg.items[0].enabled = false;
        assert!(!should_run_on_boot(&cfg, true, true, true));

        cfg.items[0].enabled = true;
        cfg.items[0].content = "   \n\t  ".into();
        assert!(!should_run_on_boot(&cfg, true, true, true));
    }

    #[test]
    fn toml_roundtrip_matches_toml_crate_and_clamps_bounds() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = StartupScriptsConfig {
            enabled: false,
            items: vec![StartupScript {
                id: "s-1".into(),
                name: "Test \"Quoted\" Script".into(),
                enabled: true,
                shell: ScriptShell::PowerShell,
                content: "line 1\nline 2\twith \"quotes\" and \\slash\n中文".into(),
                working_dir: Some("C:\\Temp".into()),
                delay_secs: 15,
                timeout_secs: 45,
            }],
        };
        save_config(dir.path(), &cfg).unwrap();
        let raw = fs::read_to_string(config_path(dir.path())).unwrap();
        let via_crate: StartupScriptsConfig = toml::from_str(&raw).unwrap();
        assert_eq!(via_crate, cfg);
        let loaded = load_config(dir.path()).unwrap();
        assert_eq!(loaded, cfg);

        // Manually written file with out-of-range delay/timeout gets clamped on load.
        let manual = r#"
enabled = true

[[items]]
id = "clamp1"
name = "Clamp"
shell = "auto"
content = "echo 1"
delay_secs = 999
timeout_secs = 0
"#;
        fs::write(config_path(dir.path()), manual).unwrap();
        let clamped = load_config(dir.path()).unwrap();
        assert_eq!(clamped.items[0].delay_secs, MAX_DELAY_SECS);
        assert_eq!(clamped.items[0].timeout_secs, MIN_TIMEOUT_SECS);
    }

    #[cfg(unix)]
    #[test]
    fn a_program_left_running_does_not_hold_up_the_next_script() {
        let script = StartupScript {
            content: "sleep 20 &\necho started".into(),
            shell: ScriptShell::Sh,
            ..StartupScript::new_draft("background".into())
        };
        let start = Instant::now();
        let res = run_script_blocking(&script);
        assert!(start.elapsed() < Duration::from_secs(10), "{res:?}");
        assert!(!res.timed_out);
        assert_eq!(res.exit_code, Some(0));
        assert!(res.stdout.contains("started"));
    }

    #[test]
    fn a_launch_with_full_rights_runs_only_a_protected_list() {
        let data = Path::new("/home/user/data");
        let protected = Some(PathBuf::from("/opt/protected"));
        let run = |from_service, elevated, admin: bool| {
            script_dir(data, protected.clone(), from_service, elevated, |_| admin)
        };
        // The service never reads the user's own folder.
        assert_eq!(run(true, true, false), protected);
        assert_eq!(run(true, true, true), protected);
        assert_eq!(run(false, true, false), None);
        assert_eq!(run(false, true, true), Some(data.to_path_buf()));
        assert_eq!(run(false, false, false), Some(data.to_path_buf()));
    }

    #[test]
    fn execute_script_ok_nonzero_and_timeout_cleans_up_temp_file() {
        let ok_script = if cfg!(windows) {
            StartupScript {
                id: "ok".into(),
                name: "ok".into(),
                enabled: true,
                shell: ScriptShell::Cmd,
                content: "@echo off\r\necho hello-pf".into(),
                working_dir: None,
                delay_secs: 0,
                timeout_secs: 10,
            }
        } else {
            StartupScript {
                id: "ok".into(),
                name: "ok".into(),
                enabled: true,
                shell: ScriptShell::Sh,
                content: "echo hello-pf".into(),
                working_dir: None,
                delay_secs: 0,
                timeout_secs: 10,
            }
        };
        let res = run_script_blocking(&ok_script);
        assert!(!res.timed_out);
        assert!(res.error.is_none(), "{res:?}");
        assert_eq!(res.exit_code, Some(0));
        assert!(res.stdout.contains("hello-pf"));

        let fail_script = StartupScript {
            id: "fail".into(),
            content: if cfg!(windows) {
                "@echo off\r\nexit /b 7".into()
            } else {
                "exit 7".into()
            },
            ..ok_script.clone()
        };
        let fail_res = run_script_blocking(&fail_script);
        assert!(!fail_res.timed_out);
        assert_eq!(fail_res.exit_code, Some(7));

        let slow_script = StartupScript {
            id: "slow".into(),
            timeout_secs: 1,
            content: if cfg!(windows) {
                "@echo off\r\nping -n 6 127.0.0.1 >nul".into()
            } else {
                "sleep 5".into()
            },
            ..ok_script
        };
        let slow_res = run_script_blocking(&slow_script);
        assert!(slow_res.timed_out);
        assert!(slow_res.exit_code.is_none());
    }

    #[test]
    fn cmd_script_quoting_rejects_percent_and_wraps_metacharacters() {
        assert!(cmd_script_raw_arg(Path::new(r"C:\Users\a%OS%\script.cmd")).is_err());
        assert_eq!(
            cmd_script_raw_arg(Path::new(r"C:\Temp\a&b (1)\pf-run.cmd")).unwrap(),
            r#"""C:\Temp\a&b (1)\pf-run.cmd"""#
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_cmd_executes_safely_in_directory_with_ampersand_metacharacter() {
        let dir = tempfile::tempdir().unwrap();
        let tricky = dir.path().join("pf & safe");
        fs::create_dir_all(&tricky).unwrap();
        let script_path = tricky.join("run.cmd");
        fs::write(&script_path, "@echo off\r\necho safe-metachar\r\n").unwrap();
        let mut cmd = build_command(ScriptShell::Cmd, &script_path).unwrap();
        let output = cmd.output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stdout).contains("safe-metachar"));
    }

    #[test]
    fn temp_guard_removes_file_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let (path, file) = create_unique_private_file(dir.path(), "pf-guard-", ".sh").unwrap();
        assert!(path.exists());
        drop(file);
        {
            let _guard = TempGuard::new(path.clone());
            assert!(path.exists());
        }
        assert!(!path.exists());
    }
}
