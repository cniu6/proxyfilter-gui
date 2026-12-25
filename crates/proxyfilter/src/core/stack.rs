//! Engines that run next to the primary one: the local Mixed port and the
//! Windows firewall rules (see `AppConfig::companions`). They live and stop
//! with the primary engine.

use super::{lifecycle::listener, notices, Lifecycle, UnifiedCore};
use anyhow::{ensure, Context, Result};
use parking_lot::Mutex;
use proxyfilter_core::{AppConfig, EngineMode};
use proxyfilter_engine::{EngineContext, EngineStatus, TrafficEngine};
use std::net::SocketAddr;
use std::sync::Arc;

struct Companion {
    mode: EngineMode,
    /// Listener address it was started with; only the Mixed port has one.
    address: String,
    engine: Arc<dyn TrafficEngine>,
}

/// What is running beside the primary engine, and what failed to.
#[derive(Default)]
pub(super) struct Companions {
    running: Mutex<Vec<Companion>>,
    /// The Mixed port is optional: its failure is shown, not fatal.
    port_failed: std::sync::atomic::AtomicBool,
}

impl Companions {
    pub(super) fn problem(&self) -> Option<crate::problem::Problem> {
        self.port_failed
            .load(std::sync::atomic::Ordering::Acquire)
            .then_some(notices::STACK_PORT)
    }

    /// Where the stacked Mixed port really listens.
    fn listen_address(&self) -> Option<SocketAddr> {
        self.running
            .lock()
            .iter()
            .find(|c| c.mode == EngineMode::MixedInbound)
            .and_then(|c| c.engine.listen_address())
    }

    fn is_running(&self, mode: EngineMode) -> bool {
        self.running
            .lock()
            .iter()
            .any(|c| c.mode == mode && c.engine.status() == EngineStatus::Running)
    }

    /// Stop one companion, or all of them.
    pub(super) fn stop(&self, only: Option<EngineMode>) -> Result<()> {
        let mut result = Ok(());
        let mut running = self.running.lock();
        running.retain(|companion| {
            if only.is_some_and(|mode| mode != companion.mode) {
                return true;
            }
            if let Err(error) = companion.engine.stop() {
                result = Err(error.context(notices::STOP));
            }
            false
        });
        if only.is_none_or(|mode| mode == EngineMode::MixedInbound) {
            self.port_failed
                .store(false, std::sync::atomic::Ordering::Release);
        }
        result
    }
}

fn companion_context(base: &EngineContext) -> Arc<EngineContext> {
    let mut ctx = base.clone();
    ctx.stack.companion = true;
    Arc::new(ctx)
}

impl Lifecycle {
    /// Make what runs beside the primary engine match `cfg`. With `running`
    /// false nothing should. Only the firewall rules make this fail: they
    /// block traffic, so carrying on without them would let it out.
    pub(super) fn sync_companions(
        &self,
        cfg: &AppConfig,
        base: &EngineContext,
        running: bool,
    ) -> Result<()> {
        let wanted = if running {
            cfg.companions()
        } else {
            Vec::new()
        };
        for mode in EngineMode::STACKABLE {
            if !wanted.contains(&mode) {
                self.companions.stop(Some(mode))?;
            }
        }
        for mode in wanted {
            let address = match mode {
                EngineMode::MixedInbound => cfg.mixed_listen_addr.clone(),
                _ => String::new(),
            };
            let result = self.sync_one(mode, address, base);
            if mode == EngineMode::MixedInbound {
                self.companions
                    .port_failed
                    .store(result.is_err(), std::sync::atomic::Ordering::Release);
                if let Err(error) = result {
                    notices::record(&self.journal, &error.context(notices::STACK_PORT));
                }
            } else {
                result.context(notices::STACK_GUARD)?;
            }
        }
        Ok(())
    }

    fn sync_one(&self, mode: EngineMode, address: String, base: &EngineContext) -> Result<()> {
        let ctx = companion_context(base);
        let kept = self
            .companions
            .running
            .lock()
            .iter()
            .find(|c| {
                c.mode == mode && c.address == address && c.engine.status() == EngineStatus::Running
            })
            .map(|c| Arc::clone(&c.engine));
        if let Some(engine) = kept {
            return engine.replace_context(ctx);
        }
        self.companions.stop(Some(mode))?;
        let engine = self
            .registry
            .try_create(mode)
            .context(notices::ENGINE_UNKNOWN)?;
        ensure!(engine.stage().runnable(), notices::UNSUPPORTED);
        let started = engine
            .prepare(ctx.clone())
            .and_then(|()| engine.start(ctx))
            .and_then(|()| {
                ensure!(engine.status() == EngineStatus::Running, notices::START);
                Ok(())
            });
        if let Err(error) = started {
            let _ = engine.stop();
            return Err(error);
        }
        self.companions.running.lock().push(Companion {
            mode,
            address,
            engine,
        });
        Ok(())
    }

    /// What the main listener bound, while something of ours runs it.
    fn bound_main(&self, mode: EngineMode) -> Option<SocketAddr> {
        match mode {
            EngineMode::MixedInbound => self.active_engine.read().listen_address(),
            _ => self.companions.listen_address(),
        }
    }

    /// Where the main listener takes clients: what it bound while running,
    /// which is a fallback if the configured port was busy, else that one.
    pub(super) fn main_socket(&self, cfg: &AppConfig) -> Result<SocketAddr> {
        match self.bound_main(cfg.active_engine) {
            Some(address) => Ok(address),
            None => listener(cfg),
        }
    }

    /// Whether something of ours accepts clients on the main Mixed address.
    pub(super) fn main_listener_running(&self, mode: EngineMode) -> bool {
        match mode {
            EngineMode::MixedInbound => self.active_engine.read().status() == EngineStatus::Running,
            _ => self.companions.is_running(EngineMode::MixedInbound),
        }
    }
}

impl UnifiedCore {
    /// The main Mixed listener accepts clients, as primary engine or beside it.
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    pub(crate) fn main_listener_running(&self) -> bool {
        let mode = self.config.read().active_engine;
        self.lifecycle.main_listener_running(mode)
    }

    /// The main listener's address to show and hand to clients.
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    pub(crate) fn main_address(&self, cfg: &AppConfig) -> String {
        self.lifecycle
            .bound_main(cfg.active_engine)
            .map_or_else(|| cfg.mixed_listen_addr.clone(), |a| a.to_string())
    }
}
