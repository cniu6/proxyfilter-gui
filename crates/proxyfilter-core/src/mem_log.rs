//! Pure in-memory bounded ring buffer (~10 MiB cap, auto-clear on overflow).
//! Never writes to disk so runtime diagnostics stay zero-overhead.
pub mod analysis;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use web_time::{SystemTime, UNIX_EPOCH};

/// Hard memory ceiling (10 MiB). Reaching this automatically clears buffered logs.
pub const MAX_MEM_LOG_BYTES: usize = 10 * 1024 * 1024;
const ENTRY_OVERHEAD_BYTES: usize = 64;
const MAX_TARGET_BYTES: usize = 128;
const MAX_MSG_BYTES: usize = 1024;
/// How long [`MemoryLogRing::push_once`] treats an identical entry as the same event.
const REPEAT_WINDOW_MS: u64 = 2000;
/// [`MemoryLogRing::push_sampled`] writes one entry per group in this window.
const SAMPLE_WINDOW_MS: u64 = 10 * 60 * 1000;
const MAX_SAMPLE_GROUPS: usize = 512;
pub(crate) const FOLDED_PREFIX: &str = "（此前另有 ";
pub(crate) const FOLDED_MID: &str = " 条同类未记录";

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

/// Incremental log entries newer than a caller's last seen sequence number,
/// ordered newest-first like [`MemoryLogSnapshot`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MemoryLogDelta {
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
    /// The last `seq` issued before [`MemoryLogRing::clear`]. A mirror that
    /// read up to there still holds what was cleared.
    cleared_through: u64,
    /// Per group of [`MemoryLogRing::push_sampled`]: when it last wrote, and
    /// how many it has left out since.
    samples: HashMap<String, (u64, u64)>,
}

impl Default for Inner {
    fn default() -> Self {
        Self {
            next_seq: 1,
            used_bytes: 0,
            auto_clear_count: 0,
            total_recorded: 0,
            entries: VecDeque::new(),
            cleared_through: 0,
            samples: HashMap::new(),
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
        self.append(level, category, target.as_ref(), message.as_ref(), None);
    }

    /// [`Self::push`], unless the same entry arrived in the last two seconds:
    /// one failure is often reported by both the runtime and the window.
    pub fn push_once(
        &self,
        level: MemLogLevel,
        category: MemLogCategory,
        target: impl AsRef<str>,
        message: impl AsRef<str>,
    ) {
        let window = Some(REPEAT_WINDOW_MS);
        self.append(level, category, target.as_ref(), message.as_ref(), window);
    }

    /// [`Self::push`] for a failure that repeats endlessly and needs no action:
    /// one entry per `target` in ten minutes, and the next one says how many
    /// were left out.
    pub fn push_sampled(
        &self,
        level: MemLogLevel,
        category: MemLogCategory,
        target: impl AsRef<str>,
        message: impl AsRef<str>,
    ) {
        let target = target.as_ref();
        self.push_sampled_within(level, category, target, target, message, SAMPLE_WINDOW_MS);
    }

    /// [`Self::push`] with caller-chosen sampling key and window in milliseconds.
    /// Keeps the displayed `target` clean while folding bursts of the same
    /// event class, reporting the skipped count on the next emitted entry.
    pub fn push_sampled_within(
        &self,
        level: MemLogLevel,
        category: MemLogCategory,
        group_key: impl AsRef<str>,
        target: impl AsRef<str>,
        message: impl AsRef<str>,
        window_ms: u64,
    ) {
        let now = now_ms();
        let group_key = group_key.as_ref();
        let skipped = {
            let mut inner = self.inner.lock();
            if let Some((last, skipped)) = inner.samples.get_mut(group_key) {
                if now.saturating_sub(*last) < window_ms {
                    *skipped += 1;
                    return;
                }
            }
            if !inner.samples.contains_key(group_key) && inner.samples.len() >= MAX_SAMPLE_GROUPS {
                inner
                    .samples
                    .retain(|_, (last, _)| now.saturating_sub(*last) < window_ms);
                if inner.samples.len() >= MAX_SAMPLE_GROUPS {
                    if let Some(oldest) = inner
                        .samples
                        .iter()
                        .min_by_key(|(_, (last, _))| *last)
                        .map(|(k, _)| k.clone())
                    {
                        inner.samples.remove(&oldest);
                    }
                }
            }
            inner
                .samples
                .insert(group_key.to_owned(), (now, 0))
                .map_or(0, |(_, skipped)| skipped)
        };
        let message = match skipped {
            0 => message.as_ref().to_string(),
            n => format!(
                "{}{FOLDED_PREFIX}{n}{FOLDED_MID} / {n} similar entries left out）",
                message.as_ref()
            ),
        };
        self.push(level, category, target, message);
    }

    fn append(
        &self,
        level: MemLogLevel,
        category: MemLogCategory,
        target: &str,
        message: &str,
        repeat_window_ms: Option<u64>,
    ) {
        let target = sanitize_bounded(target, MAX_TARGET_BYTES);
        let msg_cap = self
            .max_bytes
            .saturating_sub(ENTRY_OVERHEAD_BYTES + target.len())
            .min(MAX_MSG_BYTES);
        let message = sanitize_bounded(message, msg_cap);
        let entry_bytes = ENTRY_OVERHEAD_BYTES + target.len() + message.len();
        let timestamp_ms = now_ms();

        let mut inner = self.inner.lock();
        if let Some(window) = repeat_window_ms {
            let repeated = inner
                .entries
                .iter()
                .rev()
                .take_while(|e| timestamp_ms.saturating_sub(e.timestamp_ms) < window)
                .any(|e| {
                    e.level == level
                        && e.category == category
                        && e.target == target
                        && e.message == message
                });
            if repeated {
                return;
            }
        }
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

    /// Apply an incremental newest-first delta on top of the mirrored buffer,
    /// keeping at most `max_kept` newest entries.
    pub fn apply_delta(&self, delta: MemoryLogDelta, max_kept: usize) {
        let mut inner = self.inner.lock();
        inner.used_bytes = delta.used_bytes;
        inner.auto_clear_count = delta.auto_clear_count;
        inner.total_recorded = delta.total_recorded;
        let mut latest_seq = inner.entries.back().map_or(0, |entry| entry.seq);
        for entry in delta.entries.into_iter().rev() {
            if entry.seq <= latest_seq {
                continue;
            }
            latest_seq = entry.seq;
            inner.entries.push_back(entry);
        }
        while inner.entries.len() > max_kept {
            inner.entries.pop_front();
        }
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
        // Not counted in `auto_clear_count`: the page shows that number.
        inner.cleared_through = inner.next_seq.wrapping_sub(1);
        inner.samples.clear();
    }

    pub fn used_bytes(&self) -> usize {
        self.inner.lock().used_bytes
    }

    /// Sequence number of the newest entry currently retained, or `0` if empty.
    pub fn latest_seq(&self) -> u64 {
        self.inner
            .lock()
            .entries
            .back()
            .map_or(0, |entry| entry.seq)
    }

    /// Cheap change fingerprint `(total_recorded, auto_clear_count, used_bytes)`
    /// so mirrors skip resending unchanged log buffers.
    pub fn version(&self) -> (u64, u64, usize) {
        let inner = self.inner.lock();
        (
            inner.total_recorded,
            inner.auto_clear_count,
            inner.used_bytes,
        )
    }

    /// Compute an incremental update since `since_seq`, or fall back to a full
    /// snapshot (`Some(Err(..))`) after a clear, wrap, or burst exceeding `limit`.
    /// Returns `None` when the buffer matches `(known_clears, known_used, since_seq)`.
    pub fn delta_since(
        &self,
        since_seq: u64,
        known_clears: u64,
        known_used: usize,
        limit: usize,
    ) -> Option<Result<MemoryLogDelta, MemoryLogSnapshot>> {
        let inner = self.inner.lock();
        let newest_seq = inner.entries.back().map_or(0, |entry| entry.seq);
        if inner.auto_clear_count == known_clears
            && inner.used_bytes == known_used
            && newest_seq == since_seq
        {
            return None;
        }
        let full = || MemoryLogSnapshot {
            used_bytes: inner.used_bytes,
            max_bytes: self.max_bytes,
            auto_clear_count: inner.auto_clear_count,
            total_recorded: inner.total_recorded,
            entries: inner.entries.iter().rev().take(limit).cloned().collect(),
        };
        if since_seq == 0
            || since_seq <= inner.cleared_through
            || inner.auto_clear_count != known_clears
            || inner.used_bytes < known_used
            || newest_seq < since_seq
        {
            return Some(Err(full()));
        }
        let mut entries = Vec::new();
        for entry in inner.entries.iter().rev() {
            if entry.seq <= since_seq {
                break;
            }
            if entries.len() >= limit {
                return Some(Err(full()));
            }
            entries.push(entry.clone());
        }
        Some(Ok(MemoryLogDelta {
            used_bytes: inner.used_bytes,
            max_bytes: self.max_bytes,
            auto_clear_count: inner.auto_clear_count,
            total_recorded: inner.total_recorded,
            entries,
        }))
    }

    /// Returns newest-first matching log entries without blocking callers on disk I/O.
    pub fn snapshot(
        &self,
        query: &str,
        category: Option<MemLogCategory>,
        limit: usize,
    ) -> MemoryLogSnapshot {
        self.snapshot_upto(query, category, limit, None)
    }

    /// [`Self::snapshot`] without entries after number `upto`, so a list can
    /// stay still while lines are picked on it.
    pub fn snapshot_upto(
        &self,
        query: &str,
        category: Option<MemLogCategory>,
        limit: usize,
        upto: Option<u64>,
    ) -> MemoryLogSnapshot {
        let needle = query.trim().to_ascii_lowercase();
        let inner = self.inner.lock();
        let entries = inner
            .entries
            .iter()
            .rev()
            .filter(|entry| upto.is_none_or(|last| entry.seq <= last))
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

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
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
    fn push_once_drops_only_an_immediate_repeat() {
        let ring = MemoryLogRing::default();
        let (level, category) = (MemLogLevel::Error, MemLogCategory::Error);
        ring.push_once(level, category, "PF5403", "limited");
        ring.push_once(level, category, "PF5402", "offline");
        ring.push_once(level, category, "PF5403", "limited");
        assert_eq!(ring.snapshot("", None, 10).total_recorded, 2);
        // An older entry is a new event.
        ring.inner.lock().entries[0].timestamp_ms -= REPEAT_WINDOW_MS;
        ring.inner.lock().entries[1].timestamp_ms -= REPEAT_WINDOW_MS;
        ring.push_once(level, category, "PF5403", "limited");
        assert_eq!(ring.snapshot("", None, 10).total_recorded, 3);
    }

    #[test]
    fn sampled_entries_appear_once_per_window_with_a_count() {
        let ring = MemoryLogRing::default();
        let (level, category) = (MemLogLevel::Error, MemLogCategory::Error);
        for i in 0..5 {
            ring.push_sampled(level, category, "svchost.exe", format!("peer {i}"));
        }
        ring.push_sampled(level, category, "other.exe", "peer");
        assert_eq!(ring.snapshot("", None, 10).total_recorded, 2);
        ring.inner.lock().samples.get_mut("svchost.exe").unwrap().0 -= SAMPLE_WINDOW_MS;
        ring.push_sampled(level, category, "svchost.exe", "peer again");
        let newest = &ring.snapshot("", None, 1).entries[0].message;
        assert!(newest.contains("4 similar entries left out"), "{newest}");
    }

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
    fn a_held_snapshot_leaves_out_newer_entries() {
        let ring = MemoryLogRing::default();
        let (level, category) = (MemLogLevel::Info, MemLogCategory::Engine);
        ring.push(level, category, "a", "first");
        ring.push(level, category, "b", "second");
        let held = ring.snapshot("", None, 10).entries[0].seq;
        ring.push(level, category, "c", "third");
        let targets: Vec<_> = ring
            .snapshot_upto("", None, 10, Some(held))
            .entries
            .into_iter()
            .map(|entry| entry.target)
            .collect();
        assert_eq!(targets, ["b", "a"]);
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

    #[test]
    fn delta_since_tracks_appends_and_falls_back_on_reset_or_overflow() {
        let source = MemoryLogRing::default();
        let mirror = MemoryLogRing::default();
        source.push(MemLogLevel::Info, MemLogCategory::Engine, "a", "one");
        source.push(MemLogLevel::Info, MemLogCategory::Engine, "b", "two");
        let initial = source.snapshot("", None, 10);
        let (clears, used) = (initial.auto_clear_count, initial.used_bytes);
        mirror.mirror(initial);
        let since = mirror.latest_seq();
        assert_eq!(since, 2);
        assert!(source.delta_since(since, clears, used, 10).is_none());

        source.push(MemLogLevel::Warn, MemLogCategory::Bypass, "c", "three");
        let delta = source
            .delta_since(since, clears, used, 10)
            .expect("new entry")
            .expect("incremental delta");
        assert_eq!(delta.entries.len(), 1);
        assert_eq!(delta.entries[0].target, "c");
        let (clears, used) = (delta.auto_clear_count, delta.used_bytes);
        mirror.apply_delta(delta, 2);
        let seen: Vec<_> = mirror
            .snapshot("", None, 10)
            .entries
            .into_iter()
            .map(|e| e.target)
            .collect();
        assert_eq!(seen, ["c", "b"]);

        // Overflow falls back to full snapshot.
        let since = source.latest_seq();
        source.push(MemLogLevel::Info, MemLogCategory::Engine, "d", "four");
        source.push(MemLogLevel::Info, MemLogCategory::Engine, "e", "five");
        assert!(source.delta_since(since, clears, used, 1).unwrap().is_err());

        // Manual clear falls back to full snapshot even after new writes surpass known_used.
        let since = source.latest_seq();
        let (_, clears, used) = source.version();
        source.clear();
        assert!(source
            .delta_since(since, clears, used, 10)
            .unwrap()
            .is_err());
        for i in 0..8 {
            source.push(
                MemLogLevel::Info,
                MemLogCategory::Engine,
                format!("after-{i}"),
                "0123456789abcdef0123456789abcdef",
            );
        }
        assert!(source.used_bytes() >= used);
        assert!(source
            .delta_since(since, clears, used, 10)
            .unwrap()
            .is_err());
        // The user's clear is not shown as an automatic one.
        assert_eq!(source.version().1, clears);
    }

    #[test]
    fn push_sampled_evicts_expired_or_oldest_instead_of_clearing_all() {
        let ring = MemoryLogRing::default();
        let (level, category) = (MemLogLevel::Error, MemLogCategory::Error);
        let now = now_ms();
        {
            let mut inner = ring.inner.lock();
            for i in 0..MAX_SAMPLE_GROUPS {
                inner
                    .samples
                    .insert(format!("g-{i}"), (now.saturating_sub(1000) + i as u64, 5));
            }
            // Mark g-0 as expired and g-1 as active oldest.
            inner
                .samples
                .insert("g-0".into(), (now.saturating_sub(SAMPLE_WINDOW_MS), 1));
        }
        ring.push_sampled(level, category, "new-expired-evict", "msg");
        {
            let inner = ring.inner.lock();
            assert!(!inner.samples.contains_key("g-0"));
            assert!(inner.samples.contains_key("g-1"));
            assert_eq!(inner.samples.get("g-2").map(|v| v.1), Some(5));
        }
        // Now all groups are fresh: inserting one more evicts only the oldest (g-1).
        ring.push_sampled(level, category, "new-oldest-evict", "msg");
        {
            let inner = ring.inner.lock();
            assert!(!inner.samples.contains_key("g-1"));
            assert!(inner.samples.contains_key("g-2"));
            assert!(inner.samples.contains_key("new-oldest-evict"));
        }
    }

    #[test]
    fn apply_delta_skips_entries_not_newer_than_latest_seq() {
        let mirror = MemoryLogRing::default();
        mirror.push(MemLogLevel::Info, MemLogCategory::Engine, "a", "one");
        mirror.push(MemLogLevel::Info, MemLogCategory::Engine, "b", "two");
        let make = |seq, target: &str| MemoryLogEntry {
            seq,
            timestamp_ms: 0,
            level: MemLogLevel::Info,
            category: MemLogCategory::Engine,
            target: target.into(),
            message: target.into(),
        };
        mirror.apply_delta(
            MemoryLogDelta {
                used_bytes: 100,
                max_bytes: MAX_MEM_LOG_BYTES,
                auto_clear_count: 0,
                total_recorded: 4,
                entries: vec![make(3, "c-dup"), make(3, "c"), make(2, "b-dup")],
            },
            10,
        );
        let targets: Vec<_> = mirror
            .snapshot("", None, 10)
            .entries
            .into_iter()
            .map(|e| e.target)
            .collect();
        assert_eq!(targets, ["c", "b", "a"]);
    }

    #[test]
    fn push_sampled_within_groups_by_custom_key_and_preserves_target() {
        let ring = MemoryLogRing::default();
        let (level, category) = (MemLogLevel::Warn, MemLogCategory::Bypass);
        for i in 0..4 {
            ring.push_sampled_within(
                level,
                category,
                "dns-guard:app:loop",
                "dns-guard",
                format!("blocked {i}"),
                30_000,
            );
        }
        ring.push_sampled_within(
            level,
            category,
            "dns-guard:other:loop",
            "dns-guard",
            "blocked other",
            30_000,
        );
        let snap = ring.snapshot("", None, 10);
        assert_eq!(snap.total_recorded, 2);
        assert!(snap.entries.iter().all(|e| e.target == "dns-guard"));
        ring.inner
            .lock()
            .samples
            .get_mut("dns-guard:app:loop")
            .unwrap()
            .0 -= 30_000;
        ring.push_sampled_within(
            level,
            category,
            "dns-guard:app:loop",
            "dns-guard",
            "blocked again",
            30_000,
        );
        let newest = &ring.snapshot("", None, 1).entries[0];
        assert_eq!(newest.target, "dns-guard");
        assert!(newest.message.contains("3 similar entries left out"));
    }
}
