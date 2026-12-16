use super::usage::Bytes;
use super::{State, TelemetryStore, ThroughputPoint, CHART_POINTS};
use std::time::Duration;

impl State {
    fn sample(&mut self, tick_label: String, elapsed: Duration) -> ThroughputPoint {
        self.collect();
        self.usage.sample_apps(elapsed);
        let now = self.usage.traffic;
        let old = std::mem::replace(&mut self.previous, now);
        let direct = now.direct.since(old.direct);
        let proxy = now.proxy.since(old.proxy);
        let mut delta = direct;
        delta.add(proxy);
        let kib = |n: u64| n as f64 / elapsed.as_secs_f64() / 1024.0;
        ThroughputPoint {
            tick_label,
            up_kbps: kib(delta.up),
            down_kbps: kib(delta.down),
            direct_kbps: kib(direct.combined()),
            proxy_kbps: kib(proxy.combined()),
            active_connections: self.counts.active as u64,
        }
    }

    fn push(&mut self, mut point: ThroughputPoint) {
        super::log::bound_text(&mut point.tick_label, 64);
        self.rate = Bytes {
            up: (point.up_kbps * 1024.0) as u64,
            down: (point.down_kbps * 1024.0) as u64,
        };
        if self.chart.len() == CHART_POINTS {
            self.chart.pop_front();
        }
        self.chart.push_back(point);
    }
}

impl TelemetryStore {
    /// Samples the actual interval once. A zero duration leaves all bytes pending.
    pub fn sample(&self, tick_label: String, elapsed: Duration) {
        if elapsed.is_zero() {
            return;
        }
        let mut state = self.state.lock();
        let point = state.sample(tick_label, elapsed);
        state.push(point);
    }
}
