//! What the console is told and what it reports. The page is built from these
//! same definitions.
// The command line build stores these and shows none of them.
#![cfg_attr(not(feature = "desktop"), allow(dead_code))]

#[cfg(target_arch = "wasm32")]
use serde::Deserialize;
use serde::Serialize;
use std::net::SocketAddr;

pub(crate) const DEFAULT_PORT: u16 = 8815;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct WebSettings {
    /// Off until the user turns it on.
    pub enabled: bool,
    /// Ports as typed, separated by commas.
    pub ports: String,
    /// IP or `IP:port` entries as typed, separated by commas.
    pub addresses: String,
    /// Ids of the adapters whose own addresses are listened on as well.
    pub adapters: Vec<String>,
    /// Secret a browser has to present. Made when the console is first enabled.
    pub token: String,
}

impl Default for WebSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            ports: DEFAULT_PORT.to_string(),
            addresses: String::new(),
            adapters: Vec::new(),
            token: String::new(),
        }
    }
}

/// The entry the user has to correct.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(Deserialize))]
pub(crate) enum Invalid {
    Port(String),
    Address(String),
    TooMany,
}

/// The console as it is now, for the settings page.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(Deserialize))]
pub(crate) struct WebStatus {
    pub listening: Vec<SocketAddr>,
    /// Sockets that could not be opened, with the system's reason.
    pub failed: Vec<(SocketAddr, String)>,
    /// Chosen network cards that have no usable address right now.
    pub missing_adapters: Vec<String>,
    /// Another machine can reach the console.
    pub exposed: bool,
}

impl WebStatus {
    /// Address a browser on this machine opens.
    pub(crate) fn local_url(&self) -> Option<String> {
        let local = self
            .listening
            .iter()
            .find(|addr| addr.ip().is_loopback())
            .or_else(|| {
                self.listening
                    .iter()
                    .find(|addr| addr.ip().is_unspecified())
            })?;
        Some(format!("http://127.0.0.1:{}/", local.port()))
    }
}

#[derive(Debug, Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(Deserialize))]
pub(crate) enum WebError {
    Invalid(Invalid),
    Save(String),
    Start(String),
}
