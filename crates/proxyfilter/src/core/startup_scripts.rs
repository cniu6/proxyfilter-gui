//! Persistent user-defined startup scripts with safe direct-interpreter execution.
//!
//! Compiles identically with or without the `desktop` feature (no dependency on
//! optional `toml` or `tempfile` crates). Scripts are only launched automatically
//! at boot when the master switch is on AND the app is registered to start with
//! the system (boot service or desktop sign-in autostart).

pub(crate) use super::shared::{
    clamp_script, validate_config, validate_script, ScriptRunResult, ScriptShell, StartupScript,
    StartupScriptsConfig, DEFAULT_TIMEOUT_SECS, MAX_DELAY_SECS, MAX_SCRIPTS,
    MAX_SCRIPT_CONTENT_BYTES, MAX_TIMEOUT_SECS, MIN_TIMEOUT_SECS,
};
use anyhow::{bail, ensure, Context, Result};
use parking_lot::Mutex;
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
pub(crate) const MAX_OUTPUT_BYTES: usize = 16 * 1024;
/// How long to keep reading after a script ends.
const PIPE_GRACE: Duration = Duration::from_secs(1);

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static LAST_RESULTS: Mutex<Vec<ScriptRunResult>> = Mutex::new(Vec::new());
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
static ID_COUNTER: AtomicU64 = AtomicU64::new(0);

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

pub(crate) fn load_config(data_dir: &Path) -> Result<StartupScriptsConfig> {
    let path = config_path(data_dir);
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;
        match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&path)
        {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(StartupScriptsConfig::default());
            }
            Err(err) if err.raw_os_error() == Some(libc::ELOOP) => {
                bail!(
                    "refusing to read symlink startup scripts config: {}",
                    path.display()
                );
            }
            Err(err) => {
                return Err(err).with_context(|| format!("failed to open {}", path.display()));
            }
        }
    };
    #[cfg(windows)]
    let file = {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&path)
        {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(StartupScriptsConfig::default());
            }
            Err(err) => {
                return Err(err).with_context(|| format!("failed to open {}", path.display()));
            }
        };
        super::private_file::reject_symlink_handle(&file).with_context(|| {
            format!(
                "refusing to read reparse point startup scripts config: {}",
                path.display()
            )
        })?;
        file
    };
    #[cfg(not(any(unix, windows)))]
    let file = {
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(StartupScriptsConfig::default());
            }
            Err(err) => {
                return Err(err).with_context(|| format!("failed to stat {}", path.display()));
            }
        };
        ensure!(
            !meta.file_type().is_symlink(),
            "refusing to read symlink startup scripts config: {}",
            path.display()
        );
        File::open(&path).with_context(|| format!("failed to open {}", path.display()))?
    };
    ensure!(
        file.metadata()
            .with_context(|| format!("failed to inspect {}", path.display()))?
            .is_file(),
        "startup scripts config must be a regular file: {}",
        path.display()
    );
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

pub(crate) fn save_config(data_dir: &Path, cfg: &StartupScriptsConfig) -> Result<()> {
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

    fs::create_dir_all(data_dir)
        .with_context(|| format!("failed to create {}", data_dir.display()))?;
    let target = config_path(data_dir);
    let (tmp_path, mut tmp_file) = create_unique_private_file(data_dir, "pf-scripts-", ".tmp")?;
    let _cleanup = TempGuard::new(tmp_path.clone());
    // Hand ownership of saved config files to the data folder's owner (only
    // for config files in `data_dir`, never for temporary executable scripts).
    proxyfilter_core::config::give_to_folder_owner(&tmp_file, data_dir);
    tmp_file
        .write_all(encoded.as_bytes())
        .context("failed to write startup scripts temp file")?;
    tmp_file
        .sync_all()
        .context("failed to sync startup scripts temp file")?;
    drop(tmp_file);
    fs::rename(&tmp_path, &target)
        .with_context(|| format!("failed to replace {}", target.display()))?;
    Ok(())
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

/// True when a direct non-service launch (including CLI `scripts run`) is
/// permitted to execute `startup_scripts.toml` inside `data_dir`.
pub(crate) fn allows_direct_execution(
    data_dir: &Path,
    elevated: bool,
    admin_only: impl Fn(&Path) -> bool,
) -> bool {
    script_dir(data_dir, None, false, elevated, admin_only).is_some()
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
    let autostart = crate::service::sign_in_entry();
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
    create_unique_private_file_with_policy(dir, prefix, ext, false)
}

fn create_unique_private_file_with_policy(
    dir: &Path,
    prefix: &str,
    ext: &str,
    admin_only: bool,
) -> Result<(PathBuf, File)> {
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
            const GENERIC_WRITE_WITH_DAC: u32 = 0x4000_0000 | 0x0004_0000;
            opts.access_mode(GENERIC_WRITE_WITH_DAC)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }
        match opts.open(&path) {
            Ok(file) => {
                let secure_res = super::private_file::reject_symlink_handle(&file).and_then(|()| {
                    if admin_only {
                        super::private_file::restrict_file_admin_only(&file)
                    } else {
                        super::private_file::restrict_file_owner_only(&file)
                    }
                });
                if let Err(err) = secure_res {
                    drop(file);
                    let _ = fs::remove_file(&path);
                    return Err(err)
                        .with_context(|| format!("failed to secure {}", path.display()));
                }
                return Ok((path, file));
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(err).with_context(|| format!("failed to create {}", path.display()));
            }
        }
    }
    bail!("failed to allocate unique temp file in {}", dir.display())
}

/// Prepare and validate an administrator-only temporary script directory under
/// `base`, ensuring elevated execution never lands scripts in `std::env::temp_dir()`.
fn prepare_elevated_script_dir_in(
    base: &Path,
    require_root_owner: bool,
    check_admin_only: impl Fn(&Path) -> bool,
) -> Result<PathBuf> {
    fs::create_dir_all(base)
        .with_context(|| format!("failed to create protected base {}", base.display()))?;
    let base_meta = fs::symlink_metadata(base)
        .with_context(|| format!("failed to inspect protected base {}", base.display()))?;
    ensure!(
        base_meta.is_dir() && !base_meta.file_type().is_symlink(),
        "protected base is not a real directory: {}",
        base.display()
    );
    ensure!(
        check_admin_only(base),
        "protected base is writable without administrator rights: {}",
        base.display()
    );

    let dir = base.join("tmp-scripts");
    match fs::create_dir(&dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(err) => {
            return Err(err).with_context(|| {
                format!("failed to create elevated script dir {}", dir.display())
            });
        }
    }
    super::private_file::restrict_dir_admin_only(&dir)
        .with_context(|| format!("failed to secure elevated script dir {}", dir.display()))?;
    #[cfg(unix)]
    if require_root_owner {
        use std::os::unix::fs::MetadataExt;
        let meta = fs::symlink_metadata(&dir)
            .with_context(|| format!("failed to stat elevated script dir {}", dir.display()))?;
        ensure!(
            meta.uid() == 0 && (meta.mode() & 0o777) == 0o700,
            "elevated script dir must be owned by root with mode 0700: {}",
            dir.display()
        );
    }
    #[cfg(not(unix))]
    let _ = require_root_owner;
    ensure!(
        check_admin_only(&dir),
        "elevated script dir is writable without administrator rights: {}",
        dir.display()
    );
    Ok(dir)
}

fn prepare_elevated_script_dir() -> Result<PathBuf> {
    let base = crate::service::protected_dir()
        .context("protected directory unavailable for elevated script execution")?;
    prepare_elevated_script_dir_in(&base, true, crate::service::admin_only)
}

#[cfg(windows)]
fn windows_system32_dir() -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

    let mut buf = vec![0u16; 260];
    // SAFETY: `buf` is a writable UTF-16 buffer of `buf.len()` `u16` elements.
    let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if len == 0 {
        return None;
    }
    if len >= buf.len() {
        buf.resize(len + 1, 0);
        let retry = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
        if retry == 0 || retry >= buf.len() {
            return None;
        }
        buf.truncate(retry);
    } else {
        buf.truncate(len);
    }
    Some(PathBuf::from(OsString::from_wide(&buf)))
}

#[cfg(windows)]
struct ScriptJob(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl ScriptJob {
    fn attach(child: &std::process::Child) -> Option<Self> {
        use std::os::windows::io::AsRawHandle;
        use std::ptr::null;
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW};

        // SAFETY: creates an unnamed job object without KILL_ON_JOB_CLOSE so
        // normal completion leaves background tasks alone, while timeouts can
        // terminate the entire spawned tree explicitly.
        unsafe {
            let job = CreateJobObjectW(null(), null());
            if job.is_null() {
                return None;
            }
            if AssignProcessToJobObject(job, child.as_raw_handle() as _) == 0 {
                CloseHandle(job);
                return None;
            }
            Some(Self(job))
        }
    }

    fn terminate(&self) {
        use windows_sys::Win32::System::JobObjects::TerminateJobObject;
        unsafe {
            let _ = TerminateJobObject(self.0, 1);
        }
    }
}

#[cfg(windows)]
impl Drop for ScriptJob {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        unsafe {
            CloseHandle(self.0);
        }
    }
}

/// Resume the initial thread of a child process spawned with `CREATE_SUSPENDED`
/// after `ScriptJob::attach` has assigned it to the Job Object.
#[cfg(windows)]
fn resume_process_threads(pid: u32) -> std::io::Result<()> {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
    };
    use windows_sys::Win32::System::Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME};

    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            // SAFETY: `self.0` is a valid non-null Win32 handle owned exclusively here.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    // SAFETY: ToolHelp thread snapshot takes no pointers.
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if snap == INVALID_HANDLE_VALUE || snap.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    let _snap_guard = HandleGuard(snap);

    let mut entry = THREADENTRY32 {
        dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    // SAFETY: `snap` is valid and `entry.dwSize` is initialized.
    if unsafe { Thread32First(snap, &mut entry) } == 0 {
        return Err(std::io::Error::last_os_error());
    }

    let mut resumed = 0usize;
    loop {
        if entry.th32OwnerProcessID == pid {
            // SAFETY: `entry.th32ThreadID` belongs to our freshly spawned suspended child.
            let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
            if thread.is_null() {
                return Err(std::io::Error::last_os_error());
            }
            let _thread_guard = HandleGuard(thread);
            // SAFETY: `thread` was opened with THREAD_SUSPEND_RESUME.
            if unsafe { ResumeThread(thread) } == u32::MAX {
                return Err(std::io::Error::last_os_error());
            }
            resumed += 1;
        }
        entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
        // SAFETY: `snap` and `entry` are valid.
        if unsafe { Thread32Next(snap, &mut entry) } == 0 {
            break;
        }
    }
    if resumed == 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("no suspended main thread found for pid {pid}"),
        ));
    }
    Ok(())
}

/// Reject characters that `cmd.exe` interprets as variable expansion or command
/// metacharacters even inside `/S /C ""...""`.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn validate_cmd_script_path(path: &str) -> Result<()> {
    ensure!(
        !path.contains(['"', '\r', '\n', '\0', '%', '!', '&', '|', '<', '>', '^']),
        "unsafe cmd metacharacters in temp script path"
    );
    Ok(())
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

fn build_command(shell: ScriptShell, script_path: &Path) -> Result<Command> {
    let effective = shell.effective();
    let mut cmd = match effective {
        ScriptShell::PowerShell => {
            #[cfg(windows)]
            let mut c = {
                let exe = windows_system32_dir()
                    .and_then(|sys| {
                        let v1 = sys.join(r"WindowsPowerShell\v1.0\powershell.exe");
                        if v1.is_file() {
                            return Some(v1);
                        }
                        let direct = sys.join("powershell.exe");
                        direct.is_file().then_some(direct)
                    })
                    .unwrap_or_else(|| PathBuf::from("powershell.exe"));
                Command::new(exe)
            };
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
                let s = script_path
                    .to_str()
                    .context("temp script path is not valid UTF-8")?;
                validate_cmd_script_path(s)?;
                let exe = windows_system32_dir()
                    .map(|sys| sys.join("cmd.exe"))
                    .filter(|p| p.is_file())
                    .unwrap_or_else(|| PathBuf::from("cmd.exe"));
                let mut c = Command::new(exe);
                c.arg("/D")
                    .arg("/V:OFF")
                    .arg("/S")
                    .arg("/C")
                    .raw_arg(format!("\"\"{s}\"\""));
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
    let elevated = proxyfilter_engine::is_process_elevated();
    let temp_root = if elevated {
        match prepare_elevated_script_dir() {
            Ok(dir) => dir,
            Err(err) => return error_result(&script.id, start, err.to_string()),
        }
    } else {
        std::env::temp_dir()
    };
    run_script_in_dir_with_policy(script, &temp_root, elevated)
}

#[cfg(test)]
fn run_script_in_dir(script: &StartupScript, temp_root: &Path) -> ScriptRunResult {
    run_script_in_dir_with_policy(script, temp_root, false)
}

fn run_script_in_dir_with_policy(
    script: &StartupScript,
    temp_root: &Path,
    admin_only: bool,
) -> ScriptRunResult {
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
    let (tmp_path, mut tmp_file) = match create_unique_private_file_with_policy(
        temp_root,
        "pf-run-",
        effective.extension(),
        admin_only,
    ) {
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

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_SUSPENDED;
        // Start suspended so ScriptJob is attached before any user script code
        // can spawn descendant processes outside the job object.
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
    }

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) => {
            return error_result(&script.id, start, format!("failed to spawn script: {err}"))
        }
    };
    #[cfg(windows)]
    let job = ScriptJob::attach(&child);
    #[cfg(windows)]
    if let Err(err) = resume_process_threads(child.id()) {
        if let Some(ref job) = job {
            job.terminate();
        }
        let _ = child.kill();
        let _ = child.wait();
        return error_result(
            &script.id,
            start,
            format!("failed to resume suspended script process: {err}"),
        );
    }

    let stdout_handle = child.stdout.take().map(spawn_capped_reader);
    let stderr_handle = child.stderr.take().map(spawn_capped_reader);

    let deadline = Instant::now() + Duration::from_secs(u64::from(timeout_secs));
    let mut timed_out = false;
    let mut exit_code = None;
    let mut wait_err = None;

    let kill_tree = |child: &mut std::process::Child| {
        #[cfg(unix)]
        if let Ok(pgid) = i32::try_from(child.id()) {
            unsafe {
                let _ = libc::kill(-pgid, libc::SIGKILL);
            }
        }
        #[cfg(windows)]
        if let Some(ref job) = job {
            job.terminate();
        }
        let _ = child.kill();
        let _ = child.wait();
    };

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

fn decode_basic_inner(inner: &str, multiline: bool) -> Result<String> {
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars().peekable();
    while let Some(ch) = chars.next() {
        if !multiline {
            ensure!(ch != '"', "unescaped quote in TOML basic string");
        }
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
            ws @ (' ' | '\t' | '\n' | '\r') if multiline => {
                let mut saw_newline = ws == '\n';
                if ws == '\r' && chars.peek() == Some(&'\n') {
                    let _ = chars.next();
                    saw_newline = true;
                }
                while let Some(&next) = chars.peek() {
                    if matches!(next, ' ' | '\t' | '\n' | '\r') {
                        if next == '\n' {
                            saw_newline = true;
                        }
                        let _ = chars.next();
                    } else {
                        break;
                    }
                }
                ensure!(saw_newline, "invalid line-ending backslash in TOML string");
            }
            other => bail!("unsupported escape \\{other} in TOML string"),
        }
    }
    Ok(out)
}

fn decode_basic_string(raw: &str) -> Result<String> {
    let inner = raw
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .context("invalid TOML basic string")?;
    decode_basic_inner(inner, false)
}

fn decode_string_value(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.starts_with('"') {
        decode_basic_string(trimmed)
    } else if let Some(lit) = trimmed
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
    {
        ensure!(
            !lit.contains('\''),
            "unescaped single quote in TOML literal string"
        );
        Ok(lit.to_owned())
    } else {
        bail!("expected quoted TOML string")
    }
}

/// Locate a closing `"""` or `'''` in `line`, allowing 1 or 2 adjacent quote
/// characters immediately before the 3-quote delimiter per TOML v1.0.
fn find_multiline_close(line: &str, quote: u8) -> Result<Option<(usize, usize)>> {
    let bytes = line.as_bytes();
    let mut idx = 0;
    let mut escaped = false;
    while idx < bytes.len() {
        let b = bytes[idx];
        if quote == b'"' && escaped {
            escaped = false;
            idx += 1;
            continue;
        }
        if quote == b'"' && b == b'\\' {
            escaped = true;
            idx += 1;
            continue;
        }
        if b == quote {
            let mut run = 1;
            while idx + run < bytes.len() && bytes[idx + run] == quote {
                run += 1;
            }
            if run >= 3 {
                ensure!(
                    run <= 5,
                    "too many consecutive quotes in multiline TOML string"
                );
                let extra = run - 3;
                let body_end = idx + extra;
                let after_close = body_end + 3;
                ensure!(
                    strip_comment(&line[after_close..]).trim().is_empty(),
                    "unexpected trailing tokens after multiline TOML string"
                );
                return Ok(Some((body_end, after_close)));
            }
            idx += run;
            continue;
        }
        idx += 1;
    }
    Ok(None)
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
        let is_multiline;
        let val_str = if val_raw.starts_with("\"\"\"") {
            is_multiline = true;
            let raw_after_open = lines[i - 1]
                .split_once('=')
                .map(|(_, rhs)| rhs.trim_start())
                .and_then(|rhs| rhs.strip_prefix("\"\"\""))
                .unwrap_or("");
            if let Some((body_end, _)) = find_multiline_close(raw_after_open, b'"')? {
                owned_val = decode_basic_inner(&raw_after_open[..body_end], true)?;
                owned_val.as_str()
            } else {
                let mut acc = String::new();
                let mut has_line = false;
                if !raw_after_open.is_empty() {
                    acc.push_str(raw_after_open);
                    has_line = true;
                }
                let mut closed = false;
                while i < lines.len() {
                    let line = lines[i];
                    i += 1;
                    if let Some((body_end, _)) = find_multiline_close(line, b'"')? {
                        if has_line {
                            acc.push('\n');
                        }
                        acc.push_str(&line[..body_end]);
                        closed = true;
                        break;
                    }
                    if has_line {
                        acc.push('\n');
                    } else {
                        has_line = true;
                    }
                    acc.push_str(line);
                }
                ensure!(closed, "unterminated multiline TOML basic string");
                owned_val = decode_basic_inner(&acc, true)?;
                owned_val.as_str()
            }
        } else if val_raw.starts_with("'''") {
            is_multiline = true;
            let raw_after_open = lines[i - 1]
                .split_once('=')
                .map(|(_, rhs)| rhs.trim_start())
                .and_then(|rhs| rhs.strip_prefix("'''"))
                .unwrap_or("");
            if let Some((body_end, _)) = find_multiline_close(raw_after_open, b'\'')? {
                owned_val = raw_after_open[..body_end].to_owned();
                owned_val.as_str()
            } else {
                let mut acc = String::new();
                let mut has_line = false;
                if !raw_after_open.is_empty() {
                    acc.push_str(raw_after_open);
                    has_line = true;
                }
                let mut closed = false;
                while i < lines.len() {
                    let line = lines[i];
                    i += 1;
                    if let Some((body_end, _)) = find_multiline_close(line, b'\'')? {
                        if has_line {
                            acc.push('\n');
                        }
                        acc.push_str(&line[..body_end]);
                        closed = true;
                        break;
                    }
                    if has_line {
                        acc.push('\n');
                    } else {
                        has_line = true;
                    }
                    acc.push_str(line);
                }
                ensure!(closed, "unterminated multiline TOML literal string");
                owned_val = acc;
                owned_val.as_str()
            }
        } else {
            is_multiline = false;
            val_raw
        };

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

    #[test]
    fn multiline_strings_preserve_shebangs_and_reject_malformed_quotes() {
        let dir = tempfile::tempdir().unwrap();
        let manual = r#"
enabled = true

[[items]]
id = "ml-lit"
name = "Literal Shebang"
shell = "sh"
content = '''
#!/bin/sh
echo "hello" # keep comment inside script
'''

[[items]]
id = "ml-basic"
name = "Basic Multiline"
shell = "bash"
content = """
echo "quoted"
echo "line2"""" # trailing comment
"#;
        fs::write(config_path(dir.path()), manual).unwrap();
        let expected: StartupScriptsConfig = toml::from_str(manual).unwrap();
        let loaded = load_config(dir.path()).unwrap();
        assert_eq!(loaded, expected);
        assert!(loaded.items[0].content.starts_with("#!/bin/sh\n"));

        for bad in [
            "enabled = true\n[[items]]\nid = \"s1\"\nname = \"foo\" \"bar\"\ncontent = \"ok\"\n",
            "enabled = true\n[[items]]\nid = \"s1\"\nname = 'foo' 'bar'\ncontent = \"ok\"\n",
        ] {
            assert!(decode_toml(bad).is_err(), "expected error for: {bad}");
        }
    }

    #[test]
    fn script_in_temp_dir_with_metacharacters_executes_safely() {
        let dir = tempfile::tempdir().unwrap();
        let safe_parens = dir.path().join(if cfg!(windows) {
            "pf (safe dir)"
        } else {
            "pf (a & b)"
        });
        fs::create_dir_all(&safe_parens).unwrap();
        let script = StartupScript {
            id: "meta".into(),
            name: "meta".into(),
            enabled: true,
            shell: if cfg!(windows) {
                ScriptShell::Cmd
            } else {
                ScriptShell::Sh
            },
            content: if cfg!(windows) {
                "@echo off\r\necho safe-path-ok".into()
            } else {
                "echo safe-path-ok".into()
            },
            working_dir: None,
            delay_secs: 0,
            timeout_secs: 10,
        };
        let res = run_script_in_dir(&script, &safe_parens);
        assert!(!res.timed_out);
        assert!(res.error.is_none(), "{res:?}");
        assert_eq!(res.exit_code, Some(0));
        assert!(res.stdout.contains("safe-path-ok"), "stdout={}", res.stdout);

        for dangerous in [
            r"C:\Temp\pf (a & b)\run.cmd",
            r"C:\Temp\%TEMP%\run.cmd",
            r"C:\Temp\!VAR!\run.cmd",
            r"C:\Temp\a|b\run.cmd",
            r"C:\Temp\a<b\run.cmd",
            r"C:\Temp\a>b\run.cmd",
            r"C:\Temp\a^b\run.cmd",
        ] {
            assert!(
                validate_cmd_script_path(dangerous).is_err(),
                "must reject cmd metacharacters in {dangerous}"
            );
            #[cfg(windows)]
            assert!(
                build_command(ScriptShell::Cmd, Path::new(dangerous)).is_err(),
                "build_command(Cmd) must reject {dangerous}"
            );
        }
        assert!(validate_cmd_script_path(r"C:\Program Files (x86)\ProxyFilter\run.cmd").is_ok());
    }

    #[test]
    fn elevated_script_dir_validates_admin_only_and_rejects_unprotected_base() {
        let dir = tempfile::tempdir().unwrap();
        assert!(prepare_elevated_script_dir_in(dir.path(), false, |_| false).is_err());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let ready = prepare_elevated_script_dir_in(dir.path(), false, |_| true).unwrap();
            assert_eq!(
                fs::symlink_metadata(&ready).unwrap().permissions().mode() & 0o777,
                0o700
            );

            let sym_base = tempfile::tempdir().unwrap();
            let link = sym_base.path().join("tmp-scripts");
            std::os::unix::fs::symlink(dir.path(), &link).unwrap();
            assert!(prepare_elevated_script_dir_in(sym_base.path(), false, |_| true).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn load_config_rejects_symlink_target() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("outside.toml");
        fs::write(&outside, "enabled = true\n").unwrap();
        std::os::unix::fs::symlink(&outside, config_path(dir.path())).unwrap();
        assert!(load_config(dir.path()).is_err());
    }
}
