//! Unified Wi-Fi controller handle: forwards to the Host's single
//! `WifiController` over the private UI bridge in dual-process mode so
//! background reconnection never duplicates, or runs in-process on local cores.
use super::client::RemoteRpc;
use crate::core::shared::{ConnectivityState, SaveError, WifiConfig, WifiStatus};
use crate::core::wifi::WifiController as LocalWifiController;
use parking_lot::Mutex;
use proxyfilter_engine::wifi::WifiSnapshot;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};

type Look = (WifiStatus, WifiSnapshot, WifiConfig);

struct Seen {
    look: Look,
    asked: Option<Instant>,
    waiting: bool,
}

#[derive(Clone)]
pub(crate) struct RemoteWifiController {
    rpc: Arc<RemoteRpc>,
    seen: Arc<Mutex<Seen>>,
}

fn empty_look() -> Look {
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

impl RemoteWifiController {
    pub(crate) fn new(rpc: Arc<RemoteRpc>) -> Self {
        let controller = Self {
            rpc,
            seen: Arc::new(Mutex::new(Seen {
                look: empty_look(),
                asked: None,
                waiting: false,
            })),
        };
        controller.refresh_async();
        controller
    }

    fn refresh_async(&self) {
        let mut st = self.seen.lock();
        if st.waiting {
            return;
        }
        st.waiting = true;
        st.asked = Some(Instant::now());
        drop(st);
        let rpc = Arc::clone(&self.rpc);
        let seen = Arc::clone(&self.seen);
        std::thread::spawn(move || {
            let answer = rpc.call::<Look>("wifi.look", Value::Null);
            let mut st = seen.lock();
            st.waiting = false;
            if let Ok(look) = answer {
                st.look = look;
            }
        });
    }

    fn look(&self) -> Look {
        let mut st = self.seen.lock();
        let due = st
            .asked
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(1));
        if due && !st.waiting {
            st.waiting = true;
            st.asked = Some(Instant::now());
            let out = st.look.clone();
            drop(st);
            let rpc = Arc::clone(&self.rpc);
            let seen = Arc::clone(&self.seen);
            std::thread::spawn(move || {
                let answer = rpc.call::<Look>("wifi.look", Value::Null);
                let mut st = seen.lock();
                st.waiting = false;
                if let Ok(look) = answer {
                    st.look = look;
                }
            });
            return out;
        }
        st.look.clone()
    }

    fn save(&self, method: &str, params: Value) -> Result<(), SaveError> {
        let result = self.rpc.call::<Result<(), SaveError>>(method, params);
        self.refresh_async();
        result.unwrap_or(Err(SaveError::Io))
    }

    fn fire(&self, method: &'static str, params: Value) {
        let rpc = Arc::clone(&self.rpc);
        std::thread::spawn(move || {
            let _ = rpc.call::<()>(method, params);
        });
    }
}

#[derive(Clone)]
pub(crate) enum UiWifiController {
    Local(LocalWifiController),
    Remote(RemoteWifiController),
}

impl UiWifiController {
    pub(crate) fn status(&self) -> WifiStatus {
        match self {
            Self::Local(c) => c.status(),
            Self::Remote(c) => c.look().0,
        }
    }

    pub(crate) fn snapshot(&self) -> WifiSnapshot {
        match self {
            Self::Local(c) => c.snapshot(),
            Self::Remote(c) => c.look().1,
        }
    }

    pub(crate) fn config(&self) -> WifiConfig {
        match self {
            Self::Local(c) => c.config(),
            Self::Remote(c) => c.look().2,
        }
    }

    pub(crate) fn set_enabled(&self, enabled: bool) -> Result<(), SaveError> {
        match self {
            Self::Local(c) => c.set_enabled(enabled),
            Self::Remote(c) => c.save("wifi.set_enabled", json!([enabled])),
        }
    }

    pub(crate) fn set_check_connectivity(&self, enabled: bool) -> Result<(), SaveError> {
        match self {
            Self::Local(c) => c.set_check_connectivity(enabled),
            Self::Remote(c) => c.save("wifi.set_check_connectivity", json!([enabled])),
        }
    }

    pub(crate) fn set_check_target(&self, target: String) -> Result<(), SaveError> {
        match self {
            Self::Local(c) => c.set_check_target(target),
            Self::Remote(c) => c.save("wifi.set_check_target", json!([target])),
        }
    }

    pub(crate) fn set_poll_secs(&self, secs: u16) -> Result<(), SaveError> {
        match self {
            Self::Local(c) => c.set_poll_secs(secs),
            Self::Remote(c) => c.save("wifi.set_poll_secs", json!([secs])),
        }
    }

    pub(crate) fn set_networks(
        &self,
        adapter: &str,
        networks: Vec<String>,
    ) -> Result<(), SaveError> {
        match self {
            Self::Local(c) => c.set_networks(adapter, networks),
            Self::Remote(c) => c.save("wifi.set_networks", json!([adapter, networks])),
        }
    }

    pub(crate) fn test_connectivity(&self) {
        match self {
            Self::Local(c) => c.test_connectivity(),
            Self::Remote(c) => c.fire("wifi.test_connectivity", Value::Null),
        }
    }

    pub(crate) fn tick(&self) {
        match self {
            Self::Local(c) => c.tick(),
            // Host owns the single background Wi-Fi ticker.
            Self::Remote(_) => {}
        }
    }

    pub(crate) fn take_first_entry(&self) {
        match self {
            Self::Local(c) => c.take_first_entry(),
            Self::Remote(c) => c.fire("wifi.take_first_entry", Value::Null),
        }
    }

    pub(crate) fn refresh(&self) {
        match self {
            Self::Local(c) => c.refresh(),
            Self::Remote(c) => c.fire("wifi.refresh", Value::Null),
        }
    }

    pub(crate) fn invalidate(&self) {
        match self {
            Self::Local(c) => c.invalidate(),
            Self::Remote(c) => c.fire("wifi.invalidate", Value::Null),
        }
    }

    pub(crate) fn connect(&self, adapter: String, network: String) {
        match self {
            Self::Local(c) => c.connect(adapter, network),
            Self::Remote(c) => c.fire("wifi.connect", json!([adapter, network])),
        }
    }

    pub(crate) fn disconnect(&self, adapter: String) {
        match self {
            Self::Local(c) => c.disconnect(adapter),
            Self::Remote(c) => c.fire("wifi.disconnect", json!([adapter])),
        }
    }
}
