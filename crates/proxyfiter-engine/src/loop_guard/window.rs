use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::time::{Duration, Instant};

// A busy target, many unique destinations and user-supplied limits must all fit
// in a finite budget. Prefer recent successful requests under memory pressure.
const MAX_KEYS: usize = 4096;
const MAX_EVENTS: usize = 65_536;

/// Counts accepted events in a sliding window. All operations run under the
/// owning guard's short-lived lock. Get `now` after locking to preserve order.
pub(super) struct Window<K> {
    counts: HashMap<K, usize>,
    accepted: VecDeque<(Instant, K)>,
}

impl<K: Copy + Eq + Hash> Window<K> {
    pub(super) fn new() -> Self {
        Self {
            counts: HashMap::new(),
            accepted: VecDeque::new(),
        }
    }

    fn discard_oldest(&mut self) {
        if let Some((_, key)) = self.accepted.pop_front() {
            if let Some(count) = self.counts.get_mut(&key) {
                *count -= 1;
                if *count == 0 {
                    self.counts.remove(&key);
                }
            }
        }
    }

    pub(super) fn contains(&mut self, key: K, now: Instant, age: Duration) -> bool {
        while self
            .accepted
            .front()
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) >= age)
        {
            self.discard_oldest();
        }
        self.counts.contains_key(&key)
    }

    pub(super) fn over_limit(&mut self, key: K, now: Instant, age: Duration, limit: usize) -> bool {
        let known = self.contains(key, now, age);
        if known && self.counts[&key] >= limit.clamp(1, MAX_EVENTS) {
            // Blocked traffic cannot allocate more entries or keep a key blocked forever.
            return true;
        }
        while self.accepted.len() >= MAX_EVENTS || (!known && self.counts.len() >= MAX_KEYS) {
            self.discard_oldest();
        }
        self.accepted.push_back((now, key));
        *self.counts.entry(key).or_default() += 1;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hot_key_and_target_churn_stay_bounded() {
        let mut window = Window::new();
        let now = Instant::now();
        let age = Duration::from_secs(5);
        for key in 0..MAX_KEYS * 2 {
            assert!(!window.over_limit(key, now, age, 1));
        }
        assert_eq!(window.counts.len(), MAX_KEYS);
        assert!(!window.contains(0, now, age));
        for _ in 0..MAX_EVENTS * 2 {
            window.over_limit(0, now, age, usize::MAX);
        }
        assert_eq!(window.accepted.len(), MAX_EVENTS);
        assert_eq!(window.counts.len(), 1);
        assert!(window.over_limit(0, now, age, usize::MAX));
        assert!(!window.contains(0, now + age, age));
        assert!(window.accepted.is_empty());
        assert!(window.counts.is_empty());
    }

    #[test]
    fn blocked_attempts_neither_allocate_nor_extend_the_window() {
        let mut window = Window::new();
        let now = Instant::now();
        let age = Duration::from_secs(2);
        assert!(!window.over_limit('x', now, age, 2));
        assert!(!window.over_limit('x', now + age / 2, age, 2));
        for _ in 0..1000 {
            assert!(window.over_limit('x', now + age / 2, age, 2));
        }
        assert_eq!(window.accepted.len(), 2);
        assert!(!window.over_limit('x', now + age, age, 2));
        assert!(window.over_limit('x', now + age, age, 2));
        assert!(!window.over_limit('x', now + age * 2, age, 2));
    }
}
