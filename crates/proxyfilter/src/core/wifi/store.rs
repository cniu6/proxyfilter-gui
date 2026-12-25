//! Atomic, independent persistence for the Wi-Fi preference. It lives beside
//! `config.toml` in the data directory but is a separate file: Wi-Fi choices
//! never enter the routing config or an imported profile. A failed write is a
//! real error -- callers never report "saved" unless this returned Ok.

use crate::core::net_check::{parse_host_port, DEFAULT_CHECK_TARGET};
use proxyfilter_engine::wifi::{Candidate, DEFAULT_POLL_SECS, MAX_POLL_SECS, MIN_POLL_SECS};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const FILE_NAME: &str = "wifi.toml";
const MAX_BYTES: u64 = 256 * 1024;

/// Persisted settings. `enabled` defaults to false; absent/corrupt files yield
/// defaults in memory without ever overwriting the original on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WifiConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_poll")]
    pub poll_secs: u16,
    #[serde(default = "default_check_connectivity")]
    pub check_connectivity: bool,
    #[serde(default = "default_check_target")]
    pub check_target: String,
    /// Per adapter key (opaque adapter id) -> ordered saved-network ids. Index
    /// order is priority: earlier entries are preferred.
    #[serde(default)]
    pub adapters: Vec<AdapterPreference>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdapterPreference {
    pub id: String,
    pub networks: Vec<String>,
}

fn default_poll() -> u16 {
    DEFAULT_POLL_SECS
}

fn default_check_connectivity() -> bool {
    true
}

fn default_check_target() -> String {
    DEFAULT_CHECK_TARGET.to_owned()
}

impl Default for WifiConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            poll_secs: DEFAULT_POLL_SECS,
            check_connectivity: default_check_connectivity(),
            check_target: default_check_target(),
            adapters: Vec::new(),
        }
    }
}

impl WifiConfig {
    /// Clamp schema-range values read from disk or set by the UI. Invalid ids
    /// are rejected, not silently rewritten, and duplicate adapter/network
    /// entries cannot create ambiguous priorities.
    pub fn normalize(&mut self) {
        self.poll_secs = self.poll_secs.clamp(MIN_POLL_SECS, MAX_POLL_SECS);
        let trimmed = self.check_target.trim();
        if trimmed.is_empty() || parse_host_port(trimmed).is_none() {
            self.check_target = default_check_target();
        } else if trimmed.len() != self.check_target.len() {
            self.check_target = trimmed.to_owned();
        }
        for a in &mut self.adapters {
            let mut seen = std::collections::HashSet::new();
            a.networks.retain(|n| {
                !n.is_empty()
                    && n.chars().count() <= 256
                    && !n.chars().any(char::is_control)
                    && seen.insert(n.clone())
            });
            a.networks
                .truncate(proxyfilter_engine::wifi::MAX_NETWORKS_PER_ADAPTER);
        }
        let mut adapters = std::collections::HashSet::new();
        self.adapters.retain(|a| {
            !a.id.is_empty()
                && a.id.chars().count() <= 256
                && !a.id.chars().any(char::is_control)
                && adapters.insert(a.id.clone())
        });
        self.adapters
            .truncate(proxyfilter_engine::wifi::MAX_ADAPTERS);
    }

    /// Priority candidates for one adapter, from stored order.
    pub fn candidates(&self, adapter_id: &str) -> Vec<Candidate> {
        self.adapters
            .iter()
            .find(|a| a.id == adapter_id)
            .map(|a| {
                a.networks
                    .iter()
                    .enumerate()
                    .map(|(i, id)| Candidate {
                        network_id: id.clone(),
                        // Earlier (index 0) means higher priority.
                        priority: (a.networks.len() - i) as i32,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Replace the ordered network list for an adapter, creating the entry if
    /// absent. Only ids previously seen in a snapshot should be passed.
    pub fn set_networks(&mut self, adapter_id: &str, networks: Vec<String>) {
        if let Some(a) = self.adapters.iter_mut().find(|a| a.id == adapter_id) {
            a.networks = networks;
        } else {
            self.adapters.push(AdapterPreference {
                id: adapter_id.to_owned(),
                networks,
            });
        }
        self.normalize();
    }
}

/// Owner of the Wi-Fi settings file. Symlinks are refused both on read and
/// write so an attacker cannot redirect the file outside the data directory.
pub struct WifiStore {
    path: PathBuf,
}

impl WifiStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join(FILE_NAME),
        }
    }

    /// Load settings, returning the default (in memory) on missing or corrupt
    /// files. The original file is never touched here.
    pub fn load(&self) -> WifiConfig {
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::{
                FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
            };
            // Allow a concurrent save to rename its new file over this one.
            options
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE);
        }
        let Ok(file) = options.open(&self.path) else {
            return WifiConfig::default();
        };
        let Ok(meta) = file.metadata() else {
            return WifiConfig::default();
        };
        if !meta.is_file() {
            return WifiConfig::default();
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
            if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return WifiConfig::default();
            }
        }
        let mut bytes = Vec::new();
        if file.take(MAX_BYTES + 1).read_to_end(&mut bytes).is_err()
            || bytes.len() as u64 > MAX_BYTES
        {
            return WifiConfig::default();
        }
        let text = match std::str::from_utf8(&bytes) {
            Ok(t) => t,
            Err(_) => return WifiConfig::default(),
        };
        let mut cfg: WifiConfig = match toml::from_str(text) {
            Ok(c) => c,
            Err(_) => return WifiConfig::default(),
        };
        cfg.normalize();
        cfg
    }

    /// Atomically persist settings. Uses a temp file in the same directory and
    /// rename; never reports success unless the replace actually completed.
    pub fn save(&self, cfg: &WifiConfig) -> Result<(), SaveError> {
        if self.path.is_symlink() {
            return Err(SaveError::UnsafePath);
        }
        let text = toml::to_string_pretty(cfg).map_err(|_| SaveError::Encode)?;
        let dir = self.path.parent().unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(dir).map_err(|_| SaveError::Io)?;
        if text.len() as u64 > MAX_BYTES {
            return Err(SaveError::Encode);
        }
        let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|_| SaveError::Io)?;
        file.write_all(text.as_bytes()).map_err(|_| SaveError::Io)?;
        file.as_file().sync_all().map_err(|_| SaveError::Io)?;
        file.persist(&self.path).map_err(|_| SaveError::Io)?;
        Ok(())
    }
}

/// Stable save failures; the UI maps these to localized text, never to raw IO.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveError {
    UnsafePath,
    Encode,
    Io,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_disabled_with_30s_poll() {
        let cfg = WifiConfig::default();
        assert!(!cfg.enabled);
        assert_eq!(cfg.poll_secs, DEFAULT_POLL_SECS);
    }

    #[test]
    fn normalize_clamps_poll_and_drops_bad_ids() {
        let mut cfg = WifiConfig {
            poll_secs: 9999,
            adapters: vec![AdapterPreference {
                id: "wlan0".into(),
                networks: vec!["A".into(), "".into(), "B".into()],
            }],
            ..Default::default()
        };
        cfg.normalize();
        assert_eq!(cfg.poll_secs, MAX_POLL_SECS);
        assert_eq!(cfg.adapters[0].networks, vec!["A", "B"]);
    }

    #[test]
    fn normalize_rejects_duplicates_and_control_characters() {
        let mut cfg = WifiConfig {
            adapters: vec![
                AdapterPreference {
                    id: "en0".into(),
                    networks: vec!["A".into(), "A\nB".into(), "A".into(), "B".into()],
                },
                AdapterPreference {
                    id: "en0".into(),
                    networks: vec!["C".into()],
                },
            ],
            ..Default::default()
        };
        cfg.normalize();
        assert_eq!(cfg.adapters.len(), 1);
        assert_eq!(cfg.adapters[0].networks, vec!["A", "B"]);
    }

    #[test]
    fn priority_order_matches_network_order() {
        let cfg = WifiConfig {
            adapters: vec![AdapterPreference {
                id: "wlan0".into(),
                networks: vec!["A".into(), "B".into(), "C".into()],
            }],
            ..Default::default()
        };
        let c = cfg.candidates("wlan0");
        assert_eq!(c[0].network_id, "A");
        assert_eq!(c[0].priority, 3);
        assert_eq!(c[2].priority, 1);
        assert!(cfg.candidates("other").is_empty());
    }

    #[test]
    fn roundtrip_save_load() {
        let dir = tempfile::tempdir().unwrap();
        let store = WifiStore::new(dir.path());
        let cfg = WifiConfig {
            enabled: true,
            poll_secs: 45,
            check_connectivity: false,
            check_target: "127.0.0.1:8080".into(),
            adapters: vec![AdapterPreference {
                id: "wlan0".into(),
                networks: vec!["Home".into()],
            }],
        };
        store.save(&cfg).unwrap();
        assert_eq!(store.load(), cfg);
    }

    #[test]
    fn legacy_toml_without_connectivity_fields_loads_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        fs::write(
            &path,
            "enabled = true\npoll_secs = 20\n\n[[adapters]]\nid = \"wlan0\"\nnetworks = [\"Home\"]\n",
        )
        .unwrap();
        let store = WifiStore::new(dir.path());
        let loaded = store.load();
        assert!(loaded.enabled);
        assert_eq!(loaded.poll_secs, 20);
        assert!(loaded.check_connectivity);
        assert_eq!(loaded.check_target, DEFAULT_CHECK_TARGET);
        assert_eq!(loaded.adapters[0].networks, vec!["Home"]);
    }

    #[test]
    fn normalize_trims_and_resets_invalid_check_target() {
        let mut cfg = WifiConfig {
            check_target: "  example.com:443  ".into(),
            ..Default::default()
        };
        cfg.normalize();
        assert_eq!(cfg.check_target, "example.com:443");
        cfg.check_target = "not valid".into();
        cfg.normalize();
        assert_eq!(cfg.check_target, DEFAULT_CHECK_TARGET);
        cfg.check_target = "   ".into();
        cfg.normalize();
        assert_eq!(cfg.check_target, DEFAULT_CHECK_TARGET);
    }

    #[test]
    fn corrupt_file_falls_back_without_rewrite() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        fs::write(&path, b"not valid toml ][").unwrap();
        let store = WifiStore::new(dir.path());
        assert_eq!(store.load(), WifiConfig::default());
        // Original bytes untouched.
        assert_eq!(fs::read(&path).unwrap(), b"not valid toml ][");
    }
}
