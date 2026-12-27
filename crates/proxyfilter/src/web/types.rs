//! What the console is told and what it reports. The page is built from these
//! same definitions.
// The command line build stores these and shows none of them.
#![cfg_attr(not(feature = "desktop"), allow(dead_code))]

#[cfg(target_arch = "wasm32")]
use serde::Deserialize;
use serde::Serialize;
use std::net::SocketAddr;

pub(crate) const DEFAULT_PORT: u16 = 8815;
/// Shortest and longest secret entry path a user may choose.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) const MIN_ENTRY: usize = 8;
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) const MAX_ENTRY: usize = 64;
/// Shortest password, in characters, and longest, in bytes.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) const MIN_PASSWORD_CHARS: usize = 8;
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) const MAX_PASSWORD_BYTES: usize = 1024;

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
    /// Secret behind the program's own sign-in links, which work only on this
    /// computer. Made when the console is first enabled. A browser elsewhere is
    /// only told that there is one; saving it empty asks for a new one.
    pub token: String,
    /// The secret first part of every address of the console. Without it the
    /// server answers nothing at all.
    pub entry: String,
    /// Salted hash of the password the user chose; empty until one is set.
    /// The page is only told whether there is one.
    pub password: String,
}

impl Default for WebSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            ports: DEFAULT_PORT.to_string(),
            addresses: String::new(),
            adapters: Vec::new(),
            token: String::new(),
            entry: String::new(),
            password: String::new(),
        }
    }
}

/// Stands for a secret the page is not told.
const HIDDEN: &str = "set";

impl WebSettings {
    /// What the page is given: whether there is a password, not its hash, and
    /// the token only on this computer, where alone it works.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn public(mut self, local: bool) -> Self {
        for (secret, told) in [(&mut self.password, false), (&mut self.token, local)] {
            if !told && !secret.is_empty() {
                *secret = HIDDEN.into();
            }
        }
        self
    }

    /// Whether `token` is the token itself, to copy or put in a link.
    pub(crate) fn token_known(&self) -> bool {
        !self.token.is_empty() && self.token != HIDDEN
    }
}

/// The entry the user has to correct.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(Deserialize))]
pub(crate) enum Invalid {
    Port(String),
    Address(String),
    TooMany,
    Entry(String),
    Password,
    CurrentPassword,
}

/// The console as it is now, for the settings page.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(Deserialize))]
pub(crate) struct WebStatus {
    /// The secret entry path in use.
    pub entry: String,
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
        Some(format!("http://127.0.0.1:{}/{}/", local.port(), self.entry))
    }
}

#[derive(Debug, Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(Deserialize))]
pub(crate) enum WebError {
    Invalid(Invalid),
    Save(String),
    Start(String),
}
