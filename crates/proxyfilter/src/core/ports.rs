//! Independent Mixed listeners. Updates are staged under the lifecycle transaction,
//! while rendering and sampling read a lock-free published table.
use super::{notices, Lifecycle, UnifiedCore};
use anyhow::{ensure, Context, Result};
use arc_swap::ArcSwap;
use proxyfilter_core::{issue::Issue, telemetry::PortMeter, AppConfig, EngineMode, ProxyPort};
use proxyfilter_engine::{mixed::PortBinding, EngineContext, EngineStatus, TrafficEngine};
use std::{collections::HashMap, net::SocketAddr, sync::Arc, time::Duration};

/// Only one meter is attached to a flow, alongside the shared accounting guard.
#[derive(Default, Clone, Copy)]
#[cfg_attr(not(feature = "desktop"), allow(dead_code))]
pub(crate) struct PortStats {
    pub running: bool,
    pub active: u64,
    pub up_bytes: u64,
    pub down_bytes: u64,
    pub up_bps: u64,
    pub down_bps: u64,
}

struct Entry {
    config: ProxyPort,
    meter: Arc<PortMeter>,
    worker: Option<Worker>,
}

struct Worker {
    engine: Arc<dyn TrafficEngine>,
    context: Arc<EngineContext>,
}

impl Entry {
    fn running(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|worker| worker.engine.status() == EngineStatus::Running)
    }
}

type Table = HashMap<String, Entry>;
#[derive(Default)]
pub(super) struct Ports(ArcSwap<Table>);

impl Ports {
    /// Whether any independent listener is currently accepting connections.
    pub(super) fn any_running(&self) -> bool {
        self.0.load().values().any(|entry| entry.running())
    }

    pub(super) fn sample(&self, duration: Duration) {
        for entry in self.0.load().values() {
            entry.meter.sample(duration);
        }
    }

    pub(super) fn degraded(&self) -> bool {
        self.0
            .load()
            .values()
            .any(|entry| entry.config.enabled && !entry.running())
    }

    pub(super) fn stop(&self) -> Result<()> {
        let mut result = Ok(());
        for worker in self
            .0
            .swap(Arc::default())
            .values()
            .filter_map(|e| e.worker.as_ref())
        {
            if let Err(error) = worker.engine.stop() {
                result = Err(error.context(notices::STOP));
            }
        }
        result
    }

    pub(super) fn endpoint(&self, id: &str) -> Option<SocketAddr> {
        let table = self.0.load();
        let entry = table.get(id)?;
        if !entry.running() {
            return None;
        }
        entry
            .config
            .listen_addr
            .parse::<SocketAddr>()
            .ok()
            .filter(|addr| addr.ip().is_loopback())
    }
}

impl UnifiedCore {
    /// Number of active independent listeners, excluding the compatibility listener.
    #[cfg(feature = "desktop")]
    pub(crate) fn running_ports(&self) -> usize {
        self.lifecycle
            .ports
            .0
            .load()
            .values()
            .filter(|e| e.running())
            .count()
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn display_status(&self) -> EngineStatus {
        if self.lifecycle.ports.degraded() {
            return EngineStatus::Degraded;
        }
        match self.engine_status() {
            EngineStatus::Stopped if self.running_ports() > 0 => EngineStatus::Running,
            status => status,
        }
    }

    /// Session numbers are keyed by stable ID, independent of list order and names.
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    pub(crate) fn port_stats(&self, id: &str) -> PortStats {
        let table = self.lifecycle.ports.0.load();
        let Some(entry) = table.get(id) else {
            return PortStats::default();
        };
        let totals = entry.meter.totals();
        PortStats {
            running: entry.running(),
            active: totals.active,
            up_bytes: totals.up_bytes,
            down_bytes: totals.down_bytes,
            up_bps: totals.up_bps,
            down_bps: totals.down_bps,
        }
    }
}

/// New sockets are reserved before save. Existing workers are republished only
/// after persistence, and stopped only after a successful handoff.
pub(super) struct Plan {
    next: Table,
    previous: Arc<Table>,
}

impl Lifecycle {
    fn port_entry(
        &self,
        config: &ProxyPort,
        base: &EngineContext,
        old: Option<&Entry>,
    ) -> Result<Entry> {
        let meter = old.map(|e| Arc::clone(&e.meter)).unwrap_or_default();
        let worker = if config.enabled {
            let binding = Arc::new(PortBinding::staged(config, meter.clone())?);
            let (addr, _) = config.binding()?;
            let context = Arc::new(EngineContext {
                mixed_listen_addr: addr.to_string(),
                port: Some(binding),
                ..base.clone()
            });
            let engine = if let Some(existing) = old
                .filter(|e| e.running() && e.config.listen_addr.parse::<SocketAddr>() == Ok(addr))
            {
                ensure!(
                    existing.config.allowed_clients == config.allowed_clients
                        && existing.config.listen_nic_id == config.listen_nic_id,
                    Issue::PortStopFirst
                );
                if existing.config != *config {
                    context
                        .port
                        .as_ref()
                        .context(notices::RESERVE)?
                        .validate_interface()
                        .map_err(|e| notices::classify(e, notices::RESERVE))?;
                }
                Arc::clone(&existing.worker.as_ref().context(notices::RESERVE)?.engine)
            } else {
                let engine = self
                    .registry
                    .try_create(EngineMode::MixedInbound)
                    .context(notices::ENGINE_UNKNOWN)?;
                engine
                    .prepare(context.clone())
                    .map_err(|e| notices::classify(e, notices::RESERVE))?;
                // The worker waits behind the admission gate until every candidate is ready.
                engine.start(context.clone()).context(notices::START)?;
                ensure!(engine.status() == EngineStatus::Running, notices::START);
                engine
            };
            Some(Worker { engine, context })
        } else {
            None
        };
        Ok(Entry {
            config: config.clone(),
            meter,
            worker,
        })
    }

    pub(super) fn plan_ports(&self, cfg: &AppConfig, ctx: &EngineContext) -> Result<Plan> {
        let previous = self.ports.0.load_full();
        let mut next = Table::new();
        for port in &cfg.proxy_ports {
            let old = previous.get(&port.id);
            // A failed startup must not block edits to healthy ports or the rest of the app.
            let entry = if old.is_some_and(|e| !e.running() && e.config == *port) {
                Entry {
                    config: port.clone(),
                    meter: old.unwrap().meter.clone(),
                    worker: None,
                }
            } else {
                self.port_entry(port, ctx, old)?
            };
            next.insert(port.id.clone(), entry);
        }
        Ok(Plan { previous, next })
    }

    pub(super) fn boot_ports(&self) {
        let mut table = Table::new();
        let ctx = self.rule_engine.0.load_full();
        let configs = self.config.read().proxy_ports.clone();
        for config in configs {
            let entry = self
                .port_entry(&config, &ctx, None)
                .unwrap_or_else(|error| {
                    notices::record(&self.journal, &error);
                    Entry {
                        config: config.clone(),
                        meter: Arc::default(),
                        worker: None,
                    }
                });
            table.insert(config.id, entry);
        }
        Plan {
            next: table,
            previous: Arc::default(),
        }
        .publish(self);
    }
}

impl Plan {
    fn reused(&self, id: &str) -> Option<(&Worker, &Worker)> {
        let old = self.previous.get(id)?.worker.as_ref()?;
        let next = self.next.get(id)?.worker.as_ref()?;
        Arc::ptr_eq(&old.engine, &next.engine).then_some((old, next))
    }

    /// All changes to an existing listener use the same immutable snapshot as the engine.
    pub(super) fn replace(&self) -> Result<()> {
        for id in self.next.keys() {
            if let Some((_, next)) = self.reused(id) {
                next.context
                    .port
                    .as_ref()
                    .context(notices::ACTIVATE)?
                    .activate();
                next.engine
                    .replace_context(next.context.clone())
                    .context(notices::ACTIVATE)?;
            }
        }
        Ok(())
    }

    pub(super) fn rollback(&self) -> Result<()> {
        let mut result = Ok(());
        for id in self.previous.keys() {
            if let Some((old, _)) = self.reused(id) {
                if let Err(error) = old.engine.replace_context(old.context.clone()) {
                    result = Err(error.context(notices::RESTART));
                }
            }
        }
        result
    }

    pub(super) fn publish(self, lifecycle: &Lifecycle) {
        for (id, old) in self.previous.iter() {
            if let Some(worker) = old.worker.as_ref().filter(|_| self.reused(id).is_none()) {
                if worker.engine.stop().is_err() {
                    lifecycle.journal.record(notices::STOP.code());
                }
            }
        }
        for worker in self.next.values().filter_map(|entry| entry.worker.as_ref()) {
            if let Some(port) = &worker.context.port {
                port.activate();
            }
        }
        lifecycle.ports.0.store(Arc::new(self.next));
    }
}
