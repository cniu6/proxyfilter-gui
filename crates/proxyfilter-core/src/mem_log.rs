//! Pure in-memory bounded ring buffer (~10 MiB cap, auto-clear on overflow).
//! Never writes to disk so runtime diagnostics stay zero-overhead.
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use web_time::{SystemTime, UNIX_EPOCH};

/// Hard memory ceiling (10 MiB). Reaching this automatically clears buffered logs.
pub const MAX_MEM_LOG_BYTES: usize = 10 * 1024 * 1024;
const ENTRY_OVERHEAD_BYTES: usize = 64;
const MAX_TARGET_BYTES: usize = 128;
const MAX_MSG_BYTES: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MemLogLevel {
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MemLogCategory {
    Connection,
    Bypass,
    Engine,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryLogEntry {
    pub seq: u64,
    pub timestamp_ms: u64,
    pub level: MemLogLevel,
    pub category: MemLogCategory,
    pub target: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MemoryLogSnapshot {
    pub used_bytes: usize,
    pub max_bytes: usize,
    pub auto_clear_count: u64,
    pub total_recorded: u64,
    pub entries: Vec<MemoryLogEntry>,
}

struct Inner {
    next_seq: u64,
    used_bytes: usize,
    auto_clear_count: u64,
    total_recorded: u64,
    entries: VecDeque<MemoryLogEntry>,
}

impl Default for Inner {
    fn default() -> Self {
        Self {
            next_seq: 1,
            used_bytes: 0,
            auto_clear_count: 0,
            total_recorded: 0,
            entries: VecDeque::new(),
        }
    }
}

/// Thread-safe, pure-RAM live log store bounded strictly by `max_bytes`.
pub struct MemoryLogRing {
    max_bytes: usize,
    inner: Mutex<Inner>,
}

impl Default for MemoryLogRing {
    fn default() -> Self {
        Self::with_capacity(MAX_MEM_LOG_BYTES)
    }
}

impl MemoryLogRing {
    pub fn with_capacity(max_bytes: usize) -> Self {
        Self {
            max_bytes: max_bytes.max(1024),
            inner: Mutex::new(Inner::default()),
        }
    }

    pub fn push(
        &self,
        level: MemLogLevel,
        category: MemLogCategory,
        target: impl AsRef<str>,
        message: impl AsRef<str>,
    ) {
        let target = sanitize_bounded(target.as_ref(), MAX_TARGET_BYTES);
        let msg_cap = self
            .max_bytes
            .saturating_sub(ENTRY_OVERHEAD_BYTES + target.len())
            .min(MAX_MSG_BYTES);
        let message = sanitize_bounded(message.as_ref(), msg_cap);
        let entry_bytes = ENTRY_OVERHEAD_BYTES + target.len() + message.len();
        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;

        let mut inner = self.inner.lock();
        if !inner.entries.is_empty()
            && inner.used_bytes.saturating_add(entry_bytes) > self.max_bytes
        {
            inner.entries.clear();
            inner.entries.shrink_to(64);
            inner.used_bytes = 0;
            inner.auto_clear_count = inner.auto_clear_count.saturating_add(1);
        }
        let seq = inner.next_seq;
        inner.next_seq = inner.next_seq.wrapping_add(1);
        inner.used_bytes = inner.used_bytes.saturating_add(entry_bytes);
        inner.total_recorded = inner.total_recorded.saturating_add(1);
        inner.entries.push_back(MemoryLogEntry {
            seq,
            timestamp_ms,
            level,
            category,
            target,
            message,
        });
    }

    /// Show another process's log: `newest_first` as [`Self::snapshot`]
    /// returns it. Used by the web console's page.
    pub fn mirror(&self, other: MemoryLogSnapshot) {
        let mut inner = self.inner.lock();
        inner.used_bytes = other.used_bytes;
        inner.auto_clear_count = other.auto_clear_count;
        inner.total_recorded = other.total_recorded;
        inner.entries = other.entries.into_iter().rev().collect();
        inner.next_seq = inner
            .entries
            .back()
            .map_or(1, |entry| entry.seq.wrapping_add(1));
    }

    pub fn clear(&self) {
        let mut inner = self.inner.lock();
        inner.entries.clear();
        inner.entries.shrink_to(64);
        inner.used_bytes = 0;
    }

    pub fn used_bytes(&self) -> usize {
        self.inner.lock().used_bytes
    }

    /// Returns newest-first matching log entries without blocking callers on disk I/O.
    pub fn snapshot(
        &self,
        query: &str,
        category: Option<MemLogCategory>,
        limit: usize,
    ) -> MemoryLogSnapshot {
        let needle = query.trim().to_ascii_lowercase();
        let inner = self.inner.lock();
        let entries = inner
            .entries
            .iter()
            .rev()
            .filter(|entry| category.is_none_or(|c| entry.category == c))
            .filter(|entry| {
                needle.is_empty()
                    || entry.target.to_ascii_lowercase().contains(&needle)
                    || entry.message.to_ascii_lowercase().contains(&needle)
            })
            .take(limit)
            .cloned()
            .collect();
        MemoryLogSnapshot {
            used_bytes: inner.used_bytes,
            max_bytes: self.max_bytes,
            auto_clear_count: inner.auto_clear_count,
            total_recorded: inner.total_recorded,
            entries,
        }
    }
}

fn sanitize_bounded(raw: &str, max_bytes: usize) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        let ch = if ch.is_control() { ' ' } else { ch };
        if out.len() + ch.len_utf8() > max_bytes {
            break;
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_auto_clears_when_reaching_byte_cap_and_filters_search() {
        let ring = MemoryLogRing::with_capacity(1024);
        for i in 0..30 {
            ring.push(
                MemLogLevel::Info,
                if i % 2 == 0 {
                    MemLogCategory::Connection
                } else {
                    MemLogCategory::Bypass
                },
                format!("proc-{i}.exe"),
                "0123456789abcdef0123456789abcdef",
            );
        }
        let snap = ring.snapshot("proc-", None, 100);
        assert!(snap.auto_clear_count >= 1);
        assert!(snap.used_bytes <= 1024);
        assert_eq!(snap.total_recorded, 30);

        let bypass = ring.snapshot("", Some(MemLogCategory::Bypass), 100);
        assert!(bypass
            .entries
            .iter()
            .all(|e| e.category == MemLogCategory::Bypass));

        ring.clear();
        assert_eq!(ring.used_bytes(), 0);
        assert!(ring.snapshot("", None, 10).entries.is_empty());
    }

    #[test]
    fn max_sized_entry_on_min_capacity_ring_stays_within_cap_without_spurious_clear() {
        let ring = MemoryLogRing::with_capacity(1024);
        ring.push(
            MemLogLevel::Error,
            MemLogCategory::Error,
            "t".repeat(200),
            "m".repeat(1200),
        );
        let snap = ring.snapshot("", None, 10);
        assert_eq!(snap.auto_clear_count, 0);
        assert!(snap.used_bytes <= snap.max_bytes);
        assert_eq!(snap.entries.len(), 1);
    }
}
