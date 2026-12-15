use super::usage::{Bytes, Route, Usage};
use super::{ConnectionRecord, ConnectionState, TelemetryStore, RING_CAPACITY};
use crate::model::{RuleAction, TransportProtocol};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Instant;

struct Pending {
    up: AtomicU64,
    down: AtomicU64,
    rtt: AtomicU32,
    route: Route,
    proto: TransportProtocol,
    app: Option<String>,
    flow: Option<String>,
}

/// A registered flow holds its own counters. The guard never borrows an event row,
/// so collecting a snapshot cannot race a relay writing to that row.
pub(super) struct Active {
    started: Instant,
    record: Option<ConnectionRecord>,
    pending: Arc<Pending>,
}

impl Active {
    pub fn collect(&mut self, usage: &mut Usage) {
        let p = &self.pending;
        let bytes = Bytes {
            up: p.up.swap(0, Relaxed),
            down: p.down.swap(0, Relaxed),
        };
        usage.add(&p.route, p.app.as_deref(), p.flow.as_deref(), bytes);
        if let Some(row) = &mut self.record {
            row.up_bytes = row.up_bytes.saturating_add(bytes.up);
            row.down_bytes = row.down_bytes.saturating_add(bytes.down);
        }
    }

    pub fn reset(&mut self) {
        if let Some(row) = &mut self.record {
            row.up_bytes = 0;
            row.down_bytes = 0;
        }
    }

    pub fn snapshot(&self) -> Option<ConnectionRecord> {
        let mut row = self.record.clone()?;
        row.rtt_ms = self.pending.rtt.load(Relaxed);
        row.lifetime_ms = row
            .lifetime_ms
            .saturating_add(self.started.elapsed().as_millis() as u64);
        Some(row)
    }
}

/// A single TCP relay or UDP destination flow. Terminal methods consume the
/// guard. Unwinding, early returns and task cancellation all count as errors.
#[must_use = "keep the guard until the relay finishes"]
pub struct FlowGuard {
    store: Arc<TelemetryStore>,
    pending: Arc<Pending>,
    slot: Option<u64>,
    terminal: ConnectionState,
}

impl FlowGuard {
    /// Records successful payload writes toward the remote and local peer,
    /// excluding protocol handshakes, headers and any failed writes.
    pub fn add_bytes(&self, up: u64, down: u64) {
        if matches!(self.pending.route, Route::Denied) {
            return;
        }
        if self.slot.is_none() {
            // Beyond the live detail budget, keep accounting without retaining new rows.
            self.store.state.lock().usage.add(
                &self.pending.route,
                self.pending.app.as_deref(),
                self.pending.flow.as_deref(),
                Bytes { up, down },
            );
            return;
        }
        for (counter, bytes) in [(&self.pending.up, up), (&self.pending.down, down)] {
            if bytes != 0 {
                let _ = counter.try_update(Relaxed, Relaxed, |n| Some(n.saturating_add(bytes)));
            }
        }
    }

    /// Publishes the measured connection setup time in milliseconds.
    pub fn set_rtt_ms(&self, ms: u32) {
        self.pending.rtt.store(ms, Relaxed);
    }

    /// Marks normal EOF or the end of a UDP destination's lifetime.
    pub fn close(mut self) {
        self.terminal = ConnectionState::Closed;
    }

    /// Marks a failed handshake or relay.
    pub fn fail(mut self) {
        self.terminal = ConnectionState::Error;
    }

    /// Marks a policy rejection during a flow, preserving any earlier writes.
    pub fn block(mut self) {
        self.terminal = ConnectionState::Blocked;
    }
}

impl Drop for FlowGuard {
    fn drop(&mut self) {
        let mut state = self.store.state.lock();
        if let Some(mut active) = self.slot.and_then(|slot| state.active.remove(&slot)) {
            active.collect(&mut state.usage);
            if let Some(mut record) = active.snapshot() {
                record.state = self.terminal;
                state.remember(record);
            }
        }
        state.counts.finish(self.terminal, self.pending.proto);
        if let Some(name) = &self.pending.app {
            state.usage.close(name);
        }
        if let Some(flow) = &self.pending.flow {
            state.usage.close_flow(flow);
        }
    }
}

impl TelemetryStore {
    /// Starts a zero-byte flow using the resolved route. Hidden direct flows
    /// contribute only anonymous totals. `record.lifetime_ms` is setup time so far.
    pub fn begin_flow(
        self: &Arc<Self>,
        mut record: ConnectionRecord,
        eval_ns: u64,
        action: &RuleAction,
        handle_direct: bool,
    ) -> FlowGuard {
        record.up_bytes = 0;
        record.down_bytes = 0;
        record.state = ConnectionState::Active;
        let proto = record.protocol;
        let mut state = self.state.lock();
        state.counts.open(eval_ns, proto);
        let route = state.usage.route(action);
        let visible = handle_direct || !matches!(route, Route::Direct);
        let (app, flow) = if visible {
            super::log::bound_record(&mut record);
            let app = state.usage.open(&record);
            let flow = state.usage.open_flow(&record, action);
            (Some(app), Some(flow))
        } else {
            (None, None)
        };
        let pending = Arc::new(Pending {
            up: AtomicU64::default(),
            down: AtomicU64::default(),
            rtt: AtomicU32::new(record.rtt_ms),
            route,
            proto,
            app,
            flow,
        });
        let slot = (state.active.len() < RING_CAPACITY).then(|| {
            let slot = state.next;
            state.next = state.next.wrapping_add(1);
            state.active.insert(
                slot,
                Active {
                    started: Instant::now(),
                    record: visible.then_some(record),
                    pending: pending.clone(),
                },
            );
            slot
        });
        FlowGuard {
            store: self.clone(),
            pending,
            slot,
            terminal: ConnectionState::Error,
        }
    }

    /// Records a standalone terminal event, e.g. a block before a relay starts.
    /// Never pair this with a guard. Live events require `begin_flow` instead.
    pub fn record_connection(&self, mut record: ConnectionRecord, eval_ns: u64) {
        if record.state == ConnectionState::Active {
            return;
        }
        if record.state == ConnectionState::Blocked {
            record.up_bytes = 0;
            record.down_bytes = 0;
        }
        super::log::bound_record(&mut record);
        let mut state = self.state.lock();
        state.counts.open(eval_ns, record.protocol);
        state.counts.finish(record.state, record.protocol);
        let name = state.usage.open(&record);
        state.usage.add(
            &Route::Unclassified,
            Some(&name),
            None,
            Bytes {
                up: record.up_bytes,
                down: record.down_bytes,
            },
        );
        state.usage.close(&name);
        state.remember(record);
    }

    /// Compatibility for payloads with neither a known route nor a flow event.
    /// These bytes must not also be supplied to `record_connection` or a guard.
    pub fn add_live_bytes(&self, up: u64, down: u64) {
        self.state
            .lock()
            .usage
            .traffic
            .unclassified
            .add(Bytes { up, down });
    }
}
