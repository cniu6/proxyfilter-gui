//! A lightweight second view of the same successful writes, never added to global totals.
use crate::model::TransportProtocol;
use parking_lot::Mutex;
use std::{
    sync::atomic::{AtomicU64, Ordering::Relaxed},
    time::Duration,
};

/// Session counters retained across edits and enable/disable of one port ID.
#[derive(Default)]
pub struct PortMeter {
    pub(super) active: AtomicU64,
    active_tcp: AtomicU64,
    active_udp: AtomicU64,
    total_tcp: AtomicU64,
    total_udp: AtomicU64,
    rejected: AtomicU64,
    up: AtomicU64,
    down: AtomicU64,
    last: Mutex<PortTotals>,
}

/// Payload totals, TCP/UDP connection counts, and measured rates (bytes/s).
#[derive(Default, Clone, Copy, Debug)]
pub struct PortTotals {
    pub active: u64,
    pub active_tcp: u64,
    pub active_udp: u64,
    pub total_tcp: u64,
    pub total_udp: u64,
    pub rejected: u64,
    pub up_bytes: u64,
    pub down_bytes: u64,
    pub up_bps: u64,
    pub down_bps: u64,
}

impl PortMeter {
    pub(super) fn open(&self, proto: TransportProtocol) {
        self.active.fetch_add(1, Relaxed);
        match proto {
            TransportProtocol::Tcp => {
                self.active_tcp.fetch_add(1, Relaxed);
                self.total_tcp.fetch_add(1, Relaxed);
            }
            TransportProtocol::Udp | TransportProtocol::Quic => {
                self.active_udp.fetch_add(1, Relaxed);
                self.total_udp.fetch_add(1, Relaxed);
            }
            TransportProtocol::Icmp | TransportProtocol::Any => {}
        }
    }

    pub(super) fn close(&self, proto: TransportProtocol) {
        self.active.fetch_sub(1, Relaxed);
        match proto {
            TransportProtocol::Tcp => {
                self.active_tcp.fetch_sub(1, Relaxed);
            }
            TransportProtocol::Udp | TransportProtocol::Quic => {
                self.active_udp.fetch_sub(1, Relaxed);
            }
            TransportProtocol::Icmp | TransportProtocol::Any => {}
        }
    }

    /// Counts a client connection or datagram refused by the port's allowlist.
    pub fn record_rejected(&self) {
        self.rejected.fetch_add(1, Relaxed);
    }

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
        let last = *self.last.lock();
        PortTotals {
            active: self.active.load(Relaxed),
            active_tcp: self.active_tcp.load(Relaxed),
            active_udp: self.active_udp.load(Relaxed),
            total_tcp: self.total_tcp.load(Relaxed),
            total_udp: self.total_udp.load(Relaxed),
            rejected: self.rejected.load(Relaxed),
            up_bytes: self.up.load(Relaxed),
            down_bytes: self.down.load(Relaxed),
            up_bps: last.up_bps,
            down_bps: last.down_bps,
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

    #[test]
    fn tracks_tcp_udp_active_totals_and_rejections() {
        let meter = PortMeter::default();
        meter.open(TransportProtocol::Tcp);
        meter.open(TransportProtocol::Udp);
        meter.open(TransportProtocol::Udp);
        meter.record_rejected();
        let live = meter.totals();
        assert_eq!((live.active, live.active_tcp, live.active_udp), (3, 1, 2));
        assert_eq!((live.total_tcp, live.total_udp, live.rejected), (1, 2, 1));
        meter.close(TransportProtocol::Tcp);
        meter.close(TransportProtocol::Udp);
        let after = meter.totals();
        assert_eq!(
            (after.active, after.active_tcp, after.active_udp),
            (1, 0, 1)
        );
        assert_eq!((after.total_tcp, after.total_udp), (1, 2));
    }
}
