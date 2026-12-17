//! A lightweight second view of the same successful writes, never added to global totals.
use parking_lot::Mutex;
use std::{
    sync::atomic::{AtomicU64, Ordering::Relaxed},
    time::Duration,
};

/// Session counters retained across edits and enable/disable of one port ID.
#[derive(Default)]
pub struct PortMeter {
    pub(super) active: AtomicU64,
    up: AtomicU64,
    down: AtomicU64,
    last: Mutex<PortTotals>,
}

/// Payload totals and measured rates, in bytes and bytes per second.
#[derive(Default, Clone, Copy, Debug)]
pub struct PortTotals {
    pub active: u64,
    pub up_bytes: u64,
    pub down_bytes: u64,
    pub up_bps: u64,
    pub down_bps: u64,
}

impl PortMeter {
    pub(super) fn write(&self, up: u64, down: u64) {
        for (counter, n) in [(&self.up, up), (&self.down, down)] {
            if n > 0 {
                let _ = counter.try_update(Relaxed, Relaxed, |value| Some(value.saturating_add(n)));
            }
        }
    }

    /// Called once by the same monotonic sampler as the aggregate meter.
    pub fn sample(&self, elapsed: Duration) {
        if elapsed.is_zero() {
            return;
        }
        let mut last = self.last.lock();
        let up = self.up.load(Relaxed);
        let down = self.down.load(Relaxed);
        let rate =
            |a: u64, b: u64| (a.saturating_sub(b) as f64 / elapsed.as_secs_f64()).round() as u64;
        last.up_bps = rate(up, last.up_bytes);
        last.down_bps = rate(down, last.down_bytes);
        last.up_bytes = up;
        last.down_bytes = down;
    }

    /// Read without consuming the current sample, even when connection details are hidden.
    pub fn totals(&self) -> PortTotals {
        PortTotals {
            active: self.active.load(Relaxed),
            up_bytes: self.up.load(Relaxed),
            down_bytes: self.down.load(Relaxed),
            ..*self.last.lock()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rates_use_the_interval_and_reset_when_idle() {
        let meter = PortMeter::default();
        meter.write(36, 64);
        meter.sample(Duration::from_millis(500));
        assert_eq!(meter.totals().up_bps, 72);
        assert_eq!(meter.totals().down_bps, 128);
        meter.sample(Duration::from_secs(1));
        assert_eq!(meter.totals().up_bps, 0);
        assert_eq!(meter.totals().down_bytes, 64);
    }
}
