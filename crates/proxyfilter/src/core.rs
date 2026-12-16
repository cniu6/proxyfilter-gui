//! Single-process ownership of the listener, configuration and usage journal.

pub(crate) mod cli;
mod commands;
mod exit;
#[cfg(feature = "desktop")]
mod exit_ip;
mod lifecycle;
mod notices;
mod policy;
mod preferences;
mod probes;
mod profiles;
#[cfg(test)]
mod tests;
mod usage;

use crate::{journal::Journal, problem::Problem};
use anyhow::{Context, Result};
use commands::Commands;
pub use commands::{AppCommand, CommandState};
#[cfg(feature = "desktop")]
pub(crate) use exit_ip::ExitCheck;
use parking_lot::{Mutex, RwLock, RwLockReadGuard};
use policy::LiveRules;
use preferences::LocalSettings;
use probes::Probes;
pub use profiles::SwitchReport;
use proxyfilter_core::{AppConfig, FakeIpPool, PersistenceStore, ProfileLibrary, TelemetryStore};
use proxyfilter_engine::{
    current_platform, current_process_rss_kb, EngineDescriptor, EngineRegistry, EngineStatus,
    LoopGuard, PlatformHooks, SystemProxyManager, TrafficEngine,
};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::runtime::Runtime;
use usage::Usage;

const MAX_BLOCKING_THREADS: usize = 16;

/// Read-only committed profile. Submit changes through `UnifiedCore::try_submit`.
#[derive(Clone)]
pub struct ConfigView(Arc<RwLock<AppConfig>>);

impl ConfigView {
    /// Drop the guard before applying a modified clone or starting a probe.
    pub fn read(&self) -> RwLockReadGuard<'_, AppConfig> {
        self.0.read()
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
    persistence: Arc<PersistenceStore>,
    session: Arc<Mutex<Option<Session>>>,
    engine_error: RwLock<Option<Problem>>,
    journal: Arc<Journal>,
    profiles: Arc<ProfileLibrary>,
    /// Last profile write-through failure. Kept separate from `engine_error`
    /// because the committed config is already live and correct.
    profile_sync_error: RwLock<Option<Problem>>,
    probes: Arc<Probes>,
    #[cfg(feature = "desktop")]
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
    pub fake_ip_pool: Arc<FakeIpPool>,
    pub platform: Arc<dyn PlatformHooks>,
    pub system_proxy: Arc<SystemProxyManager>,
    lifecycle: Arc<Lifecycle>,
    commands: Arc<Commands>,
    recovery: Vec<Problem>,
    settings: LocalSettings,
    usage: Arc<Usage>,
    sampler: tokio::task::JoinHandle<()>,
    runtime: Option<Runtime>,
}

#[derive(Clone, Copy)]
struct BootOptions {
    process: bool,
    session_only: bool,
    respect_auto_start: bool,
}

impl UnifiedCore {
    /// Fail on corrupt storage. A valid but unavailable listener stays editable in the UI.
    pub fn boot(data_dir: PathBuf) -> Result<Arc<Self>> {
        Self::boot_with(data_dir, EngineRegistry::with_defaults())
    }

    fn boot_with(data_dir: PathBuf, registry: EngineRegistry) -> Result<Arc<Self>> {
        Self::initialize(
            data_dir,
            registry,
            BootOptions {
                process: false,
                session_only: false,
                respect_auto_start: false,
            },
        )
    }

    /// Headless/service runtime: loads persisted ledger and starts the listener immediately.
    pub(crate) fn boot_process(data_dir: PathBuf) -> Result<Arc<Self>> {
        Self::initialize(
            data_dir,
            EngineRegistry::with_defaults(),
            BootOptions {
                process: true,
                session_only: false,
                respect_auto_start: false,
            },
        )
    }

    /// Desktop runtime: uses session-only counters (zero on launch) and keeps
    /// the listener off on launch unless `auto_start_listener` is explicitly enabled.
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    pub(crate) fn boot_desktop(data_dir: PathBuf) -> Result<Arc<Self>> {
        Self::initialize(
            data_dir,
            EngineRegistry::with_defaults(),
            BootOptions {
                process: true,
                session_only: true,
                respect_auto_start: true,
            },
        )
    }

    fn initialize(
        data_dir: PathBuf,
        registry: EngineRegistry,
        opts: BootOptions,
    ) -> Result<Arc<Self>> {
        let lock = lock_directory(&data_dir).context(notices::DATA_LOCK)?;
        let persistence = Arc::new(PersistenceStore::new(&data_dir));
        let settings = LocalSettings::load(&persistence);
        let prefs = settings.value();
        let journal = Arc::new(Journal::open(&data_dir, prefs.retention_days));
        if opts.process {
            crate::i18n::activate(prefs.language);
            notices::install(&journal);
        }
        if let Some(warning) = settings.warning() {
            journal.record(warning.code());
        }
        // Keep the directory lock until startup errors have reached the writer.
        let load = || -> Result<_> {
            let (mut cfg, config_warning) = persistence
                .load_config_with_warning()
                .map_err(|e| notices::classify(e, notices::CONFIG_READ))?;
            cfg.validate()
                .map_err(|e| notices::classify(e, notices::CONFIG_INVALID))?;
            // A backup might predate a user revoking PAC. Preserve it on disk, but
            // require explicit confirmation before opening the URL on recovery.
            cfg.manual_pac_enabled &= config_warning.is_none()
                && cfg.active_engine == proxyfilter_core::EngineMode::SystemProxyPac;
            let (ledger, usage_warning) = if opts.session_only {
                (None, None)
            } else {
                let (loaded, warn) = persistence
                    .load_ledger_with_warning()
                    .context(notices::LEDGER_READ)?;
                (Some(loaded), warn)
            };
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
            let recovery: Vec<_> = config_warning
                .map(|_| notices::CONFIG_RESTORED)
                .into_iter()
                .chain(usage_warning.map(|_| notices::LEDGER_RESTORED))
                .collect();
            for warning in &recovery {
                journal.record(warning.code());
            }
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
            Ok((cfg, ledger, recovery, engine, runtime))
        };
        let (cfg, ledger, recovery, engine, runtime) = load().inspect_err(|error| {
            notices::record(&journal, error);
            journal.close();
        })?;
        let telemetry = Arc::new(TelemetryStore::new());
        if let Some(ledger) = &ledger {
            telemetry.restore_ledger(ledger);
        }
        telemetry.set_process_rss_kb(current_process_rss_kb());
        let start_now = !opts.respect_auto_start || cfg.auto_start_listener;
        let loop_guard = Arc::new(LoopGuard::new());
        let rule_engine = LiveRules::new(&cfg, Arc::clone(&telemetry), Arc::clone(&loop_guard));
        let usage = Arc::new(Usage::new(
            Arc::clone(&persistence),
            Arc::clone(&telemetry),
            Arc::clone(&journal),
            !opts.session_only,
        ));
        let sampler = usage.start(&runtime);
        let system_proxy = Arc::new(SystemProxyManager::new());
        let lifecycle = Arc::new(Lifecycle {
            config: ConfigView(Arc::new(RwLock::new(cfg))),
            revision: AtomicU64::new(1),
            rule_engine,
            active_engine: RwLock::new(engine),
            registry,
            persistence,
            session: Arc::new(Mutex::new(Some(Session {
                _lock: lock,
                want_running: start_now,
                closing: false,
            }))),
            engine_error: RwLock::new(None),
            journal,
            profiles: Arc::new(ProfileLibrary::new(&data_dir)),
            profile_sync_error: RwLock::new(None),
            probes: Arc::new(Probes::default()),
            #[cfg(feature = "desktop")]
            exit_ip: Arc::default(),
            system_proxy: Arc::clone(&system_proxy),
            #[cfg(test)]
            before_save: Mutex::new(None),
        });
        let core = Arc::new(Self {
            data_dir,
            config: lifecycle.config.clone(),
            rule_engine: lifecycle.rule_engine.clone(),
            telemetry,
            loop_guard,
            fake_ip_pool: Arc::new(FakeIpPool::new()),
            platform: current_platform(),
            system_proxy,
            lifecycle,
            commands: Arc::new(Commands::default()),
            recovery,
            settings,
            usage,
            sampler,
            runtime: Some(runtime),
        });
        if start_now {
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
}

fn lock_directory(dir: &Path) -> Result<File> {
    fs::create_dir_all(dir)?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join(".proxyfilter.lock"))?;
    file.try_lock()?;
    Ok(file)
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
