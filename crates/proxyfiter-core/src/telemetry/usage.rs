use super::{AppUsageSummary, ConnectionRecord};
use crate::model::RuleAction;
use std::collections::HashMap;
use std::time::Duration;

// Reserve the last slot to retain all bytes when the identity budget is full.
pub(super) const MAX_KEYS: usize = 512;
use super::MERGED_KEY as OTHER;
const KEY_BYTES: usize = 768;

pub(super) fn key<T>(map: &HashMap<String, T>, name: &str) -> String {
    if name.len() > KEY_BYTES
        || name.is_empty()
        || name.contains(char::is_control)
        || (map.len() >= MAX_KEYS - 1
            && !map.contains_key(name)
            && (map.len() == MAX_KEYS || !map.contains_key(OTHER)))
    {
        OTHER.to_owned()
    } else {
        name.to_owned()
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) struct Bytes {
    pub up: u64,
    pub down: u64,
}

impl Bytes {
    pub fn add(&mut self, amount: Self) {
        self.up = self.up.saturating_add(amount.up);
        self.down = self.down.saturating_add(amount.down);
    }

    pub fn since(self, before: Self) -> Self {
        Self {
            up: self.up.saturating_sub(before.up),
            down: self.down.saturating_sub(before.down),
        }
    }

    pub fn combined(self) -> u64 {
        self.up.saturating_add(self.down)
    }

    pub fn rate(self, elapsed: Duration) -> Self {
        let per_second = |bytes| (bytes as f64 / elapsed.as_secs_f64()) as u64;
        Self {
            up: per_second(self.up),
            down: per_second(self.down),
        }
    }
}

#[derive(Default, Clone, Copy)]
pub(super) struct Traffic {
    pub direct: Bytes,
    pub proxy: Bytes,
    pub unclassified: Bytes,
}

impl Traffic {
    pub fn total(self) -> Bytes {
        let mut total = self.direct;
        total.add(self.proxy);
        total.add(self.unclassified);
        total
    }
}

pub(super) enum Route {
    Direct,
    Proxy(String),
    Unclassified,
    Denied,
}

#[derive(Default)]
pub(super) struct App {
    pub name: String,
    pub path: String,
    action: String,
    active: u32,
    total: u64,
    pub bytes: Bytes,
    pub previous: Bytes,
    rate: Bytes,
}

#[derive(Default)]
pub(super) struct Usage {
    pub traffic: Traffic,
    pub apps: HashMap<String, App>,
    pub nodes: HashMap<String, u64>,
}

impl Usage {
    pub fn route(&mut self, action: &RuleAction) -> Route {
        match action {
            RuleAction::Direct | RuleAction::DirectNic(_) => Route::Direct,
            RuleAction::Proxy(id) => {
                let id = key(&self.nodes, id);
                self.nodes.entry(id.clone()).or_default();
                Route::Proxy(id)
            }
            RuleAction::Block | RuleAction::AdaptiveGroup { .. } => Route::Denied,
        }
    }

    pub fn open(&mut self, record: &ConnectionRecord) -> String {
        // Old basename-only ledgers stay distinct from a known executable path.
        let identity = if record.process_path.is_empty() {
            &record.process_name
        } else {
            &record.process_path
        };
        let name = key(&self.apps, identity);
        let app = self.apps.entry(name.clone()).or_default();
        app.active = app.active.saturating_add(1);
        app.total = app.total.saturating_add(1);
        if name != OTHER {
            app.name.clone_from(&record.process_name);
            app.path.clone_from(&record.process_path);
            app.action.clone_from(&record.action_label);
        }
        name
    }

    pub fn close(&mut self, name: &str) {
        if let Some(app) = self.apps.get_mut(name) {
            app.active = app.active.saturating_sub(1);
        }
    }

    pub fn add(&mut self, route: &Route, name: Option<&str>, bytes: Bytes) {
        if bytes == Bytes::default() {
            return;
        }
        match route {
            Route::Direct => self.traffic.direct.add(bytes),
            Route::Proxy(id) => {
                self.traffic.proxy.add(bytes);
                if let Some(value) = self.nodes.get_mut(id) {
                    *value = value.saturating_add(bytes.combined());
                }
            }
            Route::Unclassified => self.traffic.unclassified.add(bytes),
            Route::Denied => return,
        }
        if let Some(app) = name.and_then(|name| self.apps.get_mut(name)) {
            app.bytes.add(bytes);
        }
    }

    pub fn node_bytes(&self) -> HashMap<String, u64> {
        self.nodes
            .iter()
            .filter(|(_, bytes)| **bytes > 0)
            .map(|(id, bytes)| (id.clone(), *bytes))
            .collect()
    }

    pub fn reset_active(&mut self) {
        self.traffic = Traffic::default();
        self.apps.retain(|_, app| app.active > 0);
        for app in self.apps.values_mut() {
            app.total = u64::from(app.active);
            app.bytes = Bytes::default();
            app.previous = Bytes::default();
            app.rate = Bytes::default();
        }
        // A live guard, including an overflow guard, may still refer to these IDs.
        self.nodes.values_mut().for_each(|n| *n = 0);
    }

    pub fn sample_apps(&mut self, elapsed: Duration) {
        for app in self.apps.values_mut() {
            app.rate = app.bytes.since(app.previous).rate(elapsed);
            app.previous = app.bytes;
        }
    }

    pub fn summaries(&self) -> Vec<AppUsageSummary> {
        self.apps
            .iter()
            .map(|(name, app)| AppUsageSummary {
                process_name: if app.name.is_empty() {
                    name.clone()
                } else {
                    app.name.clone()
                },
                process_path: app.path.clone(),
                active_conns: app.active,
                total_conns: app.total,
                up_bytes: app.bytes.up,
                down_bytes: app.bytes.down,
                up_bps: app.rate.up,
                down_bps: app.rate.down,
                primary_action: app.action.clone(),
            })
            .collect()
    }
}
