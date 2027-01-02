//! Single-process ownership of the listener, configuration and usage journal.

#[cfg(any(feature = "console", test))]
mod bundle;
pub(crate) mod cli;
pub(crate) mod cli_cmd;
mod commands;
mod encryption;
mod exit;
pub(crate) mod exit_guard;
#[cfg(feature = "console")]
mod exit_ip;
pub(crate) mod forwards;
mod health;
#[cfg(feature = "console")]
pub(crate) mod ip_info;
mod lifecycle;
#[cfg(feature = "console")]
pub(crate) mod net_check;
pub(crate) mod notices;
pub(crate) mod passphrase;
pub(crate) mod policy;
pub(crate) mod ports;
mod preferences;
mod private_file;
pub(crate) use private_file::write_private;
mod probes;
mod profiles;
mod remote;
#[cfg(all(windows, feature = "console"))]
mod session_end;
pub(crate) mod shared;
mod stack;
pub(crate) mod startup_scripts;
pub(crate) mod strict_mode;
fn should_defer_for_elevation(
    host: bool,
    respect_auto_start: bool,
    strict_boot: bool,
    level: proxyfilter_engine::ReadinessLevel,
) -> bool {
    host && respect_auto_start
        && !strict_boot
        && level == proxyfilter_engine::ReadinessLevel::NeedsElevation
}

#[cfg(feature = "console")]
pub(crate) mod rule_data;
#[cfg(test)]
mod tests;
#[cfg(feature = "console")]
pub(crate) mod update;
#[cfg(feature = "console")]
pub(crate) mod wifi;

use crate::{journal::Journal, problem::Problem};
use anyhow::{Context, Result};
use commands::Commands;
pub use commands::{AppCommand, CommandState};
#[cfg(feature = "console")]
#[cfg(feature = "desktop")]
pub(crate) use exit_ip::{ExitCheck, ExitRoute};
use parking_lot::{Mutex, RwLock, RwLockReadGuard};
use policy::LiveRules;
use preferences::LocalSettings;
use probes::Probes;
pub use profiles::SwitchReport;
use proxyfilter_core::{AppConfig, PersistenceStore, ProfileLibrary, TelemetryStore};
use proxyfilter_engine::{
    current_process_rss_kb, EngineDescriptor, EngineRegistry, EngineStatus, LoopGuard,
    SystemProxyManager, TrafficEngine,
};
#[cfg(feature = "desktop")]
pub(crate) use shared::Layer;
use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;
use tokio::time::{interval_at, MissedTickBehavior};

/// Whether the program runs on `name` (`windows`, `linux` or `macos`). The web
/// page asks the same of the computer that serves it.
#[cfg_attr(not(feature = "console"), allow(dead_code))]
pub(crate) fn os_is(name: &str) -> bool {
    std::env::consts::OS == name
}

#[cfg_attr(not(feature = "console"), allow(dead_code))]
pub(crate) fn known_os() -> bool {
    ["windows", "linux", "macos"].into_iter().any(os_is)
}

/// The window's own small files beside the profile, such as its preferences.
/// The web page reads and writes the same ones through the server.
#[cfg(feature = "desktop")]
pub(crate) fn read_ui_file(path: &std::path::Path) -> std::io::Result<String> {
    std::fs::read_to_string(path)
}

#[cfg(feature = "desktop")]
pub(crate) fn write_ui_file(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    std::fs::write(path, text)
}

/// Open a file the user picked. The web page reads what its browser handed it.
#[cfg(feature = "desktop")]
pub(crate) fn open_file(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    std::fs::File::open(path)
}

/// Save where the user picked; the web page hands it to the browser.
#[cfg(feature = "desktop")]
pub(crate) fn save_file(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, bytes)
}

const MAX_BLOCKING_THREADS: usize = 16;

/// Read-only committed profile. Submit changes through `UnifiedCore::try_submit`.
#[derive(Clone)]
pub struct ConfigView(Arc<RwLock<AppConfig>>);

impl ConfigView {
    /// Drop the guard before applying a modified clone or starting a probe.
    pub fn read(&self) -> RwLockReadGuard<'_, AppConfig> {
        self.0.read()
    }

    /// For a lookup made while the caller may already hold a read guard.
    #[cfg(feature = "console")]
    fn read_recursive(&self) -> RwLockReadGuard<'_, AppConfig> {
        self.0.read_recursive()
    }
}

/// Serializes configuration, probe publication and shutdown. The file lock also prevents
/// two processes sharing a data directory from overwriting each other's usage totals.
struct Session {
    _lock: File,
    want_running: bool,
    closing: bool,
}

/// Transaction state can be shared with a worker without owning the controller or runtime.
struct Lifecycle {
    config: ConfigView,
    revision: AtomicU64,
    rule_engine: LiveRules,
    active_engine: RwLock<Arc<dyn TrafficEngine>>,
    registry: EngineRegistry,
    ports: Arc<ports::Ports>,
    forwards: Arc<forwards::Forwards>,
    companions: stack::Companions,
    strict: strict_mode::StrictGate,
    system_port: RwLock<Option<String>>,
    #[cfg(feature = "console")]
    ip_info: Arc<ip_info::IpCache>,
    persistence: Arc<PersistenceStore>,
    session: Arc<Mutex<Option<Session>>>,
    engine_error: RwLock<Option<Problem>>,
    /// A rule names data that has not been downloaded.
    rule_data_missing: AtomicBool,
    journal: Arc<Journal>,
    profiles: Arc<ProfileLibrary>,
    /// Last profile write-through failure. Kept separate from `engine_error`
    /// because the committed config is already live and correct.
    profile_sync_error: RwLock<Option<Problem>>,
    probes: Arc<Probes>,
    #[cfg(feature = "console")]
    exit_ip: Arc<exit_ip::ExitIp>,
    system_proxy: Arc<SystemProxyManager>,
    #[cfg(test)]
    before_save: Mutex<Option<Box<dyn FnMut() + Send>>>,
}

/// Shared desktop and headless controller. Read-only views refer to the same committed
/// profile and policy as the lifecycle worker. Only this owner controls shutdown.
pub struct UnifiedCore {
    pub data_dir: PathBuf,
    pub config: ConfigView,
    pub rule_engine: LiveRules,
    pub telemetry: Arc<TelemetryStore>,
    pub loop_guard: Arc<LoopGuard>,
    pub system_proxy: Arc<SystemProxyManager>,
    lifecycle: Arc<Lifecycle>,
    commands: Arc<Commands>,
    /// What startup cleaned up or restored; the user can dismiss it.
    recovery: parking_lot::Mutex<Vec<Problem>>,
    settings: LocalSettings,
    sampler: tokio::task::JoinHandle<()>,
    /// Signalled by a remote shutdown request; `wait_for_exit` observes it.
    exit: tokio::sync::Notify,
    exit_flag: AtomicBool,
    /// Undoes system changes if this process dies without stopping.
    exit_guard: Option<exit_guard::ExitGuard>,
    /// The browser console; closed unless the user turned it on.
    pub(crate) web: crate::web::WebControl,
    runtime: Option<Runtime>,
}

#[derive(Clone, Copy)]
struct BootOptions {
    process: bool,
    respect_auto_start: bool,
}

impl UnifiedCore {
    /// Test helper: fail on corrupt storage; keep valid unavailable listeners editable.
    #[cfg(test)]
    pub(crate) fn boot(data_dir: PathBuf) -> Result<Arc<Self>> {
        Self::boot_with(data_dir, EngineRegistry::with_defaults())
    }

    #[cfg(test)]
    fn boot_with(data_dir: PathBuf, registry: EngineRegistry) -> Result<Arc<Self>> {
        Self::initialize(
            data_dir,
            registry,
            BootOptions {
                process: false,
                respect_auto_start: false,
            },
            None,
        )
    }

    /// Headless/service runtime with an optional passphrase to unlock encrypted storage.
    pub(crate) fn boot_process_with_passphrase(
        data_dir: PathBuf,
        passphrase: Option<&str>,
    ) -> Result<Arc<Self>> {
        Self::initialize(
            data_dir,
            EngineRegistry::with_defaults(),
            BootOptions {
                process: true,
                respect_auto_start: false,
            },
            passphrase,
        )
    }

    /// Desktop runtime: starts the active engine on launch when `auto_start_listener` is enabled.
    #[cfg_attr(not(feature = "console"), allow(dead_code))]
    pub(crate) fn boot_desktop(data_dir: PathBuf) -> Result<Arc<Self>> {
        Self::boot_desktop_with_passphrase(data_dir, None)
    }

    /// Desktop runtime with an optional passphrase to unlock encrypted storage.
    #[cfg_attr(not(feature = "console"), allow(dead_code))]
    pub(crate) fn boot_desktop_with_passphrase(
        data_dir: PathBuf,
        passphrase: Option<&str>,
    ) -> Result<Arc<Self>> {
        Self::initialize(
            data_dir,
            EngineRegistry::with_defaults(),
            BootOptions {
                process: true,
                respect_auto_start: true,
            },
            passphrase,
        )
    }

    fn initialize(
        data_dir: PathBuf,
        registry: EngineRegistry,
        opts: BootOptions,
        passphrase: Option<&str>,
    ) -> Result<Arc<Self>> {
        let lock = lock_directory(&data_dir)?;
        let persistence = Arc::new(PersistenceStore::new(&data_dir));
        let settings = LocalSettings::load(&persistence);
        let prefs = settings.value();
        let telemetry = Arc::new(TelemetryStore::new());
        let journal = Arc::new(
            Journal::open(&data_dir, prefs.retention_days)
                .mirror_into(Arc::clone(telemetry.mem_logs())),
        );
        if opts.process {
            crate::i18n::activate(prefs.language);
            notices::install(&journal);
        }
        if let Some(warning) = settings.warning() {
            journal.notice(warning);
        }
        // We hold the directory lock, so nothing of ours runs for this data
        // directory: undo what a killed, logged-out or powered-off run left.
        // Unit tests boot desktop cores too; they must never touch the host.
        let host = opts.process && !cfg!(test);
        let system_proxy = Arc::new(if host {
            exit_guard::system_proxy(&data_dir)
        } else {
            SystemProxyManager::new()
        });
        let mut cleared = Vec::new();
        if host {
            proxyfilter_engine::leftovers::init(&data_dir);
            if !proxyfilter_engine::leftovers::sweep().is_empty() {
                cleared.push(notices::LEFTOVERS_CLEARED);
            }
            match system_proxy.recover_leftover() {
                Ok(proxyfilter_engine::SystemProxyRecovery::Restored) => {
                    cleared.push(notices::SYSTEM_PROXY_RECOVERED);
                }
                Ok(_) => {}
                Err(err) => tracing::warn!(%err, "system proxy of the last run not restored"),
            }
            for notice in &cleared {
                journal.notice(*notice);
            }
        }
        // Keep the directory lock until startup errors have reached the writer.
        let load = || -> Result<_> {
            if persistence
                .is_encrypted()
                .map_err(|e| notices::classify(e, notices::CONFIG_READ))?
            {
                let pw = passphrase.ok_or_else(|| {
                    notices::classify(
                        anyhow::Error::new(proxyfilter_core::CryptoError::Locked),
                        notices::CONFIG_READ,
                    )
                })?;
                persistence
                    .unlock(pw)
                    .map_err(|e| notices::classify(e, notices::CONFIG_READ))?;
            }
            let (cfg, config_warning) = persistence
                .load_config_with_warning()
                .map_err(|e| notices::classify(e, notices::CONFIG_READ))?;
            cfg.validate()
                .map_err(|e| notices::classify(e, notices::CONFIG_INVALID))?;
            if config_warning.is_none()
                && !data_dir
                    .join("config.toml")
                    .try_exists()
                    .context(notices::CONFIG_READ)?
            {
                persistence
                    .save_config(&cfg)
                    .context(notices::CONFIG_CREATE)?;
            }
            let restored: Vec<_> = config_warning
                .map(|_| notices::CONFIG_RESTORED)
                .into_iter()
                .collect();
            for warning in &restored {
                journal.notice(*warning);
            }
            let recovery: Vec<_> = cleared.iter().copied().chain(restored).collect();
            let engine = registry
                .try_create(cfg.active_engine)
                .context(notices::ENGINE_UNKNOWN)?;
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .max_blocking_threads(MAX_BLOCKING_THREADS)
                .thread_name("proxyfilter-net")
                .enable_all()
                .build()
                .context(notices::RUNTIME_START)?;
            Ok((cfg, recovery, engine, runtime))
        };
        let (cfg, recovery, engine, runtime) = load().inspect_err(|error| {
            notices::record(&journal, error);
            journal.close();
        })?;
        telemetry.set_process_rss_kb(current_process_rss_kb());
        // A saved list of independent listeners can operate without starting a
        // privileged capture engine. Old headless profiles retain their behavior.
        let standalone = cfg.active_engine != proxyfilter_core::EngineMode::MixedInbound
            && !cfg.proxy_ports.is_empty();
        let start_now = cfg.auto_start_listener || (!opts.respect_auto_start && !standalone);
        let loop_guard = Arc::new(LoopGuard::new());
        loop_guard.sync_servers(&cfg.proxies);
        // Rules compile against whatever rule data was downloaded.
        proxyfilter_core::rulesets::install(proxyfilter_core::rulesets::RuleDataFiles::in_dir(
            &data_dir,
            &cfg.rule_lists,
        ));
        let missing_data = proxyfilter_core::rulesets::any_missing(&cfg.rules);
        let rule_engine = LiveRules::new(&cfg, Arc::clone(&telemetry), Arc::clone(&loop_guard));
        let ports = Arc::new(ports::Ports::default());
        let forwards = Arc::new(forwards::Forwards::default());
        let sampler = start_sampler(
            Arc::clone(&telemetry),
            ports.clone(),
            forwards.clone(),
            &runtime,
        );
        let session_key = persistence.session_key();
        #[cfg(feature = "console")]
        let ip_info = {
            // What earlier runs found out about the nodes' addresses.
            let cache = Arc::new(ip_info::IpCache::new(Arc::clone(telemetry.mem_logs())));
            cache.keep_in(&data_dir, session_key.clone());
            cache.retain(&cfg);
            cache
        };
        let lifecycle = Arc::new(Lifecycle {
            config: ConfigView(Arc::new(RwLock::new(cfg))),
            revision: AtomicU64::new(1),
            rule_engine,
            active_engine: RwLock::new(engine),
            registry,
            ports,
            forwards,
            companions: Default::default(),
            strict: Default::default(),
            system_port: RwLock::new(None),
            #[cfg(feature = "console")]
            ip_info,
            persistence,
            session: Arc::new(Mutex::new(Some(Session {
                _lock: lock,
                want_running: start_now,
                closing: false,
            }))),
            engine_error: RwLock::new(None),
            rule_data_missing: AtomicBool::new(missing_data),
            journal,
            profiles: Arc::new(ProfileLibrary::with_session_key(&data_dir, session_key)),
            profile_sync_error: RwLock::new(None),
            probes: Arc::new(Probes::default()),
            #[cfg(feature = "console")]
            exit_ip: Arc::default(),
            system_proxy: Arc::clone(&system_proxy),
            #[cfg(test)]
            before_save: Mutex::new(None),
        });
        let exit_guard = host.then(|| exit_guard::ExitGuard::spawn(&data_dir));
        let core = Arc::new(Self {
            data_dir,
            config: lifecycle.config.clone(),
            rule_engine: lifecycle.rule_engine.clone(),
            telemetry,
            loop_guard,
            system_proxy,
            lifecycle,
            commands: Arc::new(Commands::default()),
            recovery: parking_lot::Mutex::new(recovery),
            settings,
            sampler,
            exit_guard,
            exit: tokio::sync::Notify::new(),
            exit_flag: AtomicBool::new(false),
            web: Default::default(),
            runtime: Some(runtime),
        });
        core.lifecycle.boot_ports();
        core.lifecycle.boot_forwards();
        if opts.process {
            health::spawn(&core);
        }
        if host {
            crate::web::start(&core);
        }
        // With strict mode on, opening the app is how the network comes back,
        // so routing starts whatever the auto start setting says.
        let start_now = if host && core.strict_boot() {
            core.watch_strict();
            true
        } else {
            start_now
        };
        core.lifecycle.sync_strict();
        let active_mode = core.config.read().active_engine;
        let defer_elevation = if start_now && host && opts.respect_auto_start && !core.strict_boot()
        {
            let env = proxyfilter_engine::probe_host(Some(&core.data_dir));
            let level = proxyfilter_engine::assess_engine(active_mode, &env).level;
            should_defer_for_elevation(host, opts.respect_auto_start, false, level)
        } else {
            false
        };
        if defer_elevation {
            if let Some(session) = core.lifecycle.session.lock().as_mut() {
                session.want_running = false;
            }
            core.telemetry.mem_logs().push(
                proxyfilter_core::MemLogLevel::Info,
                proxyfilter_core::MemLogCategory::Engine,
                "startup",
                "Active engine requires administrator privileges; awaiting elevation",
            );
        } else if start_now {
            // A recoverable bind error is retained as a localized diagnostic by start_engine.
            let _ = core.start_engine();
        } else {
            core.telemetry.mem_logs().push(
                proxyfilter_core::MemLogLevel::Info,
                proxyfilter_core::MemLogCategory::Engine,
                "startup",
                "Desktop started with listener off (auto_start_listener=false)",
            );
        }
        Ok(core)
    }

    fn runtime(&self) -> &Runtime {
        self.runtime.as_ref().expect("runtime lives until Drop")
    }

    /// Run one of the core's own tasks to its end, for a caller off the runtime.
    #[cfg(feature = "console")]
    pub(crate) fn wait<T>(&self, task: impl std::future::Future<Output = T>) -> T {
        self.runtime().block_on(task)
    }

    /// Spawn a UI bridge wrapper future on the core runtime.
    #[cfg(feature = "desktop")]
    pub(crate) fn spawn_ui<T: Send + 'static>(
        &self,
        task: impl std::future::Future<Output = T> + Send + 'static,
    ) -> tokio::task::JoinHandle<T> {
        self.runtime().spawn(task)
    }

    /// True once a shutdown request (e.g. IPC quit) has been signalled.
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    pub(crate) fn exit_requested(&self) -> bool {
        self.exit_flag.load(Ordering::Acquire)
    }

    /// In-process revision of the last published profile, independent of TCP observations.
    pub fn config_revision(&self) -> u64 {
        self.lifecycle.revision.load(Ordering::Acquire)
    }

    /// Bind an editable clone to its revision while publication is excluded.
    pub fn config_snapshot(&self) -> (u64, AppConfig) {
        let cfg = self.config.read();
        (self.config_revision(), cfg.clone())
    }

    /// Registry metadata, including explicitly unavailable engines.
    pub fn engine_descriptors(&self) -> Vec<EngineDescriptor> {
        self.lifecycle.registry.descriptors()
    }

    /// Read the actual engine state, including asynchronous listener failures.
    pub fn engine_status(&self) -> EngineStatus {
        self.lifecycle.active_engine.read().status()
    }

    /// Why the running engine gave up on its own, if it says.
    fn engine_fault(&self) -> Option<Problem> {
        let issue = self.lifecycle.active_engine.read().fault()?;
        Some(Problem::from_error(&issue.into()))
    }
}

fn start_sampler(
    telemetry: Arc<TelemetryStore>,
    ports: Arc<ports::Ports>,
    forwards: Arc<forwards::Forwards>,
    runtime: &Runtime,
) -> tokio::task::JoinHandle<()> {
    let start = Instant::now();
    let sample = Duration::from_secs(1);
    runtime.spawn(async move {
        let mut previous = start;
        let mut interval = interval_at((start + sample).into(), sample);
        interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            let now = Instant::now();
            let label = chrono::Local::now().format("%H:%M:%S").to_string();
            ports.sample(now.duration_since(previous));
            forwards.sample(now.duration_since(previous));
            telemetry.sample(label, now.duration_since(previous));
            previous = now;
            telemetry.set_process_rss_kb(current_process_rss_kb());
        }
    })
}

/// Whether nothing holds `dir` right now. The boot service looks before it
/// takes a folder over.
pub(crate) fn directory_is_free(dir: &Path) -> bool {
    lock_directory(dir).is_ok()
}

/// Two different failures that need two different answers from the user:
/// another instance holds the directory, or it cannot be written.
fn lock_directory(dir: &Path) -> Result<File> {
    fs::create_dir_all(dir).context(notices::DATA_ACCESS)?;
    let path = dir.join(".proxyfilter.lock");
    let mut options = File::options();
    options.read(true).write(true);
    // The boot service takes this lock as root in a user's folder; a link there
    // must not choose where the file gets created.
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let file = match options.clone().create_new(true).open(&path) {
        Ok(file) => {
            proxyfilter_core::config::give_to_folder_owner(&file, dir);
            file
        }
        Err(_) => options
            .create(true)
            .truncate(false)
            .open(&path)
            .context(notices::DATA_ACCESS)?,
    };
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(error @ TryLockError::WouldBlock) => Err(error).context(notices::DATA_LOCK),
        Err(error @ TryLockError::Error(_)) => Err(error).context(notices::DATA_ACCESS),
    }
}

impl Drop for UnifiedCore {
    fn drop(&mut self) {
        if self.shutdown().is_err() {
            // Last-owner cleanup has no caller left to retry. Close while still locked.
            self.journal().close();
        }
        // A detached resolver may still be blocked in the OS. It owns no profile or writer.
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}
