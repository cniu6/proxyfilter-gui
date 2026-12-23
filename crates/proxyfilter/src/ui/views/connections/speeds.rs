//! Current speed of each connection: the change of its byte counts over the
//! time since they last moved. Counts reach the window in steps, so a reading
//! holds until the next step, and a count that rests long enough reads as idle.
use proxyfilter_core::{ConnectionRecord, ConnectionState};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

const MIN_GAP: Duration = Duration::from_millis(900);
const IDLE: Duration = Duration::from_millis(3500);

/// Bytes per second.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) struct Speed {
    pub down: u64,
    pub up: u64,
}

impl Speed {
    pub(super) fn plus(self, other: Self) -> Self {
        Self {
            down: self.down.saturating_add(other.down),
            up: self.up.saturating_add(other.up),
        }
    }
}

struct Seen {
    at: Instant,
    down: u64,
    up: u64,
}

#[derive(Default)]
pub(in crate::ui) struct Speeds {
    seen: HashMap<u64, Seen>,
    now: HashMap<u64, Speed>,
}

impl Speeds {
    pub(in crate::ui) fn current(&self) -> &HashMap<u64, Speed> {
        &self.now
    }

    pub(in crate::ui) fn sample(&mut self, at: Instant, records: &[ConnectionRecord]) {
        let live: HashSet<u64> = records
            .iter()
            .filter(|row| row.state == ConnectionState::Active)
            .map(|row| row.id)
            .collect();
        self.seen.retain(|id, _| live.contains(id));
        self.now.retain(|id, _| live.contains(id));
        for row in records {
            if row.state != ConnectionState::Active {
                continue;
            }
            let fresh = Seen {
                at,
                down: row.down_bytes,
                up: row.up_bytes,
            };
            let Some(seen) = self.seen.get(&row.id) else {
                self.seen.insert(row.id, fresh);
                continue;
            };
            let gap = at.saturating_duration_since(seen.at);
            if (seen.down, seen.up) == (row.down_bytes, row.up_bytes) {
                if gap >= IDLE {
                    // Start the clock again, so the next step is not spread
                    // over the whole pause before it.
                    self.now.remove(&row.id);
                    self.seen.insert(row.id, fresh);
                }
            } else if gap >= MIN_GAP {
                let per_second = |now: u64, before: u64| {
                    (now.saturating_sub(before) as f64 / gap.as_secs_f64()) as u64
                };
                self.now.insert(
                    row.id,
                    Speed {
                        down: per_second(row.down_bytes, seen.down),
                        up: per_second(row.up_bytes, seen.up),
                    },
                );
                self.seen.insert(row.id, fresh);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_speed_lasts_between_steps_and_ends_with_the_traffic() {
        let start = Instant::now();
        let mut row = super::super::tests::row(1);
        row.state = ConnectionState::Active;
        let mut speeds = Speeds::default();
        let mut at = |secs: u64, down: u64, row: &mut ConnectionRecord| {
            row.down_bytes = down;
            speeds.sample(start + Duration::from_secs(secs), std::slice::from_ref(row));
            speeds.current().get(&1).map(|s| s.down)
        };
        assert_eq!(at(0, 1000, &mut row), None, "nothing to compare with yet");
        assert_eq!(at(2, 5000, &mut row), Some(2000));
        assert_eq!(at(3, 5000, &mut row), Some(2000), "between two steps");
        assert_eq!(at(6, 5000, &mut row), None, "idle");
        // The pause does not dilute what comes after it.
        assert_eq!(at(8, 7000, &mut row), Some(1000));
        row.state = ConnectionState::Closed;
        assert_eq!(at(10, 9000, &mut row), None);
    }
}
