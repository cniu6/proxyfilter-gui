use super::usage::{key, Bytes, Traffic, Usage};
use super::TelemetryStore;
use crate::config::{UsageLedger, CURRENT_SCHEMA_VERSION};

impl Usage {
    fn restored(ledger: &UsageLedger) -> Self {
        let mut usage = Self::default();
        for (source, upload) in [
            (&ledger.per_app_up_bytes, true),
            (&ledger.per_app_down_bytes, false),
        ] {
            for (id, &value) in source {
                if value == 0 {
                    continue;
                }
                let id = key(&usage.apps, id);
                let app = usage.apps.entry(id).or_default();
                let field = if upload {
                    &mut app.bytes.up
                } else {
                    &mut app.bytes.down
                };
                *field = field.saturating_add(value);
            }
        }
        let mut app_total = Bytes::default();
        for (id, app) in &mut usage.apps {
            if let Some((_, name)) = id.rsplit_once(['/', '\\']) {
                app.name = name.to_owned();
                app.path.clone_from(id);
            }
            app.previous = app.bytes;
            app_total.add(app.bytes);
        }
        for (node, &value) in &ledger.per_proxy_bytes {
            if value == 0 {
                continue;
            }
            let id = key(&usage.nodes, node);
            let bytes = usage.nodes.entry(id).or_default();
            *bytes = bytes.saturating_add(value);
        }
        let mut traffic = Traffic {
            direct: Bytes {
                up: ledger.direct_up_bytes,
                down: ledger.direct_down_bytes,
            },
            proxy: Bytes {
                up: ledger.proxy_up_bytes,
                down: ledger.proxy_down_bytes,
            },
            unclassified: Bytes {
                up: ledger.unclassified_up_bytes,
                down: ledger.unclassified_down_bytes,
            },
        };
        // Pre-v3 totals have no route information. Only fill a missing difference:
        // app/node dimensions overlap route totals and must never be added to them.
        let missing = app_total.since(traffic.total());
        traffic.unclassified.add(missing);
        usage.traffic = traffic;
        usage
    }
}

impl TelemetryStore {
    /// Restores cumulative usage at startup. Does not create synthetic events,
    /// connections or rates, and never overwrites a running session's counters.
    pub fn restore_ledger(&self, ledger: &UsageLedger) {
        let mut state = self.state.lock();
        if state.counts.total() != 0
            || state.usage.traffic.total() != Bytes::default()
            || !state.usage.nodes.is_empty()
            || ledger.schema_version > CURRENT_SCHEMA_VERSION
        {
            return;
        }
        state.usage = Usage::restored(ledger);
        state.previous = state.usage.traffic;
    }

    /// Returns a consistent checkpoint including writes by still-open relays.
    /// File I/O and serialization are left to the runtime, outside the store lock.
    pub fn usage_ledger(&self) -> UsageLedger {
        let mut state = self.state.lock();
        state.collect();
        let usage = &state.usage;
        let traffic = usage.traffic;
        let mut ledger = UsageLedger {
            schema_version: CURRENT_SCHEMA_VERSION,
            direct_up_bytes: traffic.direct.up,
            direct_down_bytes: traffic.direct.down,
            proxy_up_bytes: traffic.proxy.up,
            proxy_down_bytes: traffic.proxy.down,
            unclassified_up_bytes: traffic.unclassified.up,
            unclassified_down_bytes: traffic.unclassified.down,
            per_proxy_bytes: usage.node_bytes(),
            ..UsageLedger::default()
        };
        for (id, app) in &usage.apps {
            if app.bytes != Bytes::default() {
                ledger.per_app_up_bytes.insert(id.clone(), app.bytes.up);
                ledger.per_app_down_bytes.insert(id.clone(), app.bytes.down);
            }
        }
        ledger
    }
}
