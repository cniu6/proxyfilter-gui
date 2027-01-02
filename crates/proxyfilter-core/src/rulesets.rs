//! Destination sets that a rule names instead of spelling out: `geosite:code`,
//! `geoip:code` and `list:name`. The data is downloaded on the user's request
//! and read here from local files; nothing is fetched by this module.
//!
//! A term whose data is not there matches nothing, so a rule never widens
//! because a download is missing.

mod dat;
mod list;
pub mod resolved;
mod set;
#[cfg(test)]
mod tests;

pub use set::DestSet;

use crate::issue::Issue;
use anyhow::{ensure, Result};
use parking_lot::{Mutex, RwLock};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};

/// A list the user subscribed to.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RuleList {
    /// What rules write after `list:`.
    pub name: String,
    pub url: String,
}

/// Names must be usable in a rule and distinct; addresses must be HTTPS.
pub fn validate_lists(lists: &[RuleList]) -> Result<()> {
    let mut names = HashSet::new();
    for list in lists {
        ensure!(
            valid_name(&list.name) && names.insert(list.name.to_lowercase()),
            Issue::RuleListName
        );
        ensure!(
            list.url.len() <= 2048
                && list.url.starts_with("https://")
                && !list
                    .url
                    .chars()
                    .any(|c| c.is_whitespace() || c.is_control()),
            Issue::RuleListUrl
        );
    }
    Ok(())
}

/// The folder the data is downloaded to, inside the data directory.
pub const DIRECTORY: &str = "rule-sets";
pub const GEOSITE_FILE: &str = "geosite.dat";
pub const GEOIP_FILE: &str = "geoip.dat";

/// A list is kept under its address, so that a changed address is a new file.
pub fn list_file(url: &str) -> String {
    use sha2::Digest;
    let digest = sha2::Sha256::digest(url.as_bytes());
    let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    format!("list-{hex}.txt")
}

/// Where the downloaded data is. A missing file leaves its terms empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuleDataFiles {
    /// v2fly `dlc.dat`.
    pub geosite: Option<PathBuf>,
    /// v2fly `geoip.dat`.
    pub geoip: Option<PathBuf>,
    /// Subscribed lists by the name rules use.
    pub lists: Vec<(String, PathBuf)>,
    /// Size and age of the files, so that a replaced file counts as a change.
    stamps: Vec<(u64, std::time::Duration)>,
}

impl RuleDataFiles {
    /// What of the data for `lists` has been downloaded to `data_dir`.
    pub fn in_dir(data_dir: &Path, lists: &[RuleList]) -> Self {
        let dir = data_dir.join(DIRECTORY);
        let mut stamps = Vec::new();
        let mut present = |name: &str| {
            let path = dir.join(name);
            let meta = std::fs::metadata(&path).ok().filter(|m| m.is_file())?;
            let age = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
            stamps.push((meta.len(), age.unwrap_or_default()));
            Some(path)
        };
        let geosite = present(GEOSITE_FILE);
        let geoip = present(GEOIP_FILE);
        let lists = lists
            .iter()
            .filter_map(|list| Some((list.name.clone(), present(&list_file(&list.url))?)))
            .collect();
        Self {
            geosite,
            geoip,
            lists,
            stamps,
        }
    }
}

/// One set term, as written in a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetTerm<'a> {
    /// `geosite:code` or `geosite:code@attribute`.
    GeoSite {
        code: &'a str,
        attribute: Option<&'a str>,
    },
    /// `geoip:code`.
    GeoIp(&'a str),
    /// `list:name`.
    List(&'a str),
}

impl<'a> SetTerm<'a> {
    /// `None` when `text` is not a set term at all; `Some(None)` when it starts
    /// like one and is malformed.
    pub fn parse(text: &'a str) -> Option<Option<Self>> {
        let (kind, rest) = text.trim().split_once(':')?;
        if kind.eq_ignore_ascii_case("geosite") {
            let (code, attribute) = match rest.split_once('@') {
                Some((code, attribute)) => (code, Some(attribute)),
                None => (rest, None),
            };
            let ok = valid_name(code) && attribute.is_none_or(valid_name);
            Some(ok.then_some(Self::GeoSite { code, attribute }))
        } else if kind.eq_ignore_ascii_case("geoip") {
            Some(valid_name(rest).then_some(Self::GeoIp(rest)))
        } else if kind.eq_ignore_ascii_case("list") {
            Some(valid_name(rest).then_some(Self::List(rest)))
        } else {
            None
        }
    }

    /// One spelling per set, so that the same set is read once.
    fn key(self) -> String {
        match self {
            Self::GeoSite { code, attribute } => {
                let code = code.to_lowercase();
                match attribute {
                    Some(attribute) => format!("geosite:{code}@{}", attribute.to_lowercase()),
                    None => format!("geosite:{code}"),
                }
            }
            Self::GeoIp(code) => format!("geoip:{}", code.to_lowercase()),
            Self::List(name) => format!("list:{}", name.to_lowercase()),
        }
    }
}

/// Whether the rule names its destinations through a set, which only the
/// matcher can look up: an engine that hands conditions to the system cannot.
pub fn rule_uses_sets(rule: &crate::RoutingRule) -> bool {
    rule.domains
        .iter()
        .chain(&rule.cidrs)
        .any(|term| SetTerm::parse(term).is_some())
}

/// Whether an enabled rule names data that is not there, so that the condition
/// matches nothing for now.
pub fn any_missing(rules: &[crate::RoutingRule]) -> bool {
    rules
        .iter()
        .filter(|rule| rule.enabled)
        .flat_map(|rule| rule.domains.iter().chain(&rule.cidrs))
        .any(|term| matches!(SetTerm::parse(term), Some(Some(t)) if lookup(t).is_none()))
}

/// Codes, attributes and list names: what fits after the colon.
pub fn valid_name(name: &str) -> bool {
    (1..=64).contains(&name.chars().count())
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '!' | '.'))
}

#[derive(Default)]
struct Registry {
    files: RuleDataFiles,
    read: Mutex<HashMap<String, Option<Arc<DestSet>>>>,
}

static ACTIVE: LazyLock<RwLock<Arc<Registry>>> = LazyLock::new(Default::default);
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Make `files` the data every rule compiled from now on reads. Nothing changes
/// when they are the files already in use.
pub fn install(files: RuleDataFiles) {
    let mut active = ACTIVE.write();
    if active.files == files {
        return;
    }
    *active = Arc::new(Registry {
        files,
        read: Mutex::default(),
    });
    GENERATION.fetch_add(1, Ordering::Release);
}

/// Changes on every [`install`], so that compiled rules know they are stale.
pub fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

/// The set behind a term, or `None` when its data is not there.
pub fn lookup(term: SetTerm<'_>) -> Option<Arc<DestSet>> {
    let registry = Arc::clone(&ACTIVE.read());
    let key = term.key();
    if let Some(cached) = registry.read.lock().get(&key) {
        return cached.clone();
    }
    // Read and parse rule files outside the mutex so concurrent lookups never stall.
    let loaded = load(&registry.files, term).map(Arc::new);
    let mut read = registry.read.lock();
    read.entry(key).or_insert_with(|| loaded.clone()).clone()
}

fn load(files: &RuleDataFiles, term: SetTerm<'_>) -> Option<DestSet> {
    match term {
        SetTerm::GeoSite { code, attribute } => {
            let bytes = std::fs::read(files.geosite.as_ref()?).ok()?;
            dat::geosite(&bytes, code, attribute)
        }
        SetTerm::GeoIp(code) => {
            let bytes = std::fs::read(files.geoip.as_ref()?).ok()?;
            dat::geoip(&bytes, code)
        }
        SetTerm::List(name) => {
            let name = name.to_lowercase();
            let (_, path) = files.lists.iter().find(|l| l.0.to_lowercase() == name)?;
            let text = std::fs::read_to_string(path).ok()?;
            Some(list::parse(&text).set)
        }
    }
}

/// How many entries of a downloaded list can be used, and how many lines were
/// of a kind that rules cannot express.
pub fn list_counts(text: &str) -> (usize, usize) {
    let parsed = list::parse(text);
    (parsed.set.len(), parsed.skipped)
}

/// Whether the bytes are a GeoSite or GeoIP file with at least one entry.
pub fn looks_like_dat(bytes: &[u8]) -> bool {
    dat::entries(bytes).is_some_and(|count| count > 0)
}
