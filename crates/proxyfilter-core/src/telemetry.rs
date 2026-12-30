//! In-memory flow accounting for the active session.
mod flow;
mod history;
mod log;
mod port;
pub use history::{
    ConnectionHistoryEntry, ConnectionHistoryRing, ConnectionHistorySnapshot,
    CONN_HISTORY_TTL_CHOICES, DEFAULT_CONN_HISTORY_TTL_SECS, MAX_CONN_HISTORY_BYTES,
    MAX_CONN_HISTORY_ENTRIES,
};
pub use port::{PortMeter, PortTotals};
mod sampling;
#[cfg(test)]
mod tests;
mod usage;

pub use flow::FlowGuard;
pub use log::{format_connection_log, ConnectionLogLabels};

use crate::mem_log::MemoryLogRing;
use crate::model::{
    AppUsageSummary, ConnectionRecord, ConnectionState, RouteFlowSummary, TransportProtocol,
};
use flow::Active;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use usage::{Bytes, Traffic, Usage};
use web_time::{Duration, Instant};

/// Stable usage-ledger overflow key, not a localized label.
pub const MERGED_KEY: &str = "<其他>";
/// Stable sentinel used when a record has no process name.
pub const UNKNOWN_PROCESS: &str = "<未知进程>";

const RING_CAPACITY: usize = 2048;
/// How long closed, blocked or failed rows stay in the live view before auto-cleaning.
pub const CLOSED_RETENTION: Duration = Duration::from_secs(3);
const CHART_POINTS: usize = 60;
/// Longest gap between two copies of one refused SYN; Linux waits up to
/// 32 s before its last resend.
const BLOCK_RETRY_MS: u64 = 35_000;
/// Refused attempts remembered for folding resent SYNs.
const BLOCK_RETRY_SCAN: usize = 64;

/// One measured interval. Rates are KiB/s, with both directions combined per route.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ThroughputPoint {
    pub tick_label: String,
    pub up_kbps: f64,
    pub down_kbps: f64,
    pub direct_kbps: f64,
    pub proxy_kbps: f64,
    pub active_connections: u64,
}

/// Cumulative payload bytes and current session counts, rates (bytes/s) and events.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TelemetrySnapshot {
    pub total_up_bytes: u64,
    pub total_down_bytes: u64,
    pub direct_up_bytes: u64,
    pub direct_down_bytes: u64,
    pub proxy_up_bytes: u64,
    pub proxy_down_bytes: u64,
    pub per_proxy_bytes: HashMap<String, u64>,
    pub current_up_bps: u64,
    pub current_down_bps: u64,
    pub active_connections: usize,
    pub active_tcp_connections: usize,
    pub active_udp_connections: usize,
    pub total_connections: u64,
    pub closed_connections: u64,
    pub error_connections: u64,
    pub blocked_connections: u64,
    pub avg_rule_eval_ns: u64,
    pub daemon_rss_kb: u64,
    pub history: Vec<ThroughputPoint>,
    pub recent_connections: Vec<ConnectionRecord>,
    pub app_summaries: Vec<AppUsageSummary>,
    pub route_flows: Vec<RouteFlowSummary>,
}

#[derive(Default)]
struct Counts {
    active: usize,
    active_tcp: usize,
    active_udp: usize,
    closed: u64,
    failed: u64,
    blocked: u64,
    eval_ns: u128,
    evaluated: u64,
}

impl Counts {
    fn total(&self) -> u64 {
        (self.active as u64)
            .saturating_add(self.closed)
            .saturating_add(self.failed)
            .saturating_add(self.blocked)
    }

    fn open(&mut self, eval_ns: u64, proto: TransportProtocol) {
        self.active = self.active.saturating_add(1);
        match proto {
            TransportProtocol::Tcp => self.active_tcp = self.active_tcp.saturating_add(1),
            TransportProtocol::Udp | TransportProtocol::Quic => {
                self.active_udp = self.active_udp.saturating_add(1);
            }
            TransportProtocol::Icmp | TransportProtocol::Any => {}
        }
        // A rejection before rule matching is reported with no evaluation time.
        if eval_ns > 0 {
            self.eval_ns = self.eval_ns.saturating_add(u128::from(eval_ns));
            self.evaluated = self.evaluated.saturating_add(1);
        }
    }

    fn finish(&mut self, state: ConnectionState, proto: TransportProtocol, retry: bool) {
        self.active = self.active.saturating_sub(1);
        match proto {
            TransportProtocol::Tcp => self.active_tcp = self.active_tcp.saturating_sub(1),
            TransportProtocol::Udp | TransportProtocol::Quic => {
                self.active_udp = self.active_udp.saturating_sub(1);
            }
            TransportProtocol::Icmp | TransportProtocol::Any => {}
        }
        match state {
            ConnectionState::Closed => self.closed = self.closed.saturating_add(1),
            ConnectionState::Blocked if retry => {}
            ConnectionState::Blocked => self.blocked = self.blocked.saturating_add(1),
            ConnectionState::Error => self.failed = self.failed.saturating_add(1),
            ConnectionState::Active => unreachable!("terminal state required"),
        }
    }
}

#[derive(Default)]
struct State {
    counts: Counts,
    usage: Usage,
    // An internal generation keeps coincident TCP/UDP caller IDs independent.
    next: u64,
    active: BTreeMap<u64, Active>,
    recent: VecDeque<(Instant, ConnectionRecord)>,
    /// Recent refused TCP attempts (a hash of source, destination and rule)
    /// with when their last SYN arrived, to fold resent SYNs.
    blocked_attempts: VecDeque<(u64, u64)>,
    chart: VecDeque<ThroughputPoint>,
    previous: Traffic,
    rate: Bytes,
    /// Proxy node keys whose flow failed before any reply arrived since the last
    /// `take_upstream_failures`. Bounded by the configured node count.
    upstream_failures: std::collections::HashSet<String>,
}

impl State {
    fn collect(&mut self) {
        for flow in self.active.values_mut() {
            flow.collect(&mut self.usage);
        }
    }

    /// Whether a blocked TCP record repeats an attempt already listed: the
    /// same source address and port, destination and rule, within
    /// `BLOCK_RETRY_MS` of its previous copy. A client's TCP stack resends a
    /// refused SYN with growing gaps (1, 2, 4, 8, 16, 32 s); that is one
    /// attempt, not several. Datagrams are left alone: an app that sends one
    /// again means it.
    fn repeats_block(&mut self, record: &ConnectionRecord) -> bool {
        if record.src_addr.is_empty() || record.protocol != TransportProtocol::Tcp {
            return false;
        }
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (
                &record.src_addr,
                record.dst_port,
                record.dst_ip,
                &record.dst_host,
                &record.rule_name,
            )
                .hash(&mut h);
            h.finish()
        };
        let at = record.timestamp_ms;
        if let Some(seen) = self.blocked_attempts.iter_mut().find(|(k, _)| *k == key) {
            let repeat = at.abs_diff(seen.1) <= BLOCK_RETRY_MS;
            seen.1 = at;
            if repeat {
                return true;
            }
        } else {
            if self.blocked_attempts.len() == BLOCK_RETRY_SCAN {
                self.blocked_attempts.pop_front();
            }
            self.blocked_attempts.push_back((key, at));
        }
        false
    }

    fn prune_recent(&mut self, now: Instant) {
        while let Some((closed_at, _)) = self.recent.front() {
            if now.saturating_duration_since(*closed_at) >= CLOSED_RETENTION {
                self.recent.pop_front();
            } else {
                break;
            }
        }
    }

    fn remember(&mut self, record: ConnectionRecord) {
        let now = Instant::now();
        self.prune_recent(now);
        if self.recent.len() == RING_CAPACITY {
            self.recent.pop_front();
        }
        self.recent.push_back((now, record));
    }
}

/// Bounded accounting for observed payloads only. Each live flow accumulates
/// pending writes atomically. Collection and lifecycle changes share one short lock.
#[derive(Default)]
pub struct TelemetryStore {
    state: Mutex<State>,
    daemon_rss_kb: AtomicU64,
    logs: Arc<MemoryLogRing>,
    conn_history: Arc<ConnectionHistoryRing>,
}

impl TelemetryStore {
    /// Creates an empty session without fabricated history or demo events.
    pub fn new() -> Self {
        Self::default()
    }

    /// Bounded pure-RAM live diagnostic log ring buffer (10 MiB cap, never written to disk).
    pub fn mem_logs(&self) -> &Arc<MemoryLogRing> {
        &self.logs
    }

    /// Opt-in, bounded pure-RAM history ring for finished connections (disabled by default).
    pub fn conn_history(&self) -> &Arc<ConnectionHistoryRing> {
        &self.conn_history
    }

    /// Publishes the process working set in KiB, or zero if unavailable.
    pub fn set_process_rss_kb(&self, rss_kb: u64) {
        self.daemon_rss_kb.store(rss_kb, Ordering::Relaxed);
    }

    /// Proxy nodes that failed a flow before any reply arrived, drained by the
    /// health checker so a dead group member is re-probed without waiting.
    pub fn take_upstream_failures(&self) -> Vec<String> {
        self.state.lock().upstream_failures.drain().collect()
    }

    /// Clears usage and samples. Existing guards remain active and count future writes.
    pub fn clear_all(&self) {
        let mut state = self.state.lock();
        state.collect();
        state.recent.clear();
        state.blocked_attempts.clear();
        state.chart.clear();
        state.counts = Counts {
            active: state.counts.active,
            active_tcp: state.counts.active_tcp,
            active_udp: state.counts.active_udp,
            ..Counts::default()
        };
        state.previous = Traffic::default();
        state.rate = Bytes::default();
        for live in state.active.values_mut() {
            live.reset();
        }
        if state.counts.active == 0 {
            state.usage = Usage::default();
        } else {
            state.usage.reset_active();
        }
    }

    /// Collects in-flight payloads without draining the rate sampling interval.
    pub fn snapshot(&self, max_conns: usize) -> TelemetrySnapshot {
        let mut state = self.state.lock();
        state.collect();
        state.prune_recent(Instant::now());
        let traffic = state.usage.traffic;
        let total = traffic.total();
        let counts = &state.counts;
        let mut result = TelemetrySnapshot {
            total_up_bytes: total.up,
            total_down_bytes: total.down,
            direct_up_bytes: traffic.direct.up,
            direct_down_bytes: traffic.direct.down,
            proxy_up_bytes: traffic.proxy.up,
            proxy_down_bytes: traffic.proxy.down,
            per_proxy_bytes: state.usage.node_bytes(),
            current_up_bps: state.rate.up,
            current_down_bps: state.rate.down,
            active_connections: counts.active,
            active_tcp_connections: counts.active_tcp,
            active_udp_connections: counts.active_udp,
            total_connections: counts.total(),
            closed_connections: counts.closed,
            error_connections: counts.failed,
            blocked_connections: counts.blocked,
            avg_rule_eval_ns: (counts.eval_ns / u128::from(counts.evaluated.max(1))) as u64,
            daemon_rss_kb: self.daemon_rss_kb.load(Ordering::Relaxed),
            history: state.chart.iter().cloned().collect(),
            recent_connections: state
                .active
                .values()
                .rev()
                .filter_map(Active::snapshot)
                .chain(state.recent.iter().rev().map(|(_, row)| row.clone()))
                .take(max_conns.min(RING_CAPACITY))
                .collect(),
            app_summaries: state.usage.summaries(),
            route_flows: state.usage.flow_summaries(),
        };
        drop(state);
        result.app_summaries.sort_unstable_by(|a, b| {
            b.up_bytes
                .saturating_add(b.down_bytes)
                .cmp(&a.up_bytes.saturating_add(a.down_bytes))
                .then_with(|| a.process_name.cmp(&b.process_name))
                .then_with(|| a.process_path.cmp(&b.process_path))
        });
        result.route_flows.sort_unstable_by(|a, b| {
            b.active_conns
                .cmp(&a.active_conns)
                .then_with(|| {
                    b.up_bytes
                        .saturating_add(b.down_bytes)
                        .cmp(&a.up_bytes.saturating_add(a.down_bytes))
                })
                .then_with(|| b.total_conns.cmp(&a.total_conns))
                .then_with(|| a.process_name.cmp(&b.process_name))
        });
        result
    }
}
