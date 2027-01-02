//! Opt-in, pure in-memory ring buffer for closed connection history.
//! Disabled by default so normal sessions spend zero extra memory or locks.
//! Automatically evicts expired entries by age and oldest entries on capacity.
use crate::model::{ConnectionRecord, ConnectionState, TransportProtocol};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use web_time::{Duration, Instant};

/// Hard memory ceiling (10 MiB), matching [`crate::mem_log::MAX_MEM_LOG_BYTES`].
pub const MAX_CONN_HISTORY_BYTES: usize = 10 * 1024 * 1024;
/// Hard entry cap so tiny records still stay bounded for UI rendering.
pub const MAX_CONN_HISTORY_ENTRIES: usize = 8_192;
/// Default age limit before finished records are swept automatically (5 min).
pub const DEFAULT_CONN_HISTORY_TTL_SECS: u64 = 300;
/// Allowed retention presets (seconds) exposed in the Connections UI.
pub const CONN_HISTORY_TTL_CHOICES: [u64; 4] = [60, 300, 900, 1800];
const ENTRY_OVERHEAD_BYTES: usize = 96;

/// One timestamped historical record inside [`ConnectionHistoryRing`].
#[derive(Debug, Clone)]
pub struct ConnectionHistoryEntry {
    pub seq: u64,
    pub recorded_at: Instant,
    pub record: ConnectionRecord,
    bytes: usize,
}

/// Read-only snapshot returned to the UI or diagnostics without disk I/O.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ConnectionHistorySnapshot {
    pub recording: bool,
    pub ttl_secs: u64,
    pub used_bytes: usize,
    pub max_bytes: usize,
    pub max_entries: usize,
    pub total_stored: usize,
    pub total_recorded: u64,
    pub evicted_count: u64,
    pub entries: Vec<ConnectionRecord>,
}

struct Inner {
    next_seq: u64,
    used_bytes: usize,
    total_recorded: u64,
    evicted_count: u64,
    entries: VecDeque<ConnectionHistoryEntry>,
}

impl Default for Inner {
    fn default() -> Self {
        Self {
            next_seq: 1,
            used_bytes: 0,
            total_recorded: 0,
            evicted_count: 0,
            entries: VecDeque::new(),
        }
    }
}

impl Inner {
    fn prune_expired(&mut self, now: Instant, ttl: Duration) {
        while let Some(front) = self.entries.front() {
            if now.saturating_duration_since(front.recorded_at) >= ttl {
                if let Some(old) = self.entries.pop_front() {
                    self.used_bytes = self.used_bytes.saturating_sub(old.bytes);
                    self.evicted_count = self.evicted_count.saturating_add(1);
                }
            } else {
                break;
            }
        }
    }

    fn trim_to_fit(&mut self, incoming: usize, max_bytes: usize, max_entries: usize) {
        while !self.entries.is_empty()
            && (self.entries.len() >= max_entries
                || self.used_bytes.saturating_add(incoming) > max_bytes)
        {
            if let Some(old) = self.entries.pop_front() {
                self.used_bytes = self.used_bytes.saturating_sub(old.bytes);
                self.evicted_count = self.evicted_count.saturating_add(1);
            }
        }
    }

    fn push_at(
        &mut self,
        record: ConnectionRecord,
        now: Instant,
        ttl: Duration,
        max_bytes: usize,
        max_entries: usize,
    ) {
        self.prune_expired(now, ttl);
        let bytes = approx_bytes(&record);
        self.trim_to_fit(bytes, max_bytes, max_entries);
        if bytes > max_bytes {
            self.evicted_count = self.evicted_count.saturating_add(1);
            return;
        }
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        self.used_bytes = self.used_bytes.saturating_add(bytes);
        self.total_recorded = self.total_recorded.saturating_add(1);
        self.entries.push_back(ConnectionHistoryEntry {
            seq,
            recorded_at: now,
            record,
            bytes,
        });
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.entries.shrink_to(64);
        self.used_bytes = 0;
    }
}

fn approx_bytes(record: &ConnectionRecord) -> usize {
    ENTRY_OVERHEAD_BYTES
        + record.process_name.len()
        + record.process_path.len()
        + record.src_addr.len()
        + record.dst_host.len()
        + record.rule_name.len()
        + record.action_label.len()
        + record.nic_name.len()
}

fn matches_query(record: &ConnectionRecord, terms: &[String]) -> bool {
    if terms.is_empty() {
        return true;
    }
    let ip = record.dst_ip.map(|ip| ip.to_string()).unwrap_or_default();
    let port = record.dst_port.to_string();
    let pid = record.pid.to_string();
    terms.iter().any(|term| {
        if let Ok(number) = term.parse::<u32>() {
            if record.pid == number || u32::from(record.dst_port) == number {
                return true;
            }
        }
        record.process_name.to_lowercase().contains(term)
            || record.dst_host.to_lowercase().contains(term)
            || ip.contains(term)
            || port.contains(term)
            || pid == *term
            || record.protocol.label().to_lowercase().contains(term)
            || record.rule_name.to_lowercase().contains(term)
            || record.action_label.to_lowercase().contains(term)
    })
}

/// Thread-safe, opt-in pure-RAM ring buffer for finished connections.
pub struct ConnectionHistoryRing {
    recording: AtomicBool,
    ttl_secs: AtomicU64,
    max_bytes: usize,
    max_entries: usize,
    inner: Mutex<Inner>,
}

impl Default for ConnectionHistoryRing {
    fn default() -> Self {
        Self::with_limits(
            MAX_CONN_HISTORY_BYTES,
            MAX_CONN_HISTORY_ENTRIES,
            DEFAULT_CONN_HISTORY_TTL_SECS,
        )
    }
}

impl ConnectionHistoryRing {
    /// Creates an empty, disabled history store bounded by bytes, count and TTL.
    pub fn with_limits(max_bytes: usize, max_entries: usize, ttl_secs: u64) -> Self {
        Self {
            recording: AtomicBool::new(false),
            ttl_secs: AtomicU64::new(ttl_secs.max(1)),
            max_bytes: max_bytes.max(1024),
            max_entries: max_entries.max(1),
            inner: Mutex::new(Inner::default()),
        }
    }

    pub fn is_recording(&self) -> bool {
        self.recording.load(Ordering::Relaxed)
    }

    pub fn set_recording(&self, enabled: bool) {
        self.recording.store(enabled, Ordering::Relaxed);
    }

    pub fn ttl_secs(&self) -> u64 {
        self.ttl_secs.load(Ordering::Relaxed)
    }

    pub fn set_ttl_secs(&self, secs: u64) {
        let clamped = secs.max(1);
        self.ttl_secs.store(clamped, Ordering::Relaxed);
        self.inner
            .lock()
            .prune_expired(Instant::now(), Duration::from_secs(clamped));
    }

    /// Records a finished connection only when recording is enabled.
    pub fn record(&self, record: ConnectionRecord) {
        if !self.is_recording() {
            return;
        }
        let ttl = Duration::from_secs(self.ttl_secs());
        self.inner.lock().push_at(
            record,
            Instant::now(),
            ttl,
            self.max_bytes,
            self.max_entries,
        );
    }

    /// Sweeps expired entries without returning records.
    pub fn prune(&self) {
        let ttl = Duration::from_secs(self.ttl_secs());
        self.inner.lock().prune_expired(Instant::now(), ttl);
    }

    /// Clears all buffered history records and releases excess capacity.
    pub fn clear(&self) {
        self.inner.lock().clear();
    }

    /// Cheap change fingerprint `(total_recorded, evicted_count, used_bytes)`.
    pub fn version(&self) -> (u64, u64, usize) {
        let inner = self.inner.lock();
        (inner.total_recorded, inner.evicted_count, inner.used_bytes)
    }

    /// Returns newest-first matching entries after sweeping expired ones.
    /// `query` accepts `|`-separated case-insensitive terms.
    pub fn snapshot(
        &self,
        query: &str,
        state_filter: Option<ConnectionState>,
        proto_filter: Option<TransportProtocol>,
        limit: usize,
    ) -> ConnectionHistorySnapshot {
        let ttl_secs = self.ttl_secs();
        let terms: Vec<String> = query
            .split('|')
            .map(|t| t.trim().to_lowercase())
            .filter(|t| !t.is_empty())
            .collect();
        let now = Instant::now();
        let mut inner = self.inner.lock();
        inner.prune_expired(now, Duration::from_secs(ttl_secs));
        let entries = inner
            .entries
            .iter()
            .rev()
            .filter(|entry| state_filter.is_none_or(|s| entry.record.state == s))
            .filter(|entry| proto_filter.is_none_or(|p| entry.record.protocol == p))
            .filter(|entry| matches_query(&entry.record, &terms))
            .take(limit)
            .map(|entry| entry.record.clone())
            .collect();
        ConnectionHistorySnapshot {
            recording: self.is_recording(),
            ttl_secs,
            used_bytes: inner.used_bytes,
            max_bytes: self.max_bytes,
            max_entries: self.max_entries,
            total_stored: inner.entries.len(),
            total_recorded: inner.total_recorded,
            evicted_count: inner.evicted_count,
            entries,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::EngineMode;

    fn sample(id: u64, process: &str, host: &str, port: u16) -> ConnectionRecord {
        ConnectionRecord {
            id,
            timestamp_ms: id * 1000,
            pid: id as u32 * 10,
            process_name: process.into(),
            process_path: String::new(),
            protocol: if id.is_multiple_of(2) {
                TransportProtocol::Udp
            } else {
                TransportProtocol::Tcp
            },
            is_ipv6: false,
            src_addr: String::new(),
            dst_host: host.into(),
            dst_ip: None,
            dst_port: port,
            rule_name: "rule".into(),
            rule_source: crate::RuleSource::User,
            action_label: "proxy".into(),
            engine_used: EngineMode::MixedInbound,
            nic_name: String::new(),
            up_bytes: 10,
            down_bytes: 20,
            rtt_ms: 1,
            lifetime_ms: 50,
            state: ConnectionState::Closed,
            failure: None,
        }
    }

    #[test]
    fn disabled_by_default_and_never_allocates_until_enabled() {
        let ring = ConnectionHistoryRing::default();
        assert!(!ring.is_recording());
        ring.record(sample(1, "app.exe", "example.test", 443));
        let snap = ring.snapshot("", None, None, 100);
        assert!(snap.entries.is_empty());
        assert_eq!(snap.total_recorded, 0);

        ring.set_recording(true);
        ring.record(sample(2, "app.exe", "example.test", 443));
        let snap = ring.snapshot("", None, None, 100);
        assert_eq!(snap.entries.len(), 1);
        assert_eq!(snap.entries[0].id, 2);
    }

    #[test]
    fn evicts_oldest_on_entry_cap_and_sweeps_expired_records() {
        let ring = ConnectionHistoryRing::with_limits(10 * 1024, 3, 60);
        let t0 = Instant::now();
        {
            let mut inner = ring.inner.lock();
            for i in 1..=5 {
                inner.push_at(
                    sample(i, "app.exe", "h.test", 443),
                    t0,
                    Duration::from_secs(60),
                    10 * 1024,
                    3,
                );
            }
            assert_eq!(inner.entries.len(), 3);
            assert_eq!(inner.evicted_count, 2);
            assert_eq!(inner.entries.front().unwrap().record.id, 3);
            inner.push_at(
                sample(6, "new.exe", "fresh.test", 80),
                t0 + Duration::from_secs(61),
                Duration::from_secs(60),
                10 * 1024,
                3,
            );
            assert_eq!(inner.entries.len(), 1);
            assert_eq!(inner.entries[0].record.id, 6);
            assert_eq!(inner.evicted_count, 5);
        }
        ring.clear();
        assert_eq!(ring.snapshot("", None, None, 10).total_stored, 0);
        assert_eq!(ring.inner.lock().used_bytes, 0);
    }

    #[test]
    fn evicts_oldest_on_byte_cap_and_filters_with_or_search() {
        let ring = ConnectionHistoryRing::with_limits(1024, 100, 300);
        ring.set_recording(true);
        for i in 1..=20 {
            ring.record(sample(i, &format!("p{i}.exe"), &"x".repeat(40), 443));
        }
        let snap = ring.snapshot("", None, None, 100);
        assert!(snap.used_bytes <= 1024);
        assert!(snap.evicted_count > 0);
        assert_eq!(snap.entries[0].id, 20);

        let hit = ring.snapshot("p19 | p20", None, Some(TransportProtocol::Udp), 10);
        assert_eq!(hit.entries.len(), 1);
        assert_eq!(hit.entries[0].id, 20);
    }
}
