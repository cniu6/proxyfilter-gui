//! Unified telemetry, live memory log, connection history, and journal views
//! backed either by an in-process `UnifiedCore` or mirrored over the UI bridge.
use super::client::RemoteRpc;
use crate::problem::Problem;
use parking_lot::Mutex;
use proxyfilter_core::telemetry::{
    ConnectionHistoryRing, ConnectionHistorySnapshot, DEFAULT_CONN_HISTORY_TTL_SECS,
    MAX_CONN_HISTORY_BYTES, MAX_CONN_HISTORY_ENTRIES,
};
use proxyfilter_core::{
    ConnectionState, MemLogCategory, MemLogLevel, MemoryLogRing, MemoryLogSnapshot,
    TelemetrySnapshot, TelemetryStore, TransportProtocol,
};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[cfg_attr(
    any(windows, target_os = "linux", target_os = "macos"),
    allow(dead_code)
)]
pub(crate) enum UiMemLogs {
    Local(Arc<MemoryLogRing>),
    Remote {
        ring: Arc<MemoryLogRing>,
        rpc: Arc<RemoteRpc>,
    },
}

impl UiMemLogs {
    pub(crate) fn snapshot_upto(
        &self,
        query: &str,
        category: Option<MemLogCategory>,
        limit: usize,
        upto: Option<u64>,
    ) -> MemoryLogSnapshot {
        match self {
            Self::Local(ring) | Self::Remote { ring, .. } => {
                ring.snapshot_upto(query, category, limit, upto)
            }
        }
    }

    pub(crate) fn version(&self) -> (u64, u64, usize) {
        match self {
            Self::Local(ring) | Self::Remote { ring, .. } => ring.version(),
        }
    }

    pub(crate) fn clear(&self) {
        match self {
            Self::Local(ring) => ring.clear(),
            Self::Remote { ring, rpc } => {
                ring.clear();
                let rpc = Arc::clone(rpc);
                std::thread::spawn(move || {
                    let _ = rpc.call::<()>("clear_memory_logs", Value::Null);
                });
            }
        }
    }
}

pub(crate) struct RemoteHistoryCache {
    snap: ConnectionHistorySnapshot,
    last_fetch: Option<Instant>,
    last_query: String,
    last_state: Option<ConnectionState>,
    last_proto: Option<TransportProtocol>,
    fetching: bool,
}

impl Default for RemoteHistoryCache {
    fn default() -> Self {
        Self {
            snap: ConnectionHistorySnapshot {
                recording: false,
                ttl_secs: DEFAULT_CONN_HISTORY_TTL_SECS,
                used_bytes: 0,
                max_bytes: MAX_CONN_HISTORY_BYTES,
                max_entries: MAX_CONN_HISTORY_ENTRIES,
                total_stored: 0,
                total_recorded: 0,
                evicted_count: 0,
                entries: Vec::new(),
            },
            last_fetch: None,
            last_query: String::new(),
            last_state: None,
            last_proto: None,
            fetching: false,
        }
    }
}

#[cfg_attr(
    any(windows, target_os = "linux", target_os = "macos"),
    allow(dead_code)
)]
pub(crate) enum UiConnHistory {
    Local(Arc<ConnectionHistoryRing>),
    Remote {
        rpc: Arc<RemoteRpc>,
        cache: Arc<Mutex<RemoteHistoryCache>>,
    },
}

impl UiConnHistory {
    pub(crate) fn snapshot(
        &self,
        query: &str,
        state_filter: Option<ConnectionState>,
        proto_filter: Option<TransportProtocol>,
        limit: usize,
    ) -> ConnectionHistorySnapshot {
        match self {
            Self::Local(ring) => ring.snapshot(query, state_filter, proto_filter, limit),
            Self::Remote { rpc, cache } => {
                let mut st = cache.lock();
                let query_changed = st.last_query != query
                    || st.last_state != state_filter
                    || st.last_proto != proto_filter;
                let stale = st
                    .last_fetch
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(1));
                if !st.fetching && (query_changed || stale) {
                    st.fetching = true;
                    st.last_fetch = Some(Instant::now());
                    st.last_query = query.to_owned();
                    st.last_state = state_filter;
                    st.last_proto = proto_filter;
                    let rpc = Arc::clone(rpc);
                    let cache = Arc::clone(cache);
                    let q = query.to_owned();
                    std::thread::spawn(move || {
                        let res = rpc.call::<ConnectionHistorySnapshot>(
                            "conn_history_snapshot",
                            json!([q, state_filter, proto_filter, limit]),
                        );
                        let mut st = cache.lock();
                        st.fetching = false;
                        if let Ok(snap) = res {
                            st.snap = snap;
                        }
                    });
                }
                st.snap.clone()
            }
        }
    }

    pub(crate) fn set_recording(&self, enabled: bool) {
        match self {
            Self::Local(ring) => ring.set_recording(enabled),
            Self::Remote { rpc, cache } => {
                {
                    let mut st = cache.lock();
                    st.snap.recording = enabled;
                    st.last_fetch = None;
                }
                let rpc = Arc::clone(rpc);
                std::thread::spawn(move || {
                    let _ = rpc.call::<()>("conn_history_set_recording", json!([enabled]));
                });
            }
        }
    }

    pub(crate) fn set_ttl_secs(&self, secs: u64) {
        match self {
            Self::Local(ring) => ring.set_ttl_secs(secs),
            Self::Remote { rpc, cache } => {
                {
                    let mut st = cache.lock();
                    st.snap.ttl_secs = secs;
                    st.last_fetch = None;
                }
                let rpc = Arc::clone(rpc);
                std::thread::spawn(move || {
                    let _ = rpc.call::<()>("conn_history_set_ttl", json!([secs]));
                });
            }
        }
    }

    pub(crate) fn clear(&self) {
        match self {
            Self::Local(ring) => ring.clear(),
            Self::Remote { rpc, cache } => {
                {
                    let mut st = cache.lock();
                    st.snap.entries.clear();
                    st.snap.total_stored = 0;
                    st.snap.used_bytes = 0;
                    st.last_fetch = None;
                }
                let rpc = Arc::clone(rpc);
                std::thread::spawn(move || {
                    let _ = rpc.call::<()>("conn_history_clear", Value::Null);
                });
            }
        }
    }
}

#[cfg_attr(
    any(windows, target_os = "linux", target_os = "macos"),
    allow(dead_code)
)]
pub(crate) enum UiTelemetry {
    Local(Arc<TelemetryStore>, UiMemLogs, UiConnHistory),
    Remote {
        rpc: Arc<RemoteRpc>,
        seen: Arc<parking_lot::RwLock<TelemetrySnapshot>>,
        logs: UiMemLogs,
        history: UiConnHistory,
    },
}

impl UiTelemetry {
    #[cfg_attr(
        any(windows, target_os = "linux", target_os = "macos"),
        allow(dead_code)
    )]
    pub(crate) fn local(store: Arc<TelemetryStore>) -> Self {
        let logs = UiMemLogs::Local(Arc::clone(store.mem_logs()));
        let history = UiConnHistory::Local(Arc::clone(store.conn_history()));
        Self::Local(store, logs, history)
    }

    pub(crate) fn remote(
        rpc: Arc<RemoteRpc>,
        seen: Arc<parking_lot::RwLock<TelemetrySnapshot>>,
        ring: Arc<MemoryLogRing>,
    ) -> Self {
        let logs = UiMemLogs::Remote {
            ring,
            rpc: Arc::clone(&rpc),
        };
        let history = UiConnHistory::Remote {
            rpc: Arc::clone(&rpc),
            cache: Arc::new(Mutex::new(RemoteHistoryCache::default())),
        };
        Self::Remote {
            rpc,
            seen,
            logs,
            history,
        }
    }

    pub(crate) fn snapshot(&self, connections: usize) -> TelemetrySnapshot {
        match self {
            Self::Local(store, ..) => store.snapshot(connections),
            Self::Remote { seen, .. } => {
                let mut snap = seen.read().clone();
                snap.recent_connections.truncate(connections);
                snap
            }
        }
    }

    pub(crate) fn mem_logs(&self) -> &UiMemLogs {
        match self {
            Self::Local(_, logs, _) | Self::Remote { logs, .. } => logs,
        }
    }

    pub(crate) fn conn_history(&self) -> &UiConnHistory {
        match self {
            Self::Local(_, _, history) | Self::Remote { history, .. } => history,
        }
    }

    pub(crate) fn close_connections(&self, ids: &[u64]) -> usize {
        match self {
            Self::Local(store, ..) => store.close_connections(ids),
            Self::Remote { rpc, .. } => rpc
                .call::<usize>("close_connections", json!([ids]))
                .unwrap_or(0),
        }
    }

    pub(crate) fn close_process_connections(&self, pid: u32) -> usize {
        match self {
            Self::Local(store, ..) => store.close_process_connections(pid),
            Self::Remote { rpc, .. } => rpc
                .call::<usize>("close_process_connections", json!([pid]))
                .unwrap_or(0),
        }
    }
}

#[cfg_attr(
    any(windows, target_os = "linux", target_os = "macos"),
    allow(dead_code)
)]
pub(crate) enum UiJournal {
    Local(Arc<crate::journal::Journal>),
    Remote {
        rpc: Arc<RemoteRpc>,
        available: Arc<std::sync::atomic::AtomicBool>,
    },
}

impl UiJournal {
    pub(crate) fn report(&self, problem: Problem) {
        self.report_as(problem, problem.text());
    }

    pub(crate) fn report_as(&self, problem: Problem, message: &str) {
        match self {
            Self::Local(journal) => journal.report_as(problem, message),
            Self::Remote { rpc, .. } => {
                let code = problem.code().to_owned();
                let msg = message.to_owned();
                let rpc = Arc::clone(rpc);
                std::thread::spawn(move || {
                    let _ = rpc.call::<()>("record_journal", json!([code]));
                    let _ = rpc.call::<()>("push_memory_log", json!([code, msg]));
                });
            }
        }
    }

    pub(crate) fn record(&self, code: &'static str) {
        match self {
            Self::Local(journal) => journal.record(code),
            Self::Remote { rpc, .. } => {
                let rpc = Arc::clone(rpc);
                std::thread::spawn(move || {
                    let _ = rpc.call::<()>("record_journal", json!([code]));
                });
            }
        }
    }

    pub(crate) fn available(&self) -> bool {
        match self {
            Self::Local(journal) => journal.available(),
            Self::Remote { available, .. } => available.load(std::sync::atomic::Ordering::Relaxed),
        }
    }

    #[allow(dead_code)]
    pub(crate) fn push_local_note(&self, _level: MemLogLevel, _cat: MemLogCategory, _msg: &str) {}
}
