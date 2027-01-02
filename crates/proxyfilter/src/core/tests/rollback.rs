use super::*;
use proxyfilter_core::ImplementationStage;
use proxyfilter_engine::{mixed::MixedInboundEngine, EngineCapabilities, EngineContext};

// A valid engine can still fail *after* the durable save, e.g. worker creation
// failed. Use a real Mixed listener but reject the activation under test.
struct RejectActivation {
    inner: MixedInboundEngine,
    primary: SocketAddr,
}

impl TrafficEngine for RejectActivation {
    fn mode(&self) -> EngineMode {
        self.inner.mode()
    }
    fn name(&self) -> &'static str {
        self.inner.name()
    }
    fn stage(&self) -> ImplementationStage {
        self.inner.stage()
    }
    fn capabilities(&self) -> EngineCapabilities {
        self.inner.capabilities()
    }
    fn status(&self) -> EngineStatus {
        self.inner.status()
    }
    fn prepare(&self, ctx: Arc<EngineContext>) -> Result<()> {
        self.inner.prepare(ctx)
    }
    fn start(&self, ctx: Arc<EngineContext>) -> Result<()> {
        anyhow::ensure!(
            ctx.mixed_listen_addr == self.primary.to_string(),
            "activation failed"
        );
        self.inner.start(ctx)
    }
    fn stop(&self) -> Result<()> {
        self.inner.stop()
    }
    fn replace_context(&self, _: Arc<EngineContext>) -> Result<()> {
        anyhow::bail!("policy activation failed")
    }
}

#[test]
fn activation_failure_restores_disk_without_poisoning_backup_or_active_snapshot() {
    verify_rollback(|core, cfg| core.apply_config(cfg));
}

#[test]
fn async_completion_reports_activation_failure_only_after_rollback() {
    verify_rollback(|core, cfg| {
        let task = core.try_submit(AppCommand::Apply(Box::new(cfg)), core.config_revision())?;
        core.runtime().block_on(task)
    });
}

fn verify_rollback(apply: impl Fn(&UnifiedCore, AppConfig) -> Result<u64>) {
    let primary = free_addr();
    let dir = profile(primary);
    let mut registry = EngineRegistry::empty();
    registry.register(EngineMode::MixedInbound, move || {
        Arc::new(RejectActivation {
            inner: MixedInboundEngine::new(),
            primary,
        })
    });
    let core = UnifiedCore::boot_with(dir.path().to_owned(), registry).unwrap();
    let version = core.rule_engine.version();
    let revision = core.config_revision();
    let alternate = free_addr();
    let original = fs::read(dir.path().join("config.toml")).unwrap();
    for addr in [primary, alternate] {
        let mut cfg = core.config.read().clone();
        cfg.default_action = RuleAction::Direct;
        cfg.mixed_listen_addr = addr.to_string();
        let error = apply(&core, cfg).unwrap_err();
        assert_eq!(core.command_state(), CommandState::Idle);
        assert_eq!(Problem::from_error(&error).code(), "PF1018");
        assert!(error.root_cause().to_string().contains("activation failed"));
        assert!(!core.diagnostic().unwrap().contains("activation failed"));
        assert_eq!(core.config.read().default_action, RuleAction::Block);
        assert_eq!(core.rule_engine.version(), version);
        assert_eq!(core.config_revision(), revision);
        // Settings' live log shows the code and its fixed sentence, not the cause.
        let logs = core.telemetry.mem_logs();
        assert!(!logs.snapshot("PF1018", None, 10).entries.is_empty());
        assert!(logs
            .snapshot("activation failed", None, 10)
            .entries
            .is_empty());
        assert_eq!(core.engine_status(), EngineStatus::Running);
        assert!(TcpListener::bind(primary).is_err());
        assert!(TcpListener::bind(alternate).is_ok());
        assert_eq!(fs::read(dir.path().join("config.toml")).unwrap(), original);
        assert_eq!(
            fs::read(dir.path().join("config.toml.bak")).unwrap(),
            original
        );
    }
    // The backup must still recover the old profile, not the rejected candidate.
    core.shutdown().unwrap();
    fs::write(dir.path().join("config.toml"), b"{broken").unwrap();
    let recovered = UnifiedCore::boot(dir.path().to_owned()).unwrap();
    assert!(recovered.diagnostic().unwrap().contains("备份"));
    assert_eq!(recovered.config.read().default_action, RuleAction::Block);
    assert_eq!(
        recovered.config.read().mixed_listen_addr,
        primary.to_string()
    );
    assert_eq!(
        fs::read(dir.path().join("config.toml")).unwrap(),
        b"{broken"
    );
}

/// A mode whose driver is missing: it prepares, then fails to start.
struct CannotStart(EngineMode);

impl TrafficEngine for CannotStart {
    fn mode(&self) -> EngineMode {
        self.0
    }
    fn name(&self) -> &'static str {
        "cannot start"
    }
    fn stage(&self) -> ImplementationStage {
        ImplementationStage::Real
    }
    fn capabilities(&self) -> EngineCapabilities {
        MixedInboundEngine::new().capabilities()
    }
    fn status(&self) -> EngineStatus {
        EngineStatus::Stopped
    }
    fn start(&self, _: Arc<EngineContext>) -> Result<()> {
        anyhow::bail!("driver for C:\\private\\app.exe refused (code 0x80320009)")
    }
    fn stop(&self) -> Result<()> {
        Ok(())
    }
    fn replace_context(&self, _: Arc<EngineContext>) -> Result<()> {
        Ok(())
    }
}

/// A minimal primary engine used to test companion-start rollback.
struct AlwaysRunning {
    mode: EngineMode,
    running: std::sync::atomic::AtomicBool,
}

impl TrafficEngine for AlwaysRunning {
    fn mode(&self) -> EngineMode {
        self.mode
    }
    fn name(&self) -> &'static str {
        "always running"
    }
    fn stage(&self) -> ImplementationStage {
        ImplementationStage::Real
    }
    fn capabilities(&self) -> EngineCapabilities {
        MixedInboundEngine::new().capabilities()
    }
    fn status(&self) -> EngineStatus {
        if self.running.load(std::sync::atomic::Ordering::Acquire) {
            EngineStatus::Running
        } else {
            EngineStatus::Stopped
        }
    }
    fn start(&self, _: Arc<EngineContext>) -> Result<()> {
        self.running
            .store(true, std::sync::atomic::Ordering::Release);
        Ok(())
    }
    fn stop(&self) -> Result<()> {
        self.running
            .store(false, std::sync::atomic::Ordering::Release);
        Ok(())
    }
    fn replace_context(&self, _: Arc<EngineContext>) -> Result<()> {
        Ok(())
    }
}

/// Switching to a failing mode and adding a failing companion each name what
/// failed, keep the running engine, and leave only the OS code in the live log.
#[test]
fn a_mode_or_added_rules_that_cannot_start_are_named_and_undone() {
    let primary = free_addr();
    let dir = profile(primary);
    let mut registry = EngineRegistry::empty();
    registry.register(EngineMode::MixedInbound, || {
        Arc::new(MixedInboundEngine::new())
    });
    registry.register(EngineMode::Tun, || Arc::new(CannotStart(EngineMode::Tun)));
    let core = UnifiedCore::boot_with(dir.path().to_owned(), registry).unwrap();
    let original = fs::read(dir.path().join("config.toml")).unwrap();

    let error = core.switch_engine(EngineMode::Tun).unwrap_err();
    assert_eq!(Problem::from_error(&error).code(), "PF1052");
    assert!(core.diagnostic().unwrap().contains("PF1052"));
    assert_eq!(core.engine_status(), EngineStatus::Running);
    assert_eq!(core.config.read().active_engine, EngineMode::MixedInbound);
    assert!(TcpListener::bind(primary).is_err());
    assert_eq!(fs::read(dir.path().join("config.toml")).unwrap(), original);
    let logs = core.telemetry.mem_logs();
    assert!(logs.snapshot("private", None, 10).entries.is_empty());
    #[cfg(feature = "console")]
    assert!(!logs.snapshot("0x80320009", None, 10).entries.is_empty());
    drop(core);

    let dir2 = tempfile::tempdir().unwrap();
    let cfg = AppConfig {
        active_engine: EngineMode::Tun,
        mixed_listen_addr: free_addr().to_string(),
        stacked_engines: Vec::new(),
        ..Default::default()
    };
    PersistenceStore::new(dir2.path())
        .save_config(&cfg)
        .unwrap();
    let mut reg2 = EngineRegistry::empty();
    reg2.register(EngineMode::Tun, || {
        Arc::new(AlwaysRunning {
            mode: EngineMode::Tun,
            running: std::sync::atomic::AtomicBool::new(false),
        })
    });
    reg2.register(EngineMode::MixedInbound, || {
        Arc::new(CannotStart(EngineMode::MixedInbound))
    });
    let core2 = UnifiedCore::boot_with(dir2.path().to_owned(), reg2).unwrap();
    let mut stacked = core2.config.read().clone();
    stacked.set_stacked(EngineMode::MixedInbound, true);
    core2.apply_config(stacked).unwrap();
    // Companion Mixed port failure is non-fatal: Tun stays running while port failure is reported.
    assert_eq!(core2.engine_status(), EngineStatus::Running);
    assert_eq!(core2.config.read().active_engine, EngineMode::Tun);
    assert!(core2.lifecycle.companions.problem().is_some());
    assert!(core2.diagnostic().is_some());
}

/// The exit check goes through the rules like any app and says which one
/// decided, so a failure names the route instead of only "timed out".
#[cfg(feature = "console")]
#[test]
fn the_exit_check_names_the_rule_that_decided() {
    use crate::core::exit_ip::ExitCheck;
    let primary = free_addr();
    let dir = profile(primary);
    let core = UnifiedCore::boot(dir.path().to_owned()).unwrap();
    core.check_exit_ip().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let check = loop {
        match core.exit_ip() {
            Some(ExitCheck::Running) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            other => break other,
        }
    };
    let Some(ExitCheck::Failed { problem, route }) = check else {
        panic!("a blocked default must fail the check: {check:?}");
    };
    assert_eq!(problem.code(), "PF4012");
    let route = route.expect("the connection list records the check");
    assert_eq!(route.source, proxyfilter_core::RuleSource::Default);
    assert_eq!(route.action, RuleAction::Block.summary());
}

struct OrderedMockEngine {
    mode: EngineMode,
    running: std::sync::atomic::AtomicBool,
    events: Arc<Mutex<Vec<(&'static str, EngineMode)>>>,
    fail_start: bool,
    fail_prepare: bool,
}

impl TrafficEngine for OrderedMockEngine {
    fn mode(&self) -> EngineMode {
        self.mode
    }
    fn name(&self) -> &'static str {
        "ordered mock"
    }
    fn stage(&self) -> ImplementationStage {
        ImplementationStage::Real
    }
    fn capabilities(&self) -> EngineCapabilities {
        MixedInboundEngine::new().capabilities()
    }
    fn status(&self) -> EngineStatus {
        if self.running.load(std::sync::atomic::Ordering::Acquire) {
            EngineStatus::Running
        } else {
            EngineStatus::Stopped
        }
    }
    fn prepare(&self, _: Arc<EngineContext>) -> Result<()> {
        if self.fail_prepare {
            anyhow::bail!("driver not installed");
        }
        Ok(())
    }
    fn start(&self, _: Arc<EngineContext>) -> Result<()> {
        self.events.lock().push(("start", self.mode));
        if self.fail_start {
            anyhow::bail!("simulated start failure");
        }
        self.running
            .store(true, std::sync::atomic::Ordering::Release);
        Ok(())
    }
    fn stop(&self) -> Result<()> {
        self.events.lock().push(("stop", self.mode));
        self.running
            .store(false, std::sync::atomic::Ordering::Release);
        Ok(())
    }
    fn replace_context(&self, _: Arc<EngineContext>) -> Result<()> {
        Ok(())
    }
}

#[test]
fn exclusive_capture_switch_stops_old_before_starting_new_and_recovers_on_failure() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = AppConfig {
        active_engine: EngineMode::Tun,
        mixed_listen_addr: free_addr().to_string(),
        stacked_engines: Vec::new(),
        ..Default::default()
    };
    PersistenceStore::new(dir.path()).save_config(&cfg).unwrap();
    let events = Arc::new(Mutex::new(Vec::new()));
    let mut registry = EngineRegistry::empty();
    let e_tun = Arc::clone(&events);
    registry.register(EngineMode::Tun, move || {
        Arc::new(OrderedMockEngine {
            mode: EngineMode::Tun,
            running: std::sync::atomic::AtomicBool::new(false),
            events: Arc::clone(&e_tun),
            fail_start: false,
            fail_prepare: false,
        })
    });
    let e_wd = Arc::clone(&events);
    registry.register(EngineMode::WinDivert, move || {
        Arc::new(OrderedMockEngine {
            mode: EngineMode::WinDivert,
            running: std::sync::atomic::AtomicBool::new(false),
            events: Arc::clone(&e_wd),
            fail_start: false,
            fail_prepare: false,
        })
    });
    let e_ndis = Arc::clone(&events);
    registry.register(EngineMode::NdisFilter, move || {
        Arc::new(OrderedMockEngine {
            mode: EngineMode::NdisFilter,
            running: std::sync::atomic::AtomicBool::new(false),
            events: Arc::clone(&e_ndis),
            fail_start: true,
            fail_prepare: false,
        })
    });

    let core = UnifiedCore::boot_with(dir.path().to_owned(), registry).unwrap();
    events.lock().clear();
    core.switch_engine(EngineMode::WinDivert).unwrap();
    assert_eq!(
        *events.lock(),
        vec![("stop", EngineMode::Tun), ("start", EngineMode::WinDivert),]
    );
    assert_eq!(core.config.read().active_engine, EngineMode::WinDivert);
    assert_eq!(core.engine_status(), EngineStatus::Running);

    events.lock().clear();
    let err = core.switch_engine(EngineMode::NdisFilter).unwrap_err();
    assert_eq!(Problem::from_error(&err).code(), "PF1052");
    assert_eq!(
        *events.lock(),
        vec![
            ("stop", EngineMode::WinDivert),
            ("start", EngineMode::NdisFilter),
            ("stop", EngineMode::NdisFilter),
            ("start", EngineMode::WinDivert),
        ]
    );
    assert_eq!(core.config.read().active_engine, EngineMode::WinDivert);
    assert_eq!(core.engine_status(), EngineStatus::Running);
}

#[test]
fn switching_between_mixed_and_capture_preserves_order() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = AppConfig {
        active_engine: EngineMode::MixedInbound,
        mixed_listen_addr: free_addr().to_string(),
        stacked_engines: vec![EngineMode::MixedInbound],
        ..Default::default()
    };
    PersistenceStore::new(dir.path()).save_config(&cfg).unwrap();
    let events = Arc::new(Mutex::new(Vec::new()));
    let mut registry = EngineRegistry::empty();
    let e_mixed = Arc::clone(&events);
    registry.register(EngineMode::MixedInbound, move || {
        Arc::new(OrderedMockEngine {
            mode: EngineMode::MixedInbound,
            running: std::sync::atomic::AtomicBool::new(false),
            events: Arc::clone(&e_mixed),
            fail_start: false,
            fail_prepare: false,
        })
    });
    let e_tun = Arc::clone(&events);
    registry.register(EngineMode::Tun, move || {
        Arc::new(OrderedMockEngine {
            mode: EngineMode::Tun,
            running: std::sync::atomic::AtomicBool::new(false),
            events: Arc::clone(&e_tun),
            fail_start: false,
            fail_prepare: false,
        })
    });

    let core = UnifiedCore::boot_with(dir.path().to_owned(), registry).unwrap();
    events.lock().clear();
    core.switch_engine(EngineMode::Tun).unwrap();
    assert_eq!(
        *events.lock(),
        vec![
            ("start", EngineMode::Tun),
            ("stop", EngineMode::MixedInbound),
            ("start", EngineMode::MixedInbound),
        ]
    );
    assert_eq!(core.config.read().active_engine, EngineMode::Tun);
    assert_eq!(core.engine_status(), EngineStatus::Running);

    events.lock().clear();
    core.switch_engine(EngineMode::MixedInbound).unwrap();
    assert_eq!(
        *events.lock(),
        vec![
            ("stop", EngineMode::MixedInbound),
            ("stop", EngineMode::Tun),
            ("start", EngineMode::MixedInbound),
        ]
    );
    assert_eq!(core.config.read().active_engine, EngineMode::MixedInbound);
    assert_eq!(core.engine_status(), EngineStatus::Running);
}

/// An engine that is not ready, such as one whose driver is missing, must not
/// be reported as a listener port that could not be reserved.
#[test]
fn an_engine_that_is_not_ready_is_not_reported_as_a_port_problem() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = AppConfig {
        active_engine: EngineMode::MixedInbound,
        mixed_listen_addr: free_addr().to_string(),
        stacked_engines: Vec::new(),
        ..Default::default()
    };
    PersistenceStore::new(dir.path()).save_config(&cfg).unwrap();
    let mut registry = EngineRegistry::empty();
    for (mode, fail_prepare) in [
        (EngineMode::MixedInbound, false),
        (EngineMode::NdisFilter, true),
    ] {
        registry.register(mode, move || {
            Arc::new(OrderedMockEngine {
                mode,
                running: std::sync::atomic::AtomicBool::new(false),
                events: Arc::default(),
                fail_start: false,
                fail_prepare,
            })
        });
    }
    let core = UnifiedCore::boot_with(dir.path().to_owned(), registry).unwrap();
    let error = core.switch_engine(EngineMode::NdisFilter).unwrap_err();
    assert_eq!(Problem::from_error(&error).code(), "PF1052");
    assert_eq!(core.config.read().active_engine, EngineMode::MixedInbound);
    core.shutdown().unwrap();
}
