//! What is kept between runs about the addresses in the node lists: where each
//! public address is, and the addresses last seen for each endpoint. All of it
//! is good for 30 days, and is encrypted when the profile is.
use super::*;
use proxyfilter_core::{
    decrypt_bytes, encrypt_bytes, is_encrypted_bytes, DocKind, SessionKeyHandle,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) const FILE: &str = "ip_places.json";
/// How long a place or an address is shown before it is asked about again.
pub(super) const KEEP: u64 = 30 * DAY;
pub(super) const DAY: u64 = 24 * 60 * 60;
pub(super) const MAX_PLACES: usize = 2048;
pub(super) const MAX_ENDPOINTS: usize = 1024;
const MAX_FILE: u64 = 4 * 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct KeptPlace {
    country_code: Option<String>,
    country: Option<String>,
    region: Option<String>,
    city: Option<String>,
    isp: Option<String>,
    asn: Option<String>,
    provider: String,
    pub(super) at: u64,
}

impl KeptPlace {
    pub(super) fn new(a: &Attribution, at: u64) -> Self {
        Self {
            country_code: a.country_code.map(|c| c.as_str().to_owned()),
            country: a.country.clone(),
            region: a.region.clone(),
            city: a.city.clone(),
            isp: a.isp.clone(),
            asn: a.asn.clone(),
            provider: a.provider.to_owned(),
            at,
        }
    }

    pub(super) fn attribution(&self) -> Attribution {
        Attribution {
            country_code: self.country_code.as_deref().and_then(CountryCode::parse),
            country: self.country.clone(),
            region: self.region.clone(),
            city: self.city.clone(),
            isp: self.isp.clone(),
            asn: self.asn.clone(),
            provider: providers::provider_name(&self.provider),
        }
    }

    /// An English answer to a question in another language is only a stand-in.
    pub(super) fn fresh(&self, lang: &str, now: u64) -> bool {
        let keep = if lang != "en" && self.provider == providers::ENGLISH_ONLY {
            DAY
        } else {
            KEEP
        };
        self.at != 0 && now.saturating_sub(self.at) < keep
    }
}

/// The addresses last seen for one endpoint.
#[derive(Clone, Copy, Serialize, Deserialize)]
pub(super) struct Kept {
    pub(super) v4: Option<Ipv4Addr>,
    pub(super) v6: Option<Ipv6Addr>,
    pub(super) at: u64,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Pages {
    /// Keyed by `"<language> <address>"`.
    pub(super) places: HashMap<String, KeptPlace>,
    /// Keyed by endpoint fingerprint.
    pub(super) exits: HashMap<String, Kept>,
    pub(super) servers: HashMap<String, Kept>,
}

#[derive(Default)]
pub(super) struct Shelf {
    pub(super) pages: Pages,
    pub(super) queue: VecDeque<(IpAddr, &'static str)>,
    /// Questions that are queued or on the way.
    pub(super) asking: HashSet<String>,
    pub(super) running: usize,
    pub(super) failed: HashMap<String, Instant>,
    pub(super) dirty: bool,
    pub(super) saving: bool,
}

#[derive(Default)]
pub(super) struct Book {
    pub(super) shelf: Mutex<Shelf>,
    file: OnceLock<(PathBuf, SessionKeyHandle)>,
    writing: Mutex<()>,
}

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub(super) fn key(lang: &str, ip: IpAddr) -> String {
    format!("{lang} {ip}")
}

/// The kept name of a whole path. One node keeps the name it has always had;
/// a chain's covers every hop in order.
pub(super) fn path_print(path: &[Endpoint]) -> String {
    match path {
        [one] => print(one),
        hops => {
            let all: Vec<_> = hops.iter().map(print).collect();
            format!("chain:{}", all.join("+"))
        }
    }
}

/// Every field that changes what a node reaches, as one opaque name. The
/// credentials count, because many providers pick the exit by user name.
pub(super) fn print(endpoint: &Endpoint) -> String {
    let fields = format!(
        "{:?}",
        (
            endpoint.protocol.label(),
            &endpoint.host,
            endpoint.port,
            &endpoint.username,
            &endpoint.password,
            &endpoint.ipsec_psk,
            endpoint.cipher,
            endpoint.tls_skip_verify,
            endpoint.tls_fragment,
            &endpoint.nic,
        )
    );
    Sha256::digest(fields.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Drop the oldest entries past `limit`.
pub(super) fn trim<T>(map: &mut HashMap<String, T>, limit: usize, at: impl Fn(&T) -> u64) {
    while map.len() > limit {
        let Some(oldest) = map
            .iter()
            .min_by_key(|(_, v)| at(v))
            .map(|(k, _)| k.clone())
        else {
            return;
        };
        map.remove(&oldest);
    }
}

impl IpCache {
    /// Read what an earlier run kept in `data_dir`, and keep writing there.
    pub(crate) fn keep_in(&self, data_dir: &Path, session: SessionKeyHandle) {
        let path = data_dir.join(FILE);
        let raw = std::fs::metadata(&path)
            .ok()
            .filter(|meta| meta.is_file() && meta.len() <= MAX_FILE)
            .and_then(|_| std::fs::read(&path).ok());
        let sealed = raw.as_deref().is_some_and(is_encrypted_bytes);
        let pages = raw.as_deref().and_then(|raw| {
            let plain = if sealed {
                session.with_key(|key| {
                    key.and_then(|key| decrypt_bytes(raw, DocKind::Cache, key).ok())
                        .map(|plain| plain.to_vec())
                })?
            } else {
                raw.to_vec()
            };
            serde_json::from_slice::<Pages>(&plain).ok()
        });
        // A file written before the profile was encrypted is sealed now.
        let reseal = raw.is_some() && !sealed && session.is_set();
        if let Some(pages) = pages {
            let mut shelf = self.book.shelf.lock();
            shelf.pages = pages;
            shelf.dirty = reseal;
        }
        let _ = self.book.file.set((path, session));
        self.save();
    }

    /// Write the book now if it changed. Losing it only costs another question.
    pub(crate) fn save(&self) {
        let Some((path, session)) = self.book.file.get() else {
            return;
        };
        let _one = self.book.writing.lock();
        let plain = {
            let mut shelf = self.book.shelf.lock();
            shelf.saving = false;
            if !std::mem::take(&mut shelf.dirty) {
                return;
            }
            serde_json::to_vec(&shelf.pages)
        };
        let Ok(plain) = plain else { return };
        let bytes = session.with_key(|key| match key {
            Some(key) => encrypt_bytes(&plain, DocKind::Cache, key).ok(),
            None => Some(plain),
        });
        if let Some(bytes) = bytes {
            if let Err(error) = crate::core::private_file::write_private(path, &bytes) {
                tracing::warn!(kind = ?error.kind(), "address book not written");
            }
        }
    }

    /// Write again, after the profile's encryption changed.
    pub(crate) fn rewrite(&self) {
        self.book.shelf.lock().dirty = true;
        self.save();
    }

    /// Gather changes for a second, then write them off the caller's thread.
    pub(super) fn save_soon(self: &Arc<Self>) {
        {
            let mut shelf = self.book.shelf.lock();
            shelf.dirty = true;
            if shelf.saving {
                return;
            }
            shelf.saving = true;
        }
        let Some((runtime, _)) = self.worker.get() else {
            return self.save();
        };
        let weak = Arc::downgrade(self);
        runtime.spawn(async move {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if let Some(cache) = weak.upgrade() {
                tokio::task::spawn_blocking(move || cache.save());
            }
        });
    }
}

#[cfg(test)]
mod tests;
