use super::usage::{Bytes, Route, Usage};
use super::{ConnectionRecord, ConnectionState, TelemetryStore, RING_CAPACITY};
use crate::model::{FailureReason, RuleAction, TransportProtocol};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::task::Waker;
use web_time::Instant;

#[derive(Default)]
struct AbortState {
    aborted: bool,
    waker: Option<Waker>,
}

/// Cooperative cancellation signal owned by an active flow so the UI can
/// disconnect a live relay cleanly without holding locks across awaits.
#[derive(Default)]
struct AbortSignal {
    aborted: AtomicBool,
    state: Mutex<AbortState>,
}

impl AbortSignal {
    fn abort(&self) -> bool {
        let was = self.aborted.swap(true, Relaxed);
        let waker = {
            let mut state = self.state.lock();
            state.aborted = true;
            state.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
        !was
    }

    fn is_aborted(&self) -> bool {
        self.aborted.load(Relaxed)
    }
}

/// Future that resolves as soon as [`TelemetryStore::close_connection`] (or a
/// batch/process close) requests aborting this flow.
pub struct FlowAborted<'a>(&'a AbortSignal);

impl std::future::Future for FlowAborted<'_> {
    type Output = ();

    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<()> {
        if self.0.is_aborted() {
            return std::task::Poll::Ready(());
        }
        let mut state = self.0.state.lock();
        if state.aborted {
            return std::task::Poll::Ready(());
        }
        state.waker = Some(cx.waker().clone());
        std::task::Poll::Pending
    }
}

struct Pending {
    up: AtomicU64,
    down: AtomicU64,
    /// Whether any payload moved in either direction, kept after `collect`.
    moved: AtomicBool,
    /// Whether any downstream payload was delivered, kept across `clear_all` and `slot == None`.
    replied: AtomicBool,
    abort: AbortSignal,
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

    pub fn record_id(&self) -> Option<u64> {
        self.record.as_ref().map(|r| r.id)
    }

    pub fn record_pid(&self) -> Option<u32> {
        self.record.as_ref().map(|r| r.pid)
    }

    pub fn abort(&self) -> bool {
        self.pending.abort.abort()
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
    failure: Option<FailureReason>,
    port: Option<Arc<super::PortMeter>>,
    /// A rejection of the same attempt seconds ago (a TCP SYN the client sent
    /// again); it is neither listed nor counted a second time.
    retry: bool,
}

impl FlowGuard {
    /// Attach a port dimension without creating a second connection record.
    pub fn on_port(mut self, meter: Option<&Arc<super::PortMeter>>) -> Self {
        if let Some(meter) = meter {
            meter.open(self.pending.proto);
            self.port = Some(Arc::clone(meter));
        }
        self
    }
    /// Records successful payload writes toward the remote and local peer,
    /// excluding protocol handshakes, headers and any failed writes.
    pub fn add_bytes(&self, up: u64, down: u64) {
        if matches!(self.pending.route, Route::Denied) {
            return;
        }
        if up != 0 || down != 0 {
            self.pending.moved.store(true, Relaxed);
        }
        if down != 0 {
            self.pending.replied.store(true, Relaxed);
        }
        if let Some(meter) = &self.port {
            meter.write(up, down);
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

    /// Whether the listed row still shows a bare address as its target.
    pub fn unnamed(&self) -> bool {
        let state = self.store.state.lock();
        let active = self.slot.and_then(|slot| state.active.get(&slot));
        active
            .and_then(|active| active.record.as_ref())
            .is_some_and(|row| row.dst_host.parse::<std::net::IpAddr>().is_ok())
    }

    /// Lists the flow under the host name its app asked for, in place of a
    /// bare address. Only the row changes; `dst_ip` and the route stay.
    pub fn name_host(&self, host: &str) {
        let mut state = self.store.state.lock();
        let active = self.slot.and_then(|slot| state.active.get_mut(&slot));
        let Some(row) = active.and_then(|active| active.record.as_mut()) else {
            return;
        };
        if row.dst_host.parse::<std::net::IpAddr>().is_ok() {
            row.dst_host = host.to_owned();
            super::log::bound_text(&mut row.dst_host, 512);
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

    /// Marks a failed handshake or relay with a known cause.
    pub fn fail_with(mut self, reason: FailureReason) {
        self.terminal = ConnectionState::Error;
        self.failure = Some(reason);
    }

    /// Ends a relay that stopped with an error. Once payload has moved, a reset
    /// at the end is how many apps close, not a failed connection.
    pub fn end_relay(self, reason: FailureReason) {
        if self.pending.moved.load(Relaxed) {
            self.close();
        } else {
            self.fail_with(reason);
        }
    }

    /// Whether any payload has moved in either direction.
    pub fn moved(&self) -> bool {
        self.pending.moved.load(Relaxed)
    }

    /// Whether the user asked to disconnect this flow.
    pub fn is_aborted(&self) -> bool {
        self.pending.abort.is_aborted()
    }

    /// Resolves when the user asks to disconnect this flow.
    pub fn aborted(&self) -> FlowAborted<'_> {
        FlowAborted(&self.pending.abort)
    }

    /// Non-allocating poll helper for loops that monitor multiple flows at once.
    pub fn poll_aborted(&self, cx: &mut std::task::Context<'_>) -> std::task::Poll<()> {
        std::future::Future::poll(std::pin::Pin::new(&mut self.aborted()), cx)
    }

    /// Marks a policy rejection during a flow, preserving any earlier writes.
    /// Returns false when this repeats a rejection just recorded for the same
    /// source and destination, so callers can skip logging it again.
    pub fn block(mut self) -> bool {
        self.terminal = ConnectionState::Blocked;
        let mut state = self.store.state.lock();
        let record = self
            .slot
            .and_then(|slot| state.active.get(&slot))
            .and_then(|active| active.record.clone());
        self.retry = record.is_some_and(|record| state.repeats_block(&record));
        !self.retry
    }
}

impl Drop for FlowGuard {
    fn drop(&mut self) {
        if let Some(meter) = &self.port {
            meter.close(self.pending.proto);
        }
        let mut finished: Option<ConnectionRecord> = None;
        {
            let mut state = self.store.state.lock();
            if let Some(mut active) = self.slot.and_then(|slot| state.active.remove(&slot)) {
                active.collect(&mut state.usage);
                if let Some(mut record) = active.snapshot().filter(|_| !self.retry) {
                    record.state = self.terminal;
                    if self.terminal == ConnectionState::Error {
                        record.failure = self.failure;
                    }
                    if self.store.conn_history.is_recording() {
                        finished = Some(record.clone());
                    }
                    state.remember(record);
                }
            }
            let replied = self.pending.replied.load(Relaxed);
            if let Route::Proxy(node) = &self.pending.route {
                if matches!(self.terminal, ConnectionState::Error)
                    && !replied
                    && state.upstream_failures.len() < RING_CAPACITY
                {
                    state.upstream_failures.insert(node.clone());
                }
            }
            state
                .counts
                .finish(self.terminal, self.pending.proto, self.retry);
            if self.retry {
                let (app, flow) = (self.pending.app.as_deref(), self.pending.flow.as_deref());
                state.usage.uncount(app, flow);
            }
            if let Some(name) = &self.pending.app {
                state.usage.close(name);
            }
            if let Some(flow) = &self.pending.flow {
                state.usage.close_flow(flow);
            }
        }
        // Push to the opt-in history ring after releasing `state` lock.
        if let Some(record) = finished {
            self.store.conn_history.record(record);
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
            moved: Default::default(),
            replied: Default::default(),
            abort: AbortSignal::default(),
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
            failure: None,
            port: None,
            retry: false,
        }
    }

    /// Requests immediate teardown of one live connection identified by `id`.
    /// Returns `true` when a matching active flow was signaled for the first time.
    pub fn close_connection(&self, id: u64) -> bool {
        let state = self.state.lock();
        state
            .active
            .values()
            .find(|active| active.record_id() == Some(id))
            .is_some_and(Active::abort)
    }

    /// Requests teardown of all live connections whose IDs appear in `ids`.
    pub fn close_connections(&self, ids: &[u64]) -> usize {
        if ids.is_empty() {
            return 0;
        }
        let wanted: std::collections::HashSet<u64> = ids.iter().copied().collect();
        let state = self.state.lock();
        state
            .active
            .values()
            .filter(|active| active.record_id().is_some_and(|id| wanted.contains(&id)))
            .filter(|active| active.abort())
            .count()
    }

    /// Requests teardown of all live connections owned by `pid`.
    pub fn close_process_connections(&self, pid: u32) -> usize {
        if pid == 0 {
            return 0;
        }
        let state = self.state.lock();
        state
            .active
            .values()
            .filter(|active| active.record_pid() == Some(pid))
            .filter(|active| active.abort())
            .count()
    }
}
