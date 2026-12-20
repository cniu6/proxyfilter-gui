//! Live speed per flow: the change of its cumulative byte count between two
//! samples at least a second apart. Totals reach the window in batches, so a
//! sample only counts once they have moved; renders in between reuse the
//! last result, and totals that stay put long enough read as idle.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Shortest span a speed is measured over, so it does not jitter per frame.
const MIN_GAP: Duration = Duration::from_millis(900);
/// Totals unchanged this long mean the flows are idle.
const IDLE: Duration = Duration::from_millis(3500);
/// Changes this far apart say nothing about now; start measuring again.
const STALE: Duration = Duration::from_secs(8);

#[derive(Default)]
pub(in crate::ui) struct Rates {
    last: Option<(Instant, HashMap<String, u64>)>,
    rates: HashMap<String, f64>,
}

impl Rates {
    /// Take the current byte totals per key; returns bytes per second per key.
    pub(in crate::ui) fn sample(
        &mut self,
        now: Instant,
        totals: HashMap<String, u64>,
    ) -> &HashMap<String, f64> {
        let Some((at, prev)) = &self.last else {
            self.last = Some((now, totals));
            return &self.rates;
        };
        let gap = now.saturating_duration_since(*at);
        if *prev == totals {
            if gap >= IDLE {
                self.rates.clear();
            }
            return &self.rates;
        }
        if gap < MIN_GAP {
            return &self.rates;
        }
        if gap > STALE {
            self.rates.clear();
        } else {
            let secs = gap.as_secs_f64();
            self.rates = totals
                .iter()
                .map(|(key, &bytes)| {
                    // A flow first seen now carried all its bytes since.
                    let before = prev.get(key).copied().unwrap_or(0);
                    (key.clone(), bytes.saturating_sub(before) as f64 / secs)
                })
                .collect();
        }
        self.last = Some((now, totals));
        &self.rates
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn totals(pairs: &[(&str, u64)]) -> HashMap<String, u64> {
        pairs.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect()
    }

    #[test]
    fn speed_follows_batched_totals_and_reads_idle_when_they_stop() {
        let mut rates = Rates::default();
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        assert!(rates.sample(at(0), totals(&[("a", 1000)])).is_empty());
        // Totals arrive every two seconds while frames come every second.
        assert!(rates.sample(at(1000), totals(&[("a", 1000)])).is_empty());
        let r = rates
            .sample(at(2000), totals(&[("a", 5000), ("b", 600)]))
            .clone();
        assert_eq!(r["a"], 2000.0);
        assert_eq!(r["b"], 300.0);
        // An unchanged frame keeps the speed, and so does a change too soon.
        assert_eq!(
            rates.sample(at(3000), totals(&[("a", 5000), ("b", 600)]))["a"],
            2000.0
        );
        assert_eq!(rates.sample(at(2500), totals(&[("a", 9999)]))["a"], 2000.0);
        let r = rates.sample(at(4000), totals(&[("a", 9000), ("b", 600)]));
        assert_eq!(r["a"], 2000.0);
        assert_eq!(r["b"], 0.0);
        // Nothing moved for a while: idle.
        assert!(rates
            .sample(at(8000), totals(&[("a", 9000), ("b", 600)]))
            .is_empty());
        // A change after a long gap (window hidden) gives no fair speed yet.
        assert!(rates.sample(at(60_000), totals(&[("a", 1)])).is_empty());
    }
}
