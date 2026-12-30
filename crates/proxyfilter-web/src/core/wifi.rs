//! Wi-Fi is the server computer's. The page shows the last answer and asks for
//! a new one while something is looking.

pub(crate) use super::shared::{ConnectivityState, SaveError, WifiConfig, WifiStatus};
use crate::remote;
use parking_lot::Mutex;
use proxyfilter_engine::wifi::WifiSnapshot;
use proxyfilter_engine::LoopGuard;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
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
    first_entry_sent: Arc<AtomicBool>,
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
    /// Start non-blocking: populate from the server asynchronously and wake the UI on arrival.
    pub fn new(_: &Path, _: Arc<LoopGuard>) -> Self {
        let controller = Self {
            seen: Arc::new(Mutex::new(Seen {
                look: nothing_yet(),
                asked: Instant::now(),
                waiting: false,
            })),
            first_entry_sent: Arc::new(AtomicBool::new(false)),
        };
        controller.refresh_async();
        controller
    }

    fn refresh_async(&self) {
        let mut seen = self.seen.lock();
        if seen.waiting {
            return;
        }
        seen.waiting = true;
        seen.asked = Instant::now();
        let kept = self.seen.clone();
        drop(seen);
        remote::then::<Look>("wifi.look", Value::Null, move |answer| {
            let mut seen = kept.lock();
            seen.waiting = false;
            if let Ok(look) = answer {
                seen.look = look;
                drop(seen);
                crate::core::wake_ui();
            }
        });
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
                    drop(seen);
                    crate::core::wake_ui();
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

    fn saved(&self, method: &str, params: Value) -> Result<(), SaveError> {
        let result = remote::call::<Result<(), SaveError>>(method, params);
        self.refresh_async();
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

    /// Only forward ticks when Wi-Fi automation is enabled and no desktop window owns it.
    pub fn tick(&self) {
        if crate::core::host().has_desktop_window {
            return;
        }
        if self.seen.lock().look.0.enabled {
            self.send("wifi.tick", Value::Null);
        }
    }

    /// Notify the server only once per controller lifetime instead of on every render.
    pub fn take_first_entry(&self) {
        if !self.first_entry_sent.swap(true, Ordering::AcqRel) {
            self.send("wifi.take_first_entry", Value::Null);
        }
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
