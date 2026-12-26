//! Wi-Fi is the server computer's. The page shows the last answer and asks for
//! a new one while something is looking.

pub(crate) use super::shared::{ConnectivityState, SaveError, WifiConfig, WifiStatus};
use crate::remote;
use parking_lot::Mutex;
use proxyfilter_engine::wifi::WifiSnapshot;
use proxyfilter_engine::LoopGuard;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;

type Look = (WifiStatus, WifiSnapshot, WifiConfig);

struct Seen {
    look: Look,
    asked: Instant,
    waiting: bool,
}

#[derive(Clone)]
pub struct WifiController {
    seen: Arc<Mutex<Seen>>,
}

fn nothing_yet() -> Look {
    let status = WifiStatus {
        enabled: false,
        poll_secs: WifiConfig::default().poll_secs,
        check_connectivity: true,
        check_target: WifiConfig::default().check_target,
        connectivity: ConnectivityState::Idle,
        pending: false,
        pending_targets: Default::default(),
        last_outcome: None,
        last_error: None,
        capabilities: Default::default(),
    };
    (status, WifiSnapshot::default(), WifiConfig::default())
}

impl WifiController {
    pub fn new(_: &Path, _: Arc<LoopGuard>) -> Self {
        let look = remote::call("wifi.look", Value::Null).unwrap_or_else(|_| nothing_yet());
        Self {
            seen: Arc::new(Mutex::new(Seen {
                look,
                asked: Instant::now(),
                waiting: false,
            })),
        }
    }

    fn look(&self) -> Look {
        let mut seen = self.seen.lock();
        if !seen.waiting && seen.asked.elapsed() >= Duration::from_secs(1) {
            seen.waiting = true;
            seen.asked = Instant::now();
            let kept = self.seen.clone();
            let look = seen.look.clone();
            drop(seen);
            remote::then::<Look>("wifi.look", Value::Null, move |answer| {
                let mut seen = kept.lock();
                seen.waiting = false;
                if let Ok(look) = answer {
                    seen.look = look;
                }
            });
            return look;
        }
        seen.look.clone()
    }

    pub fn status(&self) -> WifiStatus {
        self.look().0
    }

    pub fn snapshot(&self) -> WifiSnapshot {
        self.look().1
    }

    pub fn config(&self) -> WifiConfig {
        self.look().2
    }

    /// Ask again at the next read.
    fn stale(&self) {
        let mut seen = self.seen.lock();
        if let Ok(look) = remote::call("wifi.look", Value::Null) {
            seen.look = look;
        }
        seen.asked = Instant::now();
    }

    fn saved(&self, method: &str, params: Value) -> Result<(), SaveError> {
        let result = remote::call::<Result<(), SaveError>>(method, params);
        self.stale();
        result.unwrap_or(Err(SaveError::Io))
    }

    pub fn set_enabled(&self, enabled: bool) -> Result<(), SaveError> {
        self.saved("wifi.set_enabled", json!([enabled]))
    }

    pub fn set_check_connectivity(&self, enabled: bool) -> Result<(), SaveError> {
        self.saved("wifi.set_check_connectivity", json!([enabled]))
    }

    pub fn set_check_target(&self, target: String) -> Result<(), SaveError> {
        self.saved("wifi.set_check_target", json!([target]))
    }

    pub fn set_poll_secs(&self, secs: u16) -> Result<(), SaveError> {
        self.saved("wifi.set_poll_secs", json!([secs]))
    }

    pub fn set_networks(&self, adapter: &str, networks: Vec<String>) -> Result<(), SaveError> {
        self.saved("wifi.set_networks", json!([adapter, networks]))
    }

    fn send(&self, method: &str, params: Value) {
        remote::then::<()>(method, params, |_| {});
    }

    pub fn test_connectivity(&self) {
        self.send("wifi.test_connectivity", Value::Null);
    }

    pub fn tick(&self) {
        self.send("wifi.tick", Value::Null);
    }

    pub fn take_first_entry(&self) {
        self.send("wifi.take_first_entry", Value::Null);
    }

    pub fn refresh(&self) {
        self.send("wifi.refresh", Value::Null);
    }

    pub fn invalidate(&self) {
        self.send("wifi.invalidate", Value::Null);
    }

    pub fn connect(&self, adapter: String, network: String) {
        self.send("wifi.connect", json!([adapter, network]));
    }

    pub fn disconnect(&self, adapter: String) {
        self.send("wifi.disconnect", json!([adapter]));
    }
}
