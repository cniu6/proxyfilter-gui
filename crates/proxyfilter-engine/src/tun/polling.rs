//! When the packet thread of the Windows System Stack may spin, yield, or sleep.

use std::time::{Duration, Instant};

/// Brief spin after any packet so an immediate kernel reply (Leg 2 SYN-ACK / ACK)
/// is caught without paying a `WaitForMultipleObjects` wakeup.
const INTERACTIVE_SPIN: Duration = Duration::from_micros(40);
/// While traffic is heavy the packet thread spins briefly before yielding,
/// then yields until `BULK_YIELD` before sleeping.
const BULK_SPIN: Duration = Duration::from_micros(80);
const BULK_YIELD: Duration = Duration::from_micros(250);
/// Traffic is heavy when this many packets arrive within one [`POLL_WINDOW`]
/// (~60–100 Mbps at MTU 9000). Below that the thread never yields.
const POLL_PACKETS: usize = 8;
const POLL_WINDOW: Duration = Duration::from_millis(5);

/// Scheduling action for the packet thread after an empty drain turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PollAction {
    Spin,
    Yield,
    Sleep,
}

/// Decides whether an empty adapter is spun, yielded, or slept on.
pub(super) struct Polling {
    window_start: Instant,
    packets: usize,
    previous: usize,
    last_packet: Instant,
    ever_saw: bool,
}

impl Polling {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            window_start: now,
            packets: 0,
            previous: 0,
            last_packet: now,
            ever_saw: false,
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
        self.ever_saw = true;
    }

    pub(super) fn action(&self, now: Instant) -> PollAction {
        if !self.ever_saw {
            return PollAction::Sleep;
        }
        let quiet = now.saturating_duration_since(self.last_packet);
        let busy = self.packets >= POLL_PACKETS || self.previous >= POLL_PACKETS;
        if busy {
            if quiet < BULK_SPIN {
                PollAction::Spin
            } else if quiet < BULK_YIELD {
                PollAction::Yield
            } else {
                PollAction::Sleep
            }
        } else if quiet < INTERACTIVE_SPIN {
            PollAction::Spin
        } else {
            PollAction::Sleep
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_sleeps_single_packet_spins_briefly_and_burst_stages_spin_yield_sleep() {
        let start = Instant::now();
        let at = |micros: u64| start + Duration::from_micros(micros);
        let mut polling = Polling::new(start);

        // Before any traffic arrives, sleep immediately.
        assert_eq!(polling.action(start), PollAction::Sleep);

        // A single packet spins briefly (< 40 us) and then sleeps without yielding.
        for turn in 0..20 {
            let base = turn * 1_000;
            polling.saw(1, at(base));
            assert_eq!(polling.action(at(base + 1)), PollAction::Spin);
            assert_eq!(polling.action(at(base + 39)), PollAction::Spin);
            assert_eq!(polling.action(at(base + 40)), PollAction::Sleep);
        }

        // A burst (>= POLL_PACKETS) spins (< 80 us), yields (80..250 us), then sleeps.
        polling.saw(POLL_PACKETS, at(30_000));
        assert_eq!(polling.action(at(30_000 + 10)), PollAction::Spin);
        assert_eq!(polling.action(at(30_000 + 79)), PollAction::Spin);
        assert_eq!(polling.action(at(30_000 + 80)), PollAction::Yield);
        assert_eq!(polling.action(at(30_000 + 249)), PollAction::Yield);
        assert_eq!(polling.action(at(30_000 + 250)), PollAction::Sleep);

        // The next window starts knowing the traffic is heavy.
        polling.saw(1, at(36_000));
        assert_eq!(polling.action(at(36_000 + 100)), PollAction::Yield);
        assert_eq!(polling.action(at(36_000 + 250)), PollAction::Sleep);

        // After a long quiet spell it drops back to interactive spin only.
        polling.saw(1, at(100_000));
        assert_eq!(polling.action(at(100_000 + 10)), PollAction::Spin);
        assert_eq!(polling.action(at(100_000 + 40)), PollAction::Sleep);
    }
}
