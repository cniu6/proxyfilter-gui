//! Runtime supervisor for local TCP/UDP port-forwarding entries. Follows the
//! same staged prepare/replace/rollback/publish transaction as `core::ports`.
use super::{notices, Lifecycle, UnifiedCore};
use anyhow::{ensure, Context, Result};
use arc_swap::ArcSwap;
use proxyfilter_core::{issue::Issue, telemetry::PortMeter, AppConfig, PortForward};
use proxyfilter_engine::forward::PortForwardWorker;
use proxyfilter_engine::EngineContext;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

fn canonical_listen_addr(raw: &str) -> Option<SocketAddr> {
    let addr = raw.trim().parse::<SocketAddr>().ok()?;
    Some(SocketAddr::new(addr.ip().to_canonical(), addr.port()))
}

fn same_listen_addr(a: &str, b: &str) -> bool {
    match (canonical_listen_addr(a), canonical_listen_addr(b)) {
        (Some(a), Some(b)) => a == b,
        _ => a == b,
    }
}

struct Entry {
    config: PortForward,
    meter: Arc<PortMeter>,
    worker: Option<Arc<PortForwardWorker>>,
    prev_config: Option<PortForward>,
    prev_ctx: Option<Arc<EngineContext>>,
}

impl Entry {
    fn running(&self) -> bool {
        self.worker.as_ref().is_some_and(|w| w.running())
    }
}

type Table = HashMap<String, Entry>;

#[derive(Default)]
pub(super) struct Forwards(ArcSwap<Table>);

impl Forwards {
    pub(super) fn sample(&self, duration: Duration) {
        for entry in self.0.load().values() {
            entry.meter.sample(duration);
        }
    }

    pub(super) fn stop(&self) {
        for entry in self.0.swap(Arc::default()).values() {
            if let Some(worker) = &entry.worker {
                worker.stop();
            }
        }
    }
}

pub(crate) use super::shared::PortStats as ForwardStats;

impl UnifiedCore {
    #[cfg_attr(not(feature = "console"), allow(dead_code))]
    pub(crate) fn forward_stats(&self, id: &str) -> ForwardStats {
        let table = self.lifecycle.forwards.0.load();
        let Some(entry) = table.get(id) else {
            return ForwardStats::default();
        };
        let totals = entry.meter.totals();
        ForwardStats {
            running: entry.running(),
            active: totals.active,
            active_tcp: totals.active_tcp,
            active_udp: totals.active_udp,
            total_tcp: totals.total_tcp,
            total_udp: totals.total_udp,
            rejected: totals.rejected,
            up_bytes: totals.up_bytes,
            down_bytes: totals.down_bytes,
            up_bps: totals.up_bps,
            down_bps: totals.down_bps,
        }
    }
}

pub(super) struct Plan {
    next: Table,
    previous: Arc<Table>,
}

impl Lifecycle {
    fn forward_entry(
        &self,
        config: &PortForward,
        base: &Arc<EngineContext>,
        old: Option<&Entry>,
        keep_dead: bool,
    ) -> Result<Entry> {
        let meter = old.map(|e| Arc::clone(&e.meter)).unwrap_or_default();
        if !config.enabled {
            return Ok(Entry {
                config: config.clone(),
                meter,
                worker: None,
                prev_config: None,
                prev_ctx: None,
            });
        }
        let reusable = old
            .filter(|e| {
                e.running()
                    && same_listen_addr(&e.config.listen_addr, &config.listen_addr)
                    && e.config.protocol == config.protocol
            })
            .and_then(|e| {
                e.worker
                    .as_ref()
                    .map(|w| (Arc::clone(w), e.config.clone(), e.prev_ctx.clone()))
            });
        if let Some((worker, prev_config, prev_ctx)) = reusable {
            ensure!(
                prev_config.listen_nic_id == config.listen_nic_id
                    && prev_config.allowed_clients == config.allowed_clients,
                Issue::PortStopFirst
            );
            return Ok(Entry {
                config: config.clone(),
                meter,
                worker: Some(worker),
                prev_config: Some(prev_config),
                prev_ctx,
            });
        }
        if keep_dead {
            return Ok(Entry {
                config: config.clone(),
                meter,
                worker: None,
                prev_config: None,
                prev_ctx: None,
            });
        }
        // A change of protocols on the same address keeps the sockets open.
        let running = old
            .filter(|e| e.running())
            .and_then(|e| e.worker.as_deref());
        let worker = PortForwardWorker::start_after(
            config.clone(),
            Arc::clone(base),
            Arc::clone(&meter),
            running,
        )
        .context(notices::RESERVE)?;
        Ok(Entry {
            config: config.clone(),
            meter,
            worker: Some(Arc::new(worker)),
            prev_config: None,
            prev_ctx: Some(Arc::clone(base)),
        })
    }

    pub(super) fn plan_forwards(&self, cfg: &AppConfig, ctx: &Arc<EngineContext>) -> Result<Plan> {
        let previous = self.forwards.0.load_full();
        let mut next = Table::new();
        for fwd in &cfg.port_forwards {
            let old = previous.get(&fwd.id);
            let keep_dead = old.is_some_and(|e| !e.running() && e.config == *fwd);
            let entry = self.forward_entry(fwd, ctx, old, keep_dead)?;
            next.insert(fwd.id.clone(), entry);
        }
        Ok(Plan { previous, next })
    }

    pub(super) fn boot_forwards(&self) {
        let mut table = Table::new();
        let ctx = self.rule_engine.0.load_full();
        let configs = self.config.read().port_forwards.clone();
        for config in configs {
            let entry = self
                .forward_entry(&config, &ctx, None, false)
                .unwrap_or_else(|error| {
                    notices::record(&self.journal, &error);
                    Entry {
                        config: config.clone(),
                        meter: Arc::default(),
                        worker: None,
                        prev_config: None,
                        prev_ctx: None,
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
    fn reused_worker(&self, worker: &Arc<PortForwardWorker>) -> bool {
        self.previous
            .values()
            .filter_map(|e| e.worker.as_ref())
            .any(|old| Arc::ptr_eq(old, worker))
    }

    pub(super) fn replace(&self, ctx: &Arc<EngineContext>) {
        for entry in self.next.values() {
            if let Some(worker) = &entry.worker {
                if self.reused_worker(worker) {
                    worker.replace(entry.config.clone(), Arc::clone(ctx));
                }
            }
        }
    }

    pub(super) fn rollback(&self, old_ctx: &Arc<EngineContext>) {
        for entry in self.next.values() {
            let Some(worker) = &entry.worker else {
                continue;
            };
            if self.reused_worker(worker) {
                if let Some(prev) = &entry.prev_config {
                    worker.replace(prev.clone(), Arc::clone(old_ctx));
                }
            } else {
                worker.stop();
            }
        }
    }

    pub(super) fn publish(self, lifecycle: &Lifecycle) {
        for old in self.previous.values() {
            let Some(old_w) = &old.worker else { continue };
            let kept = self
                .next
                .values()
                .filter_map(|e| e.worker.as_ref())
                .any(|next_w| Arc::ptr_eq(old_w, next_w));
            if !kept {
                old_w.stop();
            }
        }
        // The old listeners are gone, so the new ones may take over.
        for entry in self.next.values() {
            if let Some(worker) = &entry.worker {
                worker.activate();
            }
        }
        lifecycle.forwards.0.store(Arc::new(self.next));
    }
}

#[cfg(test)]
mod tests {
    use super::same_listen_addr;

    #[test]
    fn listen_addr_comparison_canonicalizes_socket_addrs() {
        assert!(same_listen_addr("[0:0:0:0:0:0:0:1]:9000", "[::1]:9000"));
        assert!(same_listen_addr(" 127.0.0.1:9000 ", "127.0.0.1:9000"));
        assert!(same_listen_addr(
            "[::ffff:127.0.0.1]:9000",
            "127.0.0.1:9000"
        ));
        assert!(!same_listen_addr("127.0.0.1:9000", "127.0.0.1:9001"));
        assert!(!same_listen_addr("127.0.0.1:9000", "[::1]:9000"));
        assert!(same_listen_addr("invalid", "invalid"));
        assert!(!same_listen_addr("invalid", " invalid "));
    }
}
