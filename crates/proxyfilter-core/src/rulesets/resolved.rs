//! Addresses the engines looked up for names, so that `geoip:` rules can decide
//! a connection that only carries a name. Matching only ever reads this table.
//!
//! Nothing else is remembered: which rule wins and which node carries the flow
//! are decided again every time, so rule edits, new data files and node
//! switching never meet a stale answer here.

use parking_lot::Mutex;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::LazyLock;
use web_time::{Duration, Instant};

/// Names held at once; about half a megabyte when full.
const ENTRIES: usize = 4096;
/// How long an address is used. Every new lookup of the name renews it.
const KEEP: Duration = Duration::from_secs(3600);
/// How long a failed lookup is not tried again.
const RETRY: Duration = Duration::from_secs(30);

type Table = HashMap<Box<str>, (Instant, Option<IpAddr>)>;

static TABLE: LazyLock<Mutex<Table>> = LazyLock::new(Mutex::default);

fn key(name: &str) -> String {
    name.strip_suffix('.').unwrap_or(name).to_lowercase()
}

fn lifetime(address: Option<IpAddr>) -> Duration {
    if address.is_some() {
        KEEP
    } else {
        RETRY
    }
}

fn entry(name: &str) -> Option<Option<IpAddr>> {
    let table = TABLE.lock();
    if table.is_empty() {
        return None;
    }
    let (at, address) = table.get(key(name).as_str())?;
    (at.elapsed() < lifetime(*address)).then_some(*address)
}

/// The address last looked up for `name`.
pub fn address(name: &str) -> Option<IpAddr> {
    entry(name).flatten()
}

/// Whether `name` has an answer, or a recent failure, and needs no lookup now.
pub fn settled(name: &str) -> bool {
    entry(name).is_some()
}

/// Keep what a lookup found. An empty answer counts as a failure. IPv4 goes
/// first, as the published country lists are most complete for it.
pub fn remember(name: &str, addresses: &[IpAddr]) {
    let address = addresses
        .iter()
        .find(|ip| ip.is_ipv4())
        .or_else(|| addresses.first())
        .copied();
    insert(&mut TABLE.lock(), key(name), address, Instant::now());
}

fn insert(table: &mut Table, name: String, address: Option<IpAddr>, now: Instant) {
    if table.len() >= ENTRIES && !table.contains_key(name.as_str()) {
        table.retain(|_, (at, a)| now.saturating_duration_since(*at) < lifetime(*a));
        if table.len() >= ENTRIES {
            // Drop the oldest quarter by count, so a coarse clock cannot clear the table.
            let drop_count = (ENTRIES / 4).max(1).min(table.len());
            let mut ages: Vec<Instant> = table.values().map(|(at, _)| *at).collect();
            let (_, cut, _) = ages.select_nth_unstable(drop_count - 1);
            let cut = *cut;
            let before = table.len();
            table.retain(|_, (at, _)| *at >= cut);
            let mut tied = drop_count.saturating_sub(before - table.len());
            if tied > 0 {
                table.retain(|_, (at, _)| {
                    if tied > 0 && *at == cut {
                        tied -= 1;
                        false
                    } else {
                        true
                    }
                });
            }
        }
    }
    table.insert(name.into(), (now, address));
}

/// For a changed DNS setting: other servers may answer differently.
pub fn forget_all() {
    TABLE.lock().clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_kept_and_bounded() {
        let v4: IpAddr = "203.0.113.5".parse().unwrap();
        let v6: IpAddr = "2001:db8::5".parse().unwrap();
        remember("Both.Resolved.Test.", &[v6, v4]);
        assert_eq!(address("both.resolved.test"), Some(v4));
        remember("none.resolved.test", &[]);
        assert!(settled("none.resolved.test"));
        assert_eq!(address("none.resolved.test"), None);
        assert!(!settled("never.resolved.test"));

        let mut table = Table::default();
        let now = Instant::now();
        for i in 0..ENTRIES * 2 {
            insert(
                &mut table,
                format!("{i}.test"),
                Some(v4),
                now + Duration::from_micros(i as u64),
            );
            assert!(table.len() <= ENTRIES);
        }
        assert!(table.contains_key(format!("{}.test", ENTRIES * 2 - 1).as_str()));
        assert!(!table.contains_key("0.test"));
    }
}
