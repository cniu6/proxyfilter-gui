//! Live speed per flow: the change of its cumulative byte count between two
//! samples about a second apart. Renders in between reuse the last result.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Shortest span a speed is measured over, so it does not jitter per frame.
const MIN_GAP: Duration = Duration::from_millis(900);
/// A sample this old says nothing about now; start measuring again.
const STALE: Duration = Duration::from_secs(5);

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
        let since = self
            .last
            .as_ref()
            .map(|(at, _)| now.saturating_duration_since(*at));
        match since {
            Some(gap) if gap < MIN_GAP => return &self.rates,
            Some(gap) if gap <= STALE => {
                let prev = &self.last.as_ref().expect("checked above").1;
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
            _ => self.rates.clear(),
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
    fn speed_is_the_change_per_second_and_holds_between_samples() {
        let mut rates = Rates::default();
        let t0 = Instant::now();
        assert!(rates.sample(t0, totals(&[("a", 1000)])).is_empty());
        let r = rates
            .sample(
                t0 + Duration::from_secs(2),
                totals(&[("a", 5000), ("b", 600)]),
            )
            .clone();
        assert_eq!(r["a"], 2000.0);
        assert_eq!(r["b"], 300.0);
        // A frame shortly after keeps the measured speed.
        let held = rates.sample(t0 + Duration::from_millis(2100), totals(&[("a", 9999)]));
        assert_eq!(held["a"], 2000.0);
        // An idle flow reads zero; a counter that went back never goes negative.
        let r = rates.sample(
            t0 + Duration::from_secs(3),
            totals(&[("a", 5000), ("b", 10)]),
        );
        assert_eq!(r["a"], 0.0);
        assert_eq!(r["b"], 0.0);
        // After a long gap (window hidden) there is no fair speed yet.
        assert!(rates
            .sample(t0 + Duration::from_secs(60), totals(&[("a", 1)]))
            .is_empty());
    }
}
