//! One sampler, one serialized writer. Neither owns the runtime or controller.
use super::UnifiedCore;
use anyhow::{Context, Result};
use parking_lot::{Mutex, RwLock};
use proxyfiter_core::{PersistenceStore, TelemetryStore};
use proxyfiter_engine::current_process_rss_kb;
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
    closed: Mutex<bool>,
    error: RwLock<Option<String>>,
}

impl Usage {
    pub(super) fn new(persistence: Arc<PersistenceStore>, telemetry: Arc<TelemetryStore>) -> Self {
        Self {
            persistence,
            telemetry,
            closed: Mutex::new(false),
            error: RwLock::new(None),
        }
    }

    pub(super) fn error(&self) -> Option<String> {
        self.error.read().clone()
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
                    match tokio::task::spawn_blocking(move || writer.flush(false)).await {
                        Ok(Ok(())) => (),
                        Ok(Err(error)) => tracing::error!(%error, "Usage flush failed"),
                        Err(error) => {
                            *usage.error.write() = Some(format!("用量写入线程失败：{error}"));
                            tracing::error!(%error, "Usage worker failed");
                        }
                    }
                }
            }
        })
    }

    pub(super) fn flush(&self, final_write: bool) -> Result<()> {
        let mut closed = self.closed.lock();
        if *closed {
            return Ok(());
        }
        // Take the snapshot *inside* this lock. A pending background save must never
        // overwrite the shutdown snapshot, even if spawn_blocking already started.
        let result = self
            .persistence
            .save_ledger(&self.telemetry.usage_ledger())
            .context("累计用量保存失败");
        *self.error.write() = result.as_ref().err().map(|e| format!("{e:#}"));
        *closed = final_write && result.is_ok();
        result
    }
}

impl UnifiedCore {
    /// Save all cumulative counters, not just the rows visible in the current UI page.
    pub fn flush_ledger(&self) -> Result<()> {
        self.usage.flush(false)
    }
}
