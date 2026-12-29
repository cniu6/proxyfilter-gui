//! Two-tier adaptive TCP staging buffer for the `smoltcp` TUN bridge.
//!
//! - Tier 1 lives inside `smoltcp::socket::tcp::Socket` as compact, fixed-size
//!   ring buffers (default 16 KiB/direction in `Adaptive`, 64 KiB with jumbo frames, 8 KiB in `LowMemory`).
//! - Tier 2 ([`AdaptiveStagingBuffer`]) starts at 0 bytes, doubles smoothly up
//!   to `max_bytes` under sustained throughput (never dropping a byte; TCP
//!   backpressure kicks in once `max_bytes` is reached), and halves/releases
//!   back to 0 bytes after `idle_shrink` of quiet time.
use proxyfilter_core::tun_tuning::TunBufferConfig;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Pre-resolved byte bounds for hot-path TUN loops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedTunBuffer {
    pub ring_bytes: usize,
    pub min_bytes: usize,
    pub max_bytes: usize,
    pub idle_shrink: Duration,
    pub tcp_nodelay: bool,
}

impl ResolvedTunBuffer {
    /// The bounds `cfg` gives on an adapter with this MTU.
    pub fn new(cfg: &TunBufferConfig, mtu: u16) -> Self {
        let (ring_bytes, min_bytes, max_bytes, idle_shrink) = cfg.effective_params_at(mtu);
        Self {
            ring_bytes,
            min_bytes,
            max_bytes,
            idle_shrink,
            tcp_nodelay: cfg.tcp_nodelay,
        }
    }
}

impl Default for ResolvedTunBuffer {
    fn default() -> Self {
        Self::new(&TunBufferConfig::default(), 1500)
    }
}

/// Snapshot of TUN TCP buffer usage and dynamic resizing activity.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TunBufferStats {
    pub active_tcp_flows: usize,
    pub ring_bytes_total: usize,
    pub staging_bytes_allocated: usize,
    pub staging_bytes_buffered: usize,
    pub grow_events: u64,
    pub shrink_events: u64,
}

/// Elastic, lossless FIFO staging queue between an upstream Tokio task and `smoltcp` TX.
pub(super) struct AdaptiveStagingBuffer {
    buf: VecDeque<u8>,
    target_cap: usize,
    last_active: Instant,
    last_resize: Instant,
    low_water_since: Option<Instant>,
    pub grow_events: u64,
    pub shrink_events: u64,
}

impl AdaptiveStagingBuffer {
    /// Start completely empty with zero heap allocation.
    pub fn new(now: Instant) -> Self {
        Self {
            buf: VecDeque::new(),
            target_cap: 0,
            last_active: now,
            last_resize: now,
            low_water_since: None,
            grow_events: 0,
            shrink_events: 0,
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.buf.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    #[inline]
    pub fn capacity(&self) -> usize {
        self.buf.capacity()
    }

    /// Whether the staging queue can accept at least one more chunk without
    /// exceeding `cfg.max_bytes`. Returning `false` leaves the chunk in the
    /// bounded Tokio channel so backpressure flows naturally to the upstream.
    #[inline]
    pub fn can_accept(&self, cfg: &ResolvedTunBuffer) -> bool {
        self.buf.len() < cfg.max_bytes
    }

    /// Append all bytes of `chunk` losslessly, expanding `target_cap` dynamically
    /// toward `cfg.max_bytes` as demand rises. Never drops or truncates data.
    pub fn push(&mut self, chunk: &[u8], cfg: &ResolvedTunBuffer, now: Instant) {
        if chunk.is_empty() {
            return;
        }
        let needed = self.buf.len().saturating_add(chunk.len());
        let old_target = self.target_cap;
        if needed > self.target_cap {
            let mut next = if self.target_cap == 0 {
                cfg.min_bytes
            } else {
                self.target_cap.saturating_mul(2)
            };
            while next < needed && next < cfg.max_bytes {
                next = next.saturating_mul(2);
            }
            // Allow one in-flight chunk above max_bytes so `push` stays 100% lossless
            // after `can_accept` returned true; `can_accept` then pauses further reads.
            self.target_cap = next.max(needed);
            if self.target_cap > cfg.max_bytes && needed <= cfg.max_bytes {
                self.target_cap = cfg.max_bytes;
            }
            if self.buf.capacity() < self.target_cap {
                self.buf
                    .reserve_exact(self.target_cap.saturating_sub(self.buf.len()));
            }
            if self.target_cap > old_target {
                self.grow_events = self.grow_events.saturating_add(1);
                self.last_resize = now;
            }
        }
        self.buf.extend(chunk);
        self.last_active = now;
        if self.buf.len() * 4 > self.target_cap {
            self.low_water_since = None;
        }
    }

    /// Borrow the front contiguous slice for zero-copy `smoltcp::send_slice`.
    #[inline]
    pub fn as_slices(&self) -> (&[u8], &[u8]) {
        self.buf.as_slices()
    }

    /// Remove `sent` bytes from the front after `smoltcp` accepted them.
    #[inline]
    pub fn drain_front(&mut self, sent: usize, now: Instant) {
        if sent == 0 {
            return;
        }
        let count = sent.min(self.buf.len());
        self.buf.drain(..count);
        self.last_active = now;
        if self.buf.len() * 4 <= self.capacity() && self.low_water_since.is_none() {
            self.low_water_since = Some(now);
        }
    }

    /// Periodically shrink or release idle memory without losing a single byte.
    /// Returns the number of bytes of backing capacity reclaimed.
    pub fn maybe_shrink(&mut self, cfg: &ResolvedTunBuffer, now: Instant) -> usize {
        let cap = self.buf.capacity();
        if cap == 0 {
            self.target_cap = 0;
            self.low_water_since = None;
            return 0;
        }
        if self.buf.is_empty() {
            if now.saturating_duration_since(self.last_active) >= cfg.idle_shrink {
                self.buf = VecDeque::new();
                self.target_cap = 0;
                self.low_water_since = None;
                self.last_resize = now;
                self.shrink_events = self.shrink_events.saturating_add(1);
                return cap;
            }
            return 0;
        }
        // Non-empty queue held far below capacity for an idle window: halve cleanly.
        if self.buf.len() * 4 > cap {
            self.low_water_since = None;
            return 0;
        }
        let since = *self.low_water_since.get_or_insert(now);
        if now.saturating_duration_since(since) < cfg.idle_shrink {
            return 0;
        }
        let halved = (self.target_cap / 2).max(cfg.min_bytes);
        let floor = self.buf.len().saturating_mul(2).max(cfg.min_bytes);
        let new_cap = halved.max(floor).min(cfg.max_bytes.max(self.buf.len()));
        if new_cap >= cap {
            self.low_water_since = Some(now);
            return 0;
        }
        let mut compacted = VecDeque::with_capacity(new_cap);
        let (a, b) = self.buf.as_slices();
        compacted.extend(a);
        compacted.extend(b);
        self.buf = compacted;
        let after = self.buf.capacity();
        if after < cap {
            self.target_cap = new_cap;
            self.last_resize = now;
            self.low_water_since = Some(now);
            self.shrink_events = self.shrink_events.saturating_add(1);
            cap - after
        } else {
            0
        }
    }
}

/// Adaptive read chunk size for copying from `smoltcp` RX without allocating
/// 16 KiB per tiny packet.
#[inline]
pub(super) fn adaptive_rx_read_len(pending_bytes: usize, max_scratch: usize) -> usize {
    if pending_bytes >= 16_384 {
        max_scratch
    } else if pending_bytes >= 4_096 {
        16_384.min(max_scratch)
    } else {
        4_096.min(max_scratch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_cfg() -> ResolvedTunBuffer {
        ResolvedTunBuffer {
            ring_bytes: 16 * 1024,
            min_bytes: 4 * 1024,
            max_bytes: 64 * 1024,
            idle_shrink: Duration::from_secs(2),
            tcp_nodelay: true,
        }
    }

    #[test]
    fn starts_zero_allocated_grows_on_demand_and_releases_when_idle() {
        let cfg = test_cfg();
        let t0 = Instant::now();
        let mut buf = AdaptiveStagingBuffer::new(t0);
        assert_eq!(buf.capacity(), 0);
        assert!(buf.is_empty());

        // First burst allocates only the floor (4 KiB), not the max (64 KiB).
        buf.push(&vec![0xAB; 512], &cfg, t0);
        assert!(buf.capacity() >= 4 * 1024);
        assert!(buf.capacity() < cfg.max_bytes);
        assert_eq!(buf.grow_events, 1);

        // Sustained burst expands smoothly up to max_bytes.
        let big = vec![0xCD; 40 * 1024];
        buf.push(&big, &cfg, t0 + Duration::from_millis(10));
        assert!(buf.capacity() >= big.len() + 512);
        assert!(buf.can_accept(&cfg));

        // Filling past max_bytes pauses further acceptance (backpressure, zero drop).
        let more = vec![0xEF; 25 * 1024];
        buf.push(&more, &cfg, t0 + Duration::from_millis(20));
        assert!(!buf.can_accept(&cfg));

        // Every single byte survives intact in exact FIFO order.
        let mut out = Vec::with_capacity(buf.len());
        while !buf.is_empty() {
            let (a, b) = buf.as_slices();
            let slice = if !a.is_empty() { a } else { b };
            out.extend_from_slice(slice);
            let n = slice.len();
            buf.drain_front(n, t0 + Duration::from_millis(30));
        }
        assert_eq!(out.len(), 512 + big.len() + more.len());
        assert!(out[..512].iter().all(|&x| x == 0xAB));
        assert!(out[512..512 + big.len()].iter().all(|&x| x == 0xCD));
        assert!(out[512 + big.len()..].iter().all(|&x| x == 0xEF));

        // Before idle delay elapses, memory stays warm to avoid thrashing.
        assert_eq!(buf.maybe_shrink(&cfg, t0 + Duration::from_secs(1)), 0);
        // Once idle delay passes, backing memory returns completely to 0 bytes.
        let reclaimed = buf.maybe_shrink(&cfg, t0 + Duration::from_secs(3));
        assert!(reclaimed >= 64 * 1024);
        assert_eq!(buf.capacity(), 0);
        assert_eq!(buf.shrink_events, 1);
    }

    #[test]
    fn non_empty_shrink_halves_capacity_without_losing_wrapped_bytes() {
        let cfg = test_cfg();
        let t0 = Instant::now();
        let mut buf = AdaptiveStagingBuffer::new(t0);

        // Grow to 64 KiB and wrap the ring buffer around.
        let pattern: Vec<u8> = (0..50_000).map(|i| (i % 251) as u8).collect();
        buf.push(&pattern, &cfg, t0);
        buf.drain_front(49_000, t0 + Duration::from_millis(5));
        let tail = vec![7u8; 500];
        buf.push(&tail, &cfg, t0 + Duration::from_millis(6));
        let cap_before = buf.capacity();
        assert!(cap_before >= 50_000);

        // After idle window, buffer compacts and halves capacity losslessly.
        let reclaimed = buf.maybe_shrink(&cfg, t0 + Duration::from_secs(3));
        assert!(reclaimed > 0);
        assert!(buf.capacity() < cap_before);

        let mut actual = Vec::new();
        while !buf.is_empty() {
            let (a, b) = buf.as_slices();
            let s = if !a.is_empty() { a } else { b };
            actual.extend_from_slice(s);
            let n = s.len();
            buf.drain_front(n, t0 + Duration::from_secs(3));
        }
        let mut expected = pattern[49_000..].to_vec();
        expected.extend_from_slice(&tail);
        assert_eq!(actual, expected);
    }

    #[test]
    fn lossless_stream_integrity_under_mixed_chunk_sizes() {
        let cfg = test_cfg();
        let t0 = Instant::now();
        let mut buf = AdaptiveStagingBuffer::new(t0);
        let total = 256 * 1024;
        let source: Vec<u8> = (0..total)
            .map(|i: usize| (i.wrapping_mul(31) & 0xFF) as u8)
            .collect();
        let mut written = 0usize;
        let mut received = Vec::with_capacity(total);
        let mut tick = 0u64;

        while received.len() < total {
            let now = t0 + Duration::from_millis(tick);
            tick += 1;
            if written < total && buf.can_accept(&cfg) {
                let step = match tick % 5 {
                    0 => 17,
                    1 => 1_300,
                    2 => 16_384,
                    3 => 4_096,
                    _ => 512,
                };
                let end = (written + step).min(total);
                buf.push(&source[written..end], &cfg, now);
                written = end;
            }
            if !buf.is_empty() {
                let (a, _) = buf.as_slices();
                let take = a.len().min(3_500);
                received.extend_from_slice(&a[..take]);
                buf.drain_front(take, now);
            }
            let _ = buf.maybe_shrink(&cfg, now);
        }
        assert_eq!(received, source);
    }
}
