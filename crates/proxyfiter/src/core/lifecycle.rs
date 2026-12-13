//! Serialize transitions and stage complete rule, DNS and protection snapshots together.

use super::{CommandState, Lifecycle, Session, UnifiedCore};
use anyhow::{ensure, Context, Result};
use proxyfiter_core::{AppConfig, EngineMode, ImplementationStage};
use proxyfiter_engine::{EngineContext, EngineStatus, TrafficEngine};
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;

pub(super) const CLOSED: &str = "应用已关闭";

impl UnifiedCore {
    /// Apply a whole profile. A deliberate stop survives edits. Failed initial binds can
    /// be repaired in the UI by applying an available port, without restarting the app.
    pub fn apply_config(&self, cfg: AppConfig) -> Result<u64> {
        self.sync(CommandState::Applying, |state, session| {
            state.commit(session, cfg)
        })
    }

    /// An explicit manual PAC selection grants consent. Leaving that mode revokes it.
    pub fn switch_engine(&self, mode: EngineMode) -> Result<()> {
        self.sync(CommandState::Switching, |state, session| {
            state.switch(session, mode)
        })
    }

    /// Idempotently activate the selected real engine and verify its synchronous result.
    pub fn start_engine(&self) -> Result<()> {
        self.sync(CommandState::Starting, Lifecycle::start_engine)
    }

    /// Stop accepting and drain the listener without changing the saved selection.
    pub fn stop_engine(&self) -> Result<()> {
        self.sync(CommandState::Stopping, Lifecycle::stop_engine)
    }

    pub(super) fn sync<T>(
        &self,
        state: CommandState,
        operation: impl FnOnce(&Lifecycle, &mut Session) -> Result<T>,
    ) -> Result<T> {
        let _permit = self.commands.begin(state)?;
        let _entered = self.runtime().enter();
        self.lifecycle.run(operation)
    }

    /// Drain accepted commands before stopping relays and flushing the final counters.
    /// A failed flush keeps admission closed and retains directory ownership for a retry.
    pub fn shutdown(&self) -> Result<()> {
        // A queued command still needs the session lock to run to completion.
        self.commands.close();
        let state = &self.lifecycle;
        let mut session = state.session.lock();
        let Some(current) = session.as_mut() else {
            return Ok(());
        };
        let _entered = self.runtime().enter();
        stop(&**state.active_engine.read())?;
        current.closing = true;
        current.want_running = false;
        state.probes.cancel_all();
        self.sampler.abort();
        self.usage.flush(true)?;
        session.take();
        Ok(())
    }
}

impl Lifecycle {
    pub(super) fn run<T>(
        &self,
        operation: impl FnOnce(&Self, &mut Session) -> Result<T>,
    ) -> Result<T> {
        let mut session = self.session.lock();
        let active = session.as_mut().filter(|s| !s.closing).context(CLOSED)?;
        operation(self, active)
    }

    pub(super) fn switch(&self, session: &Session, mode: EngineMode) -> Result<()> {
        let mut cfg = self.config.read().clone();
        cfg.active_engine = mode;
        cfg.manual_pac_enabled = mode == EngineMode::SystemProxyPac;
        self.commit(session, cfg)?;
        Ok(())
    }

    pub(super) fn commit(&self, session: &Session, mut cfg: AppConfig) -> Result<u64> {
        cfg.validate()?;
        cfg.manual_pac_enabled &= cfg.active_engine == EngineMode::SystemProxyPac;
        let old = self.config.read().clone();
        let active = Arc::clone(&self.active_engine.read());
        let running = active.status() == EngineStatus::Running;
        // Validate the destination factory even when two modes share a socket. Only
        // the registered implementation can opt into an in-place mode transition.
        let target = self.registry.try_create(cfg.active_engine)?;
        check_engine(&*target, &cfg)?;
        let in_place = running
            && active.can_switch_in_place(cfg.active_engine)
            && listener(&old)? == listener(&cfg)?;
        let next = if in_place {
            Arc::clone(&active)
        } else {
            target
        };
        let unchanged = super::Probes::restore_observations(&old, &mut cfg);
        let candidate = self.rule_engine.candidate(&cfg);
        let reserve = !in_place && session.want_running;
        if reserve {
            if let Err(error) = next.prepare(Arc::clone(&candidate)) {
                return Err(cleanup(&*next, error).context("无法预留监听端口，已保留旧配置"));
            }
        }
        // A prepared listener owns the port, but accepts no traffic before the durable write.
        #[cfg(test)]
        if let Some(hook) = self.before_save.lock().as_mut() {
            hook();
        }
        if let Err(error) = self.persistence.save_config(&cfg) {
            let error = if reserve {
                cleanup(&*next, error)
            } else {
                error
            };
            return Err(error.context("配置保存失败，旧设置仍然生效"));
        }
        let activation = if in_place {
            active.replace_mode_context(cfg.active_engine, Arc::clone(&candidate))
        } else if reserve {
            start(&*next, Arc::clone(&candidate)).and_then(|()| {
                if active.status() != EngineStatus::Stopped {
                    stop(&*active)?;
                }
                Ok(())
            })
        } else {
            Ok(())
        };
        if let Err(error) = activation {
            let mut error = if reserve {
                cleanup(&*next, error)
            } else {
                error
            };
            if running && active.status() != EngineStatus::Running {
                if let Err(restart) = start(&*active, self.rule_engine.0.load_full()) {
                    error = error.context(format!("旧监听恢复失败，需重新启动：{restart:#}"));
                }
            }
            // Never rotate a rejected candidate into the known-good recovery slot.
            if let Err(rollback) = self.persistence.rollback_config(&old) {
                error = error.context(format!("磁盘回滚失败，请检查备份：{rollback:#}"));
            }
            *self.engine_error.write() = Some(format!("配置激活失败：{error:#}"));
            return Err(error);
        }
        let version = candidate.rules.version();
        // Snapshot the write-through payload before `cfg` moves into the guard.
        // The profile file mirrors the committed routing, so it is built from
        // the same `cfg` that is about to be published.
        let write_through = cfg
            .active_profile
            .clone()
            .map(|id| (id.clone(), cfg.routing_profile(&id)));
        let mut committed = self.config.0.write();
        self.probes.retain(&unchanged);
        self.rule_engine.0.store(candidate);
        *self.active_engine.write() = next;
        *committed = cfg;
        *self.engine_error.write() = None;
        // Readers pair this revision with the profile under the same write guard.
        self.revision.fetch_add(1, Ordering::Release);
        drop(committed);
        // Mirror the committed routing into the active profile file only after
        // the config lock is released. A sync failure must not rewrite a
        // commit that already succeeded; it surfaces via `diagnostic` instead.
        match &write_through {
            Some((id, routing)) => {
                if let Err(error) = self.profiles.sync(id, routing) {
                    *self.profile_sync_error.write() = Some(format!("档案写透失败：{error:#}"));
                } else {
                    *self.profile_sync_error.write() = None;
                }
            }
            None => *self.profile_sync_error.write() = None,
        }
        Ok(version)
    }

    pub(super) fn start_engine(&self, session: &mut Session) -> Result<()> {
        session.want_running = true;
        let engine = self.active_engine.read();
        let result = (|| {
            check_engine(&**engine, &self.config.read())?;
            if engine.status() == EngineStatus::Running {
                return Ok(());
            }
            if engine.status() != EngineStatus::Stopped {
                stop(&**engine)?;
            }
            let ctx = self.rule_engine.0.load_full();
            engine
                .prepare(Arc::clone(&ctx))
                .and_then(|()| start(&**engine, ctx))
                .map_err(|error| cleanup(&**engine, error))
                .context("启动监听失败")
        })();
        *self.engine_error.write() = result.as_ref().err().map(|e| format!("{e:#}"));
        result
    }

    pub(super) fn stop_engine(&self, session: &mut Session) -> Result<()> {
        stop(&**self.active_engine.read())?;
        session.want_running = false;
        *self.engine_error.write() = None;
        Ok(())
    }
}

fn check_engine(engine: &dyn TrafficEngine, cfg: &AppConfig) -> Result<()> {
    ensure!(engine.mode() == cfg.active_engine, "引擎注册信息不匹配");
    if cfg.active_engine == EngineMode::SystemProxyPac {
        ensure!(cfg.manual_pac_enabled,
            "未确认手动 PAC，不会启动。请在界面选择启用手动 PAC，或在配置中明确设置 manual_pac_enabled = true。");
        // Use the same address validation as the PAC responder and clipboard action.
        proxyfiter_core::pac::local_pac(&cfg.mixed_listen_addr)?;
    }
    ensure!(
        engine.stage() == ImplementationStage::Real,
        "此引擎尚未实装，不能启用"
    );
    Ok(())
}

fn start(engine: &dyn TrafficEngine, ctx: Arc<EngineContext>) -> Result<()> {
    engine.start(ctx)?;
    ensure!(
        engine.status() == EngineStatus::Running,
        "引擎未进入运行状态"
    );
    Ok(())
}

fn stop(engine: &dyn TrafficEngine) -> Result<()> {
    if engine.status() != EngineStatus::Stopped {
        engine.stop()?;
        ensure!(engine.status() == EngineStatus::Stopped, "引擎未完全停止");
    }
    Ok(())
}

fn cleanup(engine: &dyn TrafficEngine, error: anyhow::Error) -> anyhow::Error {
    // Even a stopped engine may own a prepared, inactive socket.
    match engine.stop() {
        Ok(()) => error,
        Err(e) => error.context(format!("释放候选监听失败：{e:#}")),
    }
}

pub(super) fn listener(cfg: &AppConfig) -> Result<SocketAddr> {
    Ok(cfg
        .mixed_listen_addr
        .replacen("localhost:", "127.0.0.1:", 1)
        .parse()?)
}
