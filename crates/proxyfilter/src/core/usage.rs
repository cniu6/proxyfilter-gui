//! One sampler, one serialized writer. Neither owns the runtime or controller.
use super::{notices, UnifiedCore};
use crate::{journal::Journal, problem::Problem};
use anyhow::{Context, Result};
use parking_lot::{Mutex, RwLock};
use proxyfilter_core::{PersistenceStore, TelemetryStore, UsageLedger};
use proxyfilter_engine::current_process_rss_kb;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;
use tokio::task::JoinHandle;
use tokio::time::{interval_at, MissedTickBehavior};

const SAMPLE: Duration = Duration::from_secs(1);
const FLUSH: Duration = Duration::from_secs(30);

pub(super) struct Usage {
    persistence: Arc<PersistenceStore>,
    telemetry: Arc<TelemetryStore>,
    checkpoint: Mutex<Checkpoint>,
    journal: Arc<Journal>,
    persist_ledger: bool,
    error: RwLock<Option<Problem>>,
}

struct Checkpoint {
    previous: UsageLedger,
    closed: bool,
}

impl Usage {
    pub(super) fn new(
        persistence: Arc<PersistenceStore>,
        telemetry: Arc<TelemetryStore>,
        journal: Arc<Journal>,
        persist_ledger: bool,
    ) -> Self {
        // Compare to the restored in-memory representation, not its older disk schema.
        // A failed or idle session must never migrate or rotate the user's ledger.
        let previous = telemetry.usage_ledger();
        Self {
            persistence,
            telemetry,
            journal,
            persist_ledger,
            checkpoint: Mutex::new(Checkpoint {
                previous,
                closed: false,
            }),
            error: RwLock::new(None),
        }
    }

    pub(super) fn error(&self) -> Option<Problem> {
        *self.error.read()
    }

    pub(super) fn start(self: &Arc<Self>, runtime: &Runtime) -> JoinHandle<()> {
        let usage = Arc::clone(self);
        let start = Instant::now();
        runtime.spawn(async move {
            let mut previous = start;
            let mut saved = start;
            let mut interval = interval_at((start + SAMPLE).into(), SAMPLE);
            interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                let now = Instant::now();
                let label = format!("{}s", now.duration_since(start).as_secs());
                usage.telemetry.sample(label, now.duration_since(previous));
                previous = now;
                usage.telemetry.set_process_rss_kb(current_process_rss_kb());
                if now.duration_since(saved) >= FLUSH {
                    saved = now;
                    let writer = Arc::clone(&usage);
                    // flush records storage failures before releasing the checkpoint lock.
                    if tokio::task::spawn_blocking(move || writer.flush(false))
                        .await
                        .is_err()
                    {
                        *usage.error.write() = Some(notices::LEDGER_JOB);
                        usage.journal.record(notices::LEDGER_JOB.code());
                    }
                }
            }
        })
    }

    pub(super) fn flush(&self, final_write: bool) -> Result<()> {
        let mut checkpoint = self.checkpoint.lock();
        if checkpoint.closed {
            return Ok(());
        }
        if !self.persist_ledger {
            *self.error.write() = None;
            checkpoint.closed = final_write;
            return Ok(());
        }
        // Take the snapshot *inside* this lock. A pending background save must never
        // overwrite the shutdown snapshot, even if spawn_blocking already started.
        let current = self.telemetry.usage_ledger();
        if checkpoint.previous != current {
            if let Err(error) = self
                .persistence
                .save_ledger(&current)
                .context(notices::LEDGER_WRITE)
            {
                *self.error.write() = Some(notices::LEDGER_WRITE);
                self.journal.record(notices::LEDGER_WRITE.code());
                return Err(error);
            }
            checkpoint.previous = current;
        }
        *self.error.write() = None;
        checkpoint.closed = final_write;
        Ok(())
    }
}

impl UnifiedCore {
    /// Save all cumulative counters, not just the rows visible in the current UI page.
    pub fn flush_ledger(&self) -> Result<()> {
        self.usage.flush(false)
    }
}
