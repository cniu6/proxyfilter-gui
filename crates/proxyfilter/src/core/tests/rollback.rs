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
