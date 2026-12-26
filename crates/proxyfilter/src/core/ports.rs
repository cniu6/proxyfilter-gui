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
    /// One listener per address of the port.
    workers: Vec<Worker>,
}

struct Worker {
    /// The single-address view this listener was started with.
    view: ProxyPort,
    address: SocketAddr,
    engine: Arc<dyn TrafficEngine>,
    context: Arc<EngineContext>,
}

impl Worker {
    fn running(&self) -> bool {
        self.engine.status() == EngineStatus::Running
    }
}

impl Entry {
    /// Every address of the port is being listened on.
    fn running(&self) -> bool {
        self.workers.len() == 1 + self.config.more_listen.len()
            && self.workers.iter().all(Worker::running)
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
            .flat_map(|e| &e.workers)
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
        entry.config.loopback_addr()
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
    /// `keep_dead` leaves an address whose listener failed earlier as it is.
    fn port_entry(
        &self,
        config: &ProxyPort,
        base: &EngineContext,
        old: Option<&Entry>,
        keep_dead: bool,
    ) -> Result<Entry> {
        let meter = old.map(|e| Arc::clone(&e.meter)).unwrap_or_default();
        let views = if config.enabled {
            config.endpoints()?
        } else {
            Vec::new()
        };
        let mut workers = Vec::with_capacity(views.len());
        for view in views {
            let (address, _) = view.binding()?;
            let existing = old.and_then(|e| {
                e.workers
                    .iter()
                    .find(|w| w.address == address && w.running())
            });
            if keep_dead && existing.is_none() {
                continue;
            }
            workers.push(self.port_worker(view, address, base, &meter, existing)?);
        }
        Ok(Entry {
            config: config.clone(),
            meter,
            workers,
        })
    }

    fn port_worker(
        &self,
        view: ProxyPort,
        address: SocketAddr,
        base: &EngineContext,
        meter: &Arc<PortMeter>,
        existing: Option<&Worker>,
    ) -> Result<Worker> {
        let binding = Arc::new(PortBinding::staged(&view, meter.clone())?);
        let context = Arc::new(EngineContext {
            mixed_listen_addr: address.to_string(),
            port: Some(binding),
            ..base.clone()
        });
        let engine = if let Some(existing) = existing {
            ensure!(
                existing.view.allowed_clients == view.allowed_clients
                    && existing.view.listen_nic_id == view.listen_nic_id,
                Issue::PortStopFirst
            );
            if existing.view != view {
                context
                    .port
                    .as_ref()
                    .context(notices::RESERVE)?
                    .validate_interface()
                    .map_err(|e| notices::classify(e, notices::RESERVE))?;
            }
            Arc::clone(&existing.engine)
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
        Ok(Worker {
            view,
            address,
            engine,
            context,
        })
    }

    pub(super) fn plan_ports(&self, cfg: &AppConfig, ctx: &EngineContext) -> Result<Plan> {
        let previous = self.ports.0.load_full();
        let mut next = Table::new();
        for port in &cfg.proxy_ports {
            let old = previous.get(&port.id);
            // A failed startup must not block edits to healthy ports or the rest of the app.
            let keep_dead = old.is_some_and(|e| !e.running() && e.config == *port);
            let entry = self.port_entry(port, ctx, old, keep_dead)?;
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
                .port_entry(&config, &ctx, None, false)
                .unwrap_or_else(|error| {
                    notices::record(&self.journal, &error);
                    Entry {
                        config: config.clone(),
                        meter: Arc::default(),
                        workers: Vec::new(),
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
    /// Listeners that carry over, as their (old, new) pairs.
    fn reused(&self) -> impl Iterator<Item = (&Worker, &Worker)> {
        self.next.iter().flat_map(|(id, next)| {
            let old = self.previous.get(id);
            next.workers.iter().filter_map(move |worker| {
                let old = old?
                    .workers
                    .iter()
                    .find(|o| Arc::ptr_eq(&o.engine, &worker.engine))?;
                Some((old, worker))
            })
        })
    }

    /// All changes to an existing listener use the same immutable snapshot as the engine.
    pub(super) fn replace(&self) -> Result<()> {
        for (_, next) in self.reused() {
            next.context
                .port
                .as_ref()
                .context(notices::ACTIVATE)?
                .activate();
            next.engine
                .replace_context(next.context.clone())
                .context(notices::ACTIVATE)?;
        }
        Ok(())
    }

    pub(super) fn rollback(&self) -> Result<()> {
        let mut result = Ok(());
        for candidate in self.next.values().flat_map(|e| &e.workers) {
            let is_reused = self
                .reused()
                .any(|(_, next)| Arc::ptr_eq(&next.engine, &candidate.engine));
            if !is_reused {
                let _ = candidate.engine.stop();
            }
        }
        for (old, _) in self.reused() {
            if let Err(error) = old.engine.replace_context(old.context.clone()) {
                result = Err(error.context(notices::RESTART));
            }
        }
        result
    }

    pub(super) fn publish(self, lifecycle: &Lifecycle) {
        for old in self.previous.values().flat_map(|e| &e.workers) {
            let kept = self
                .reused()
                .any(|(o, _)| Arc::ptr_eq(&o.engine, &old.engine));
            if !kept && old.engine.stop().is_err() {
                lifecycle.journal.record(notices::STOP.code());
            }
        }
        for worker in self.next.values().flat_map(|entry| &entry.workers) {
            if let Some(port) = &worker.context.port {
                port.activate();
            }
        }
        lifecycle.ports.0.store(Arc::new(self.next));
    }
}
