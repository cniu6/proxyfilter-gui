//! When the packet thread of the Windows System Stack may sleep.

use std::time::{Duration, Instant};

/// While traffic is heavy the packet thread polls this long after a packet
/// before it sleeps: on Windows waking it is slow enough that parallel uploads
/// ran out of window.
const POLL_LINGER: Duration = Duration::from_micros(200);
/// Traffic is heavy when this many packets arrive within one [`POLL_WINDOW`].
/// Below that the thread sleeps at once and costs no CPU.
const POLL_PACKETS: usize = 32;
const POLL_WINDOW: Duration = Duration::from_millis(5);

/// Decides whether an empty adapter is polled again or waited for.
pub(super) struct Polling {
    window_start: Instant,
    packets: usize,
    previous: usize,
    last_packet: Instant,
}

impl Polling {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            window_start: now,
            packets: 0,
            previous: 0,
            last_packet: now,
        }
    }

    /// Record a turn that read `count` packets.
    pub(super) fn saw(&mut self, count: usize, now: Instant) {
        if count == 0 {
            return;
        }
        let age = now.saturating_duration_since(self.window_start);
        if age >= POLL_WINDOW {
            // A window followed by a gap says nothing about the traffic now.
            self.previous = if age < POLL_WINDOW * 2 {
                self.packets
            } else {
                0
            };
            self.packets = 0;
            self.window_start = now;
        }
        self.packets += count;
        self.last_packet = now;
    }

    pub(super) fn keep_polling(&self, now: Instant) -> bool {
        // Temporary: the benchmark picks the values.
        static KNOBS: std::sync::OnceLock<(usize, Duration)> = std::sync::OnceLock::new();
        let (min, linger) = *KNOBS.get_or_init(|| {
            let read = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok());
            (
                read("PF_POLLMIN").map_or(POLL_PACKETS, |v| v as usize),
                read("PF_LINGER").map_or(POLL_LINGER, Duration::from_micros),
            )
        });
        (self.packets >= min || self.previous >= min)
            && now.saturating_duration_since(self.last_packet) < linger
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_heavy_traffic_is_polled_for_and_only_briefly() {
        let start = Instant::now();
        let at = |micros: u64| start + Duration::from_micros(micros);
        let mut polling = Polling::new(start);
        // A few packets a window, as an idle desktop sends: sleep at once.
        for turn in 0..20 {
            polling.saw(1, at(turn * 1_000));
            assert!(!polling.keep_polling(at(turn * 1_000 + 1)));
        }
        // A burst: poll, until the adapter has been quiet for the linger.
        polling.saw(POLL_PACKETS, at(30_000));
        assert!(polling.keep_polling(at(30_000 + 100)));
        assert!(!polling.keep_polling(at(30_000) + POLL_LINGER));
        // The next window starts knowing the traffic is heavy.
        polling.saw(1, at(36_000));
        assert!(polling.keep_polling(at(36_000 + 100)));
        // After a long quiet spell it does not.
        polling.saw(1, at(100_000));
        assert!(!polling.keep_polling(at(100_000 + 1)));
    }
}
