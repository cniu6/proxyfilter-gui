//! Serialize transitions and stage complete rule, DNS and protection snapshots together.

use super::{notices, CommandState, Lifecycle, Session, UnifiedCore};
use crate::problem::Problem;
use anyhow::{ensure, Context, Result};
use proxyfilter_core::{issue::Issue, AppConfig, EngineMode};
use proxyfilter_engine::driver_policy::{DriverOpenError, DriverRefused};
use proxyfilter_engine::{EngineContext, EngineStatus, TrafficEngine};
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;

impl UnifiedCore {
    /// Apply a whole profile. A deliberate stop survives edits. Failed initial binds can
    /// be repaired in the UI by applying an available port, without restarting the app.
    pub fn apply_config(&self, cfg: AppConfig) -> Result<u64> {
        self.sync(CommandState::Applying, |state, session| {
            state.commit(session, cfg)
        })
    }

    /// Switch the active traffic interception / routing engine mode.
    pub fn switch_engine(&self, mode: EngineMode) -> Result<()> {
        self.sync(CommandState::Switching, |state, session| {
            state.switch(session, mode)
        })
    }

    /// Idempotently activate the selected real engine and verify its synchronous result.
    pub fn start_engine(&self) -> Result<()> {
        self.sync(CommandState::Starting, Lifecycle::start_engine)
    }

    /// Stops the active engine; both desktop entry points submit AppCommand::Stop.
    pub fn stop_engine(&self) -> Result<()> {
        self.sync(CommandState::Stopping, Lifecycle::stop_engine)
    }

    pub fn restart_engine(&self) -> Result<()> {
        self.sync(CommandState::Applying, |state, session| {
            state.stop_engine(session)?;
            state.start_engine(session)
        })
    }

    /// Attach the OS proxy only to an explicitly chosen, currently live loopback listener.
    #[cfg(feature = "console")]
    pub(crate) fn select_system_proxy(
        &self,
        id: Option<String>,
        enabled: bool,
        expected: u64,
    ) -> Result<()> {
        self.sync(CommandState::Applying, |state, _| {
            ensure!(self.config_revision() == expected, notices::STALE);
            if !enabled {
                state.system_proxy.restore()?;
                *state.system_port.write() = None;
                return Ok(());
            }
            ensure!(
                !crate::service::system_proxy_is_elsewhere(),
                Problem::new(crate::i18n::engines::sys_proxy_not_from_service, "PF4016")
            );
            // Applications send HTTP to a system proxy.
            ensure!(
                state
                    .config
                    .read()
                    .listener_protocol(id.as_deref())
                    .accepts_http(),
                Problem::new(crate::i18n::engines::needs_http, "PF4015")
            );
            let address = if let Some(ref id) = id {
                state.ports.endpoint(id)
            } else {
                let cfg = state.config.read();
                state
                    .main_listener_running(cfg.active_engine)
                    .then(|| state.main_socket(&cfg).ok())
                    .flatten()
            }
            .context(Problem::new(
                crate::i18n::engines::sys_proxy_need_running,
                "PF4008",
            ))?;
            state
                .system_proxy
                .apply(proxy_target(address.to_string()))?;
            *state.system_port.write() = id;
            Ok(())
        })
    }

    #[cfg(feature = "console")]
    pub(crate) fn system_port_id(&self) -> Option<String> {
        self.lifecycle.system_port.read().clone()
    }

    /// Whether ProxyFilterGUI currently holds an active OS system proxy override.
    #[cfg_attr(not(feature = "console"), allow(dead_code))]
    pub fn is_os_system_proxy_applied(&self) -> bool {
        self.system_proxy.is_applied()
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
        self.web.stop();
        let state = &self.lifecycle;
        let mut session = state.session.lock();
        let Some(current) = session.as_mut() else {
            return Ok(());
        };
        let _entered = self.runtime().enter();
        state.strict.close();
        let _ = self.system_proxy.restore();
        let mut first_error = None;
        state.forwards.stop();
        if let Err(error) = state
            .ports
            .stop()
            .inspect_err(|error| notices::record(self.journal(), error))
        {
            first_error.get_or_insert(error);
        }
        #[cfg(feature = "console")]
        {
            state.ip_info.save();
            state.ip_info.cancel_all();
        }
        if let Err(error) = stop(&**state.active_engine.read())
            .inspect_err(|error| notices::record(self.journal(), error))
        {
            first_error.get_or_insert(error);
        }
        if let Err(error) = state
            .companions
            .stop(None)
            .inspect_err(|error| notices::record(self.journal(), error))
        {
            first_error.get_or_insert(error);
        }
        // VPN servers are told, not left to notice.
        proxyfilter_engine::hang_up_vpns(std::time::Duration::from_secs(2));
        current.closing = true;
        current.want_running = false;
        state.probes.cancel_all();
        state.persistence.session_key().clear();
        self.sampler.abort();
        self.journal().close();
        session.take();
        #[cfg(windows)]
        proxyfilter_engine::embedded_drivers::unload_cached_drivers();
        // Anything that failed to stop, or a system proxy still pointing here,
        // is left to the watcher.
        if let (None, false, Some(guard)) = (
            &first_error,
            self.system_proxy.is_applied(),
            &self.exit_guard,
        ) {
            guard.disarm();
        }
        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

impl Lifecycle {
    pub(super) fn run<T>(
        &self,
        operation: impl FnOnce(&Self, &mut Session) -> Result<T>,
    ) -> Result<T> {
        let mut session = self.session.lock();
        let active = session
            .as_mut()
            .filter(|s| !s.closing)
            .context(notices::CLOSING)?;
        operation(self, active).inspect_err(|error| notices::record(&self.journal, error))
    }

    pub(super) fn switch(&self, session: &Session, mode: EngineMode) -> Result<()> {
        let mut cfg = self.config.read().clone();
        cfg.active_engine = mode;
        self.commit(session, cfg)?;
        Ok(())
    }

    pub(super) fn commit(&self, session: &Session, mut cfg: AppConfig) -> Result<u64> {
        cfg.validate()
            .map_err(|e| notices::classify(e, notices::CONFIG_INVALID))?;
        let old = self.config.read().clone();
        let active = Arc::clone(&self.active_engine.read());
        let running = active.status() == EngineStatus::Running;
        ensure!(
            !running
                || old.active_engine != EngineMode::Tun
                || cfg.active_engine != EngineMode::Tun
                || (old.tun_ipv6 == cfg.tun_ipv6
                    && old.tun_mtu == cfg.tun_mtu
                    && old.tun_name == cfg.tun_name),
            Issue::TunStopFirst
        );
        // Validate the destination factory even when two modes share a socket. Only
        // the registered implementation can opt into an in-place mode transition.
        let target = self
            .registry
            .try_create(cfg.active_engine)
            .context(notices::ENGINE_UNKNOWN)?;
        check_engine(&*target, &cfg)?;
        let wanted = listener(&cfg)?;
        let in_place = running
            && active.can_switch_in_place(cfg.active_engine)
            && (listener(&old)? == wanted || active.listen_address() == Some(wanted));
        let next = if in_place {
            Arc::clone(&active)
        } else {
            target
        };
        let unchanged = super::Probes::restore_observations(&old, &mut cfg);
        // Picks up changed subscriptions and files another process downloaded;
        // unchanged files change nothing.
        proxyfilter_core::rulesets::install(proxyfilter_core::rulesets::RuleDataFiles::in_dir(
            self.persistence.data_dir(),
            &cfg.rule_lists,
        ));
        let candidate = self.rule_engine.candidate(&cfg);
        let ports = self.plan_ports(&cfg, &candidate)?;
        let forwards = match self.plan_forwards(&cfg, &candidate) {
            Ok(plan) => plan,
            Err(error) => {
                let _ = ports.rollback();
                return Err(error);
            }
        };
        let reserve = !in_place && session.want_running;
        // What to put back beside the old engine if this change is refused.
        let previous = self.rule_engine.0.load_full();
        let restore_companions = || {
            if self.sync_companions(&old, &previous, running).is_err() {
                notices::record(&self.journal, &notices::STACK_GUARD.into());
            }
        };
        let restore_pre_activate = || {
            restore_companions();
            self.sync_strict();
        };
        // Nothing passes strict mode while engines are being exchanged.
        if !in_place {
            self.strict.close();
        }
        // A Mixed engine takes over the address the stacked port holds.
        if cfg.active_engine == EngineMode::MixedInbound && !in_place {
            if let Err(error) = self.companions.stop(Some(EngineMode::MixedInbound)) {
                forwards.rollback(&previous);
                let _ = ports.rollback();
                restore_pre_activate();
                return Err(error);
            }
        }
        if reserve {
            if let Err(error) = next.prepare(Arc::clone(&candidate)) {
                forwards.rollback(&previous);
                let _ = ports.rollback();
                // Only the proxy port reserves a port; another engine that is
                // not ready says it could not start.
                let error = match cfg.active_engine {
                    EngineMode::MixedInbound => notices::classify(error, notices::RESERVE),
                    mode if mode == old.active_engine => say_why(error, notices::ACTIVATE),
                    _ => say_why(error, notices::MODE_START),
                };
                let error = cleanup(&*next, error);
                restore_pre_activate();
                return Err(error);
            }
        }
        // A prepared listener owns the port, but accepts no traffic before the durable write.
        #[cfg(test)]
        if let Some(hook) = self.before_save.lock().as_mut() {
            hook();
        }
        if let Err(error) = self.persistence.save_config(&cfg) {
            forwards.rollback(&previous);
            let _ = ports.rollback();
            let error = error.context(notices::SAVE);
            let error = if reserve {
                cleanup(&*next, error)
            } else {
                error
            };
            restore_pre_activate();
            return Err(error);
        }
        // Each step names its own failure: "activation failed" alone does not
        // say that a new mode or the added firewall rules are what did not start.
        let mode_changed = old.active_engine != cfg.active_engine;
        let activation = ports.replace().and_then(|()| {
            forwards.replace(&candidate);
            if in_place {
                active
                    .replace_mode_context(cfg.active_engine, Arc::clone(&candidate))
                    .context(notices::ACTIVATE)
            } else if reserve {
                let start_next = || {
                    start(&*next, Arc::clone(&candidate)).map_err(|error| {
                        say_why(
                            error,
                            if mode_changed {
                                notices::MODE_START
                            } else {
                                notices::ACTIVATE
                            },
                        )
                    })
                };
                if is_exclusive_capture(old.active_engine) {
                    // Kernel/system capture engines share routes, WFP sublayers, and
                    // driver state: stop the old one before starting the next.
                    if active.status() != EngineStatus::Stopped {
                        stop(&*active).context(notices::ACTIVATE)?;
                    }
                    start_next()
                } else {
                    start_next().and_then(|()| {
                        if active.status() != EngineStatus::Stopped {
                            stop(&*active).context(notices::ACTIVATE)?;
                        }
                        Ok(())
                    })
                }
            } else {
                Ok(())
            }
        });
        let activation = activation.and_then(|()| {
            let serving = next.status() == EngineStatus::Running;
            self.sync_companions(&cfg, &candidate, serving)
                .context(notices::STACK_CHANGE)
        });
        if let Err(mut error) = activation {
            #[cfg(feature = "console")]
            notices::change_failed(candidate.telemetry.mem_logs(), &error);
            forwards.rollback(&previous);
            if ports.rollback().is_err() {
                error = error.context(notices::RESTART);
            }
            let mut error = if reserve {
                cleanup(&*next, error)
            } else {
                error
            };
            if running
                && active.status() != EngineStatus::Running
                && start(&*active, self.rule_engine.0.load_full()).is_err()
            {
                notices::record(&self.journal, &error);
                error = error.context(notices::RESTART);
            }
            // Never rotate a rejected candidate into the known-good recovery slot.
            if self.persistence.rollback_config(&old).is_err() {
                notices::record(&self.journal, &error);
                error = error.context(notices::ROLLBACK);
            }
            restore_companions();
            self.sync_strict();
            *self.engine_error.write() = Some(Problem::from_error(&error));
            return Err(error);
        }
        candidate.loop_guard.sync_servers(&cfg.proxies);
        ports.publish(self);
        forwards.publish(self);
        #[cfg(feature = "console")]
        self.ip_info.retain(&cfg);
        let version = candidate.rules.version();
        // Snapshot the write-through payload before `cfg` moves into the guard.
        // The profile file mirrors the committed routing, so it is built from
        // the same `cfg` that is about to be published.
        let write_through = cfg
            .active_profile
            .clone()
            .map(|id| (id.clone(), cfg.routing_profile(&id)));
        let old_mode = old.active_engine;
        let old_addr = old.mixed_listen_addr.clone();
        let new_mode = cfg.active_engine;
        let new_addr = cfg.mixed_listen_addr.clone();
        let mut committed = self.config.0.write();
        self.probes.retain(&unchanged);
        proxyfilter_engine::dns::set_global(&cfg.dns_and_leak.server);
        self.rule_engine.0.store(candidate);
        *self.active_engine.write() = next;
        *committed = cfg;
        *self.engine_error.write() = None;
        self.rule_data_missing.store(
            proxyfilter_core::rulesets::any_missing(&committed.rules),
            Ordering::Relaxed,
        );
        // Readers pair this revision with the profile under the same write guard.
        self.revision.fetch_add(1, Ordering::Release);
        drop(committed);
        if self.system_proxy.is_applied() {
            let selected = self.system_port.read().clone();
            let next = if let Some(id) = selected.as_deref() {
                self.ports.endpoint(id).map(|a| a.to_string())
            } else if self.main_listener_running(new_mode) {
                let bound = self.main_socket(&self.config.read()).ok();
                Some(bound.map_or(new_addr, |a| a.to_string()))
            } else {
                None
            };
            let http = self
                .config
                .read()
                .listener_protocol(selected.as_deref())
                .accepts_http();
            let next = next.filter(|_| http);
            let prior = selected
                .as_ref()
                .and_then(|id| {
                    old.proxy_ports
                        .iter()
                        .find(|p| &p.id == id)
                        .and_then(|p| p.loopback_addr())
                        .map(|a| a.to_string())
                })
                .or_else(|| (old_mode == EngineMode::MixedInbound).then(|| old_addr.clone()));
            if next.as_deref() != prior.as_deref() || next.is_none() {
                let ok =
                    next.is_some_and(|addr| self.system_proxy.apply(proxy_target(addr)).is_ok());
                if !ok {
                    let _ = self.system_proxy.restore();
                    *self.system_port.write() = None;
                }
            }
        }
        self.sync_strict();
        // Mirror the committed routing into the active profile file only after
        // the config lock is released. A sync failure must not rewrite a
        // commit that already succeeded; it surfaces via `diagnostic` instead.
        match &write_through {
            Some((id, routing)) => {
                if self.profiles.sync(id, routing).is_err() {
                    self.journal.report(notices::PROFILE_SYNC);
                    *self.profile_sync_error.write() = Some(notices::PROFILE_SYNC);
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
            let ctx = self.rule_engine.0.load_full();
            if engine.status() != EngineStatus::Running {
                if engine.status() != EngineStatus::Stopped {
                    stop(&**engine)?;
                }
                engine
                    .prepare(Arc::clone(&ctx))
                    .and_then(|()| start(&**engine, Arc::clone(&ctx)))
                    .map_err(|error| {
                        cleanup(&**engine, say_why(error, start_problem(engine.mode())))
                    })?;
            }
            let cfg = self.config.read().clone();
            self.sync_companions(&cfg, &ctx, true).map_err(|error| {
                let _ = self.companions.stop(None);
                cleanup(&**engine, error)
            })
        })();
        *self.engine_error.write() = result.as_ref().err().map(Problem::from_error);
        drop(engine);
        self.sync_strict();
        result
    }

    pub(super) fn stop_engine(&self, session: &mut Session) -> Result<()> {
        if self.system_port.read().is_none() {
            let _ = self.system_proxy.restore();
        }
        self.strict.close();
        // The primary first: the rules stacked on it keep blocking meanwhile.
        let stopped = stop(&**self.active_engine.read()).and_then(|()| self.companions.stop(None));
        // What still runs, such as independent ports, is let through again.
        self.sync_strict();
        if let Err(error) = stopped {
            *self.engine_error.write() = Some(Problem::from_error(&error));
            return Err(error);
        }
        // VPN sign-ins end with the engine; one still in use ends with its flows.
        proxyfilter_engine::disconnect_vpns();
        session.want_running = false;
        *self.engine_error.write() = None;
        Ok(())
    }
}

fn is_exclusive_capture(mode: EngineMode) -> bool {
    mode != EngineMode::MixedInbound
}

fn check_engine(engine: &dyn TrafficEngine, cfg: &AppConfig) -> Result<()> {
    ensure!(engine.mode() == cfg.active_engine, notices::ENGINE_UNKNOWN);
    ensure!(engine.stage().runnable(), notices::UNSUPPORTED);
    Ok(())
}

/// Put `problem` over a failed start, unless the engine already says what the
/// person has to do about it.
fn say_why(error: anyhow::Error, problem: Problem) -> anyhow::Error {
    if let Some(refused) = error.downcast_ref::<DriverRefused>() {
        let code = refused.code;
        let problem = match code {
            577 => notices::DRIVER_UNSIGNED,
            _ => notices::DRIVER_BLOCKED,
        };
        error.context(problem.with_os_error(code))
    } else if let Some(open_err) = error.downcast_ref::<DriverOpenError>() {
        let code = open_err.code;
        error.context(problem.with_os_error(code))
    } else if error.downcast_ref::<Issue>() == Some(&Issue::TunRival) {
        error
    } else {
        error.context(problem)
    }
}

/// Only the proxy port depends on an address and a port; telling someone whose
/// TUN adapter failed to check a port sends them looking in the wrong place.
fn start_problem(mode: EngineMode) -> Problem {
    match mode {
        EngineMode::MixedInbound => notices::START,
        _ => notices::ENGINE_START,
    }
}

fn start(engine: &dyn TrafficEngine, ctx: Arc<EngineContext>) -> Result<()> {
    engine.start(ctx)?;
    ensure!(
        engine.status() == EngineStatus::Running,
        start_problem(engine.mode())
    );
    Ok(())
}

fn stop(engine: &dyn TrafficEngine) -> Result<()> {
    if engine.status() != EngineStatus::Stopped {
        engine.stop().context(notices::STOP)?;
        ensure!(engine.status() == EngineStatus::Stopped, notices::STOP);
    }
    Ok(())
}

fn cleanup(engine: &dyn TrafficEngine, error: anyhow::Error) -> anyhow::Error {
    // Even a stopped engine may own a prepared, inactive socket.
    match engine.stop() {
        Ok(()) => error,
        Err(_) => error.context(notices::CLEANUP),
    }
}

pub(super) fn listener(cfg: &AppConfig) -> Result<SocketAddr> {
    cfg.mixed_listen_addr
        .replacen("localhost:", "127.0.0.1:", 1)
        .parse()
        .context(notices::CONFIG_INVALID)
}

fn proxy_target(server: String) -> proxyfilter_engine::SystemProxyTarget {
    proxyfilter_engine::SystemProxyTarget::Manual {
        server,
        bypass: proxyfilter_engine::SystemProxyManager::default_bypass().to_owned(),
    }
}
