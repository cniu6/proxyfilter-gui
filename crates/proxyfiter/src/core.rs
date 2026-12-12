pub(crate) mod cli;
mod exit;

use arc_swap::ArcSwap;
use proxyfiter_core::{
    AdvancedProtectionConfig, AppConfig, DnsAndLeakConfig, EngineMode, FakeIpPool,
    PersistenceStore, RuleEngine, TelemetryStore, UsageLedger,
};
use proxyfiter_engine::{
    EngineContext, EngineDescriptor, EngineRegistry, LoopGuard, PlatformHooks, TrafficEngine,
    current_platform, current_process_rss_kb,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Unified single-process core shared by GPUI frontend and optional `--headless` mode.
pub struct UnifiedCore {
    pub data_dir: PathBuf,
    pub config: parking_lot::RwLock<AppConfig>,
    pub persistence: PersistenceStore,
    pub rule_engine: Arc<RuleEngine>,
    pub telemetry: Arc<TelemetryStore>,
    pub loop_guard: Arc<LoopGuard>,
    pub fake_ip_pool: Arc<FakeIpPool>,
    pub dns_cfg: Arc<ArcSwap<DnsAndLeakConfig>>,
    pub protection: Arc<ArcSwap<AdvancedProtectionConfig>>,
    pub registry: EngineRegistry,
    pub platform: Arc<dyn PlatformHooks>,
    pub active_engine: parking_lot::RwLock<Arc<dyn TrafficEngine>>,
    /// Defaults to `false` (honest real-traffic mode; demo curves can be toggled on demand).
    pub demo_traffic_enabled: AtomicBool,
    runtime: tokio::runtime::Runtime,
}

impl UnifiedCore {
    pub fn boot(data_dir: PathBuf) -> anyhow::Result<Arc<Self>> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("proxyfiter-net")
            .enable_all()
            .build()?;

        let persistence = PersistenceStore::new(&data_dir);
        let config = persistence.load_or_default().unwrap_or_default();
        let rule_engine = Arc::new(RuleEngine::new(
            config.rules.clone(),
            config.proxies.clone(),
            config.default_action.clone(),
        ));
        let telemetry = Arc::new(TelemetryStore::new());
        telemetry.set_process_rss_kb(current_process_rss_kb());

        let loop_guard = Arc::new(LoopGuard::new());
        let fake_ip_pool = Arc::new(FakeIpPool::new());
        let dns_cfg = Arc::new(ArcSwap::from_pointee(config.dns_and_leak.clone()));
        let protection = Arc::new(ArcSwap::from_pointee(config.advanced_protection.clone()));

        let registry = EngineRegistry::with_defaults();
        let platform = current_platform();
        let engine = registry.create(config.active_engine);

        let ctx = Arc::new(EngineContext {
            rules: Arc::clone(&rule_engine),
            telemetry: Arc::clone(&telemetry),
            loop_guard: Arc::clone(&loop_guard),
            dns_cfg: Arc::clone(&dns_cfg),
            protection: Arc::clone(&protection),
            mixed_listen_addr: config.mixed_listen_addr.clone(),
            tun_name: config.tun_name.clone(),
            tun_mtu: config.tun_mtu,
        });
        let _guard = runtime.enter();
        if let Err(err) = engine.start(ctx) {
            tracing::warn!(%err, "Initial engine start returned warning");
        }

        let core = Arc::new(Self {
            data_dir,
            config: parking_lot::RwLock::new(config),
            persistence,
            rule_engine,
            telemetry,
            loop_guard,
            fake_ip_pool,
            dns_cfg,
            protection,
            registry,
            platform,
            active_engine: parking_lot::RwLock::new(engine),
            demo_traffic_enabled: AtomicBool::new(false),
            runtime,
        });

        let bg = Arc::clone(&core);
        core.runtime.spawn(async move {
            let mut sec: u64 = 0;
            let mut interval = tokio::time::interval(Duration::from_secs(1));
            loop {
                interval.tick().await;
                sec += 1;
                bg.telemetry.set_process_rss_kb(current_process_rss_kb());

                let (live_up_kbps, live_down_kbps) = bg.telemetry.drain_live_window_kbps();
                if bg.demo_traffic_enabled.load(Ordering::Relaxed) {
                    let phase = (sec as f64) * 0.38;
                    let down = (1820.0 + phase.sin() * 540.0 + (phase * 0.45).cos() * 210.0)
                        .max(260.0)
                        + live_down_kbps;
                    let up = (410.0 + phase.cos() * 140.0).max(70.0) + live_up_kbps;
                    bg.telemetry.push_throughput_tick(
                        format!("{:02}s", sec % 60),
                        up,
                        down,
                        down * 0.31,
                        down * 0.69,
                    );
                } else {
                    bg.telemetry.push_throughput_tick(
                        format!("{:02}s", sec % 60),
                        live_up_kbps,
                        live_down_kbps,
                        live_down_kbps * 0.3,
                        live_down_kbps * 0.7,
                    );
                }

                if sec % 30 == 0 {
                    bg.flush_ledger();
                }
            }
        });

        Ok(core)
    }

    pub fn engine_descriptors(&self) -> Vec<EngineDescriptor> {
        self.registry.descriptors()
    }

    pub fn switch_engine(&self, mode: EngineMode) -> anyhow::Result<()> {
        let _guard = self.runtime.enter();
        let mut cfg = self.config.write();
        let _ = self.active_engine.read().stop();
        let next = self.registry.create(mode);
        let ctx = Arc::new(EngineContext {
            rules: Arc::clone(&self.rule_engine),
            telemetry: Arc::clone(&self.telemetry),
            loop_guard: Arc::clone(&self.loop_guard),
            dns_cfg: Arc::clone(&self.dns_cfg),
            protection: Arc::clone(&self.protection),
            mixed_listen_addr: cfg.mixed_listen_addr.clone(),
            tun_name: cfg.tun_name.clone(),
            tun_mtu: cfg.tun_mtu,
        });
        next.start(ctx)?;
        *self.active_engine.write() = next;
        cfg.active_engine = mode;
        let _ = self.persistence.save_config(&cfg);
        Ok(())
    }

    pub fn hot_reload_all(&self) -> u64 {
        let cfg = self.config.read();
        self.dns_cfg.store(Arc::new(cfg.dns_and_leak.clone()));
        self.protection
            .store(Arc::new(cfg.advanced_protection.clone()));
        let ver = self.rule_engine.hot_reload(
            cfg.rules.clone(),
            cfg.proxies.clone(),
            cfg.default_action.clone(),
        );
        let _ = self.active_engine.read().on_rules_reloaded(ver);
        let _ = self.persistence.save_config(&cfg);
        ver
    }

    pub fn flush_ledger(&self) {
        let snap = self.telemetry.snapshot(16);
        let mut ledger = UsageLedger::default();
        for app in snap.app_summaries {
            ledger
                .per_app_up_bytes
                .insert(app.process_name.clone(), app.up_bytes);
            ledger
                .per_app_down_bytes
                .insert(app.process_name, app.down_bytes);
        }
        let _ = self.persistence.save_ledger(&ledger);
    }
}
