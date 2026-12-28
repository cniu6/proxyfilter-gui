//! Addresses that belong to this machine. A connection loop has to come back
//! to this host, so the burst detector only counts destinations listed here.

use parking_lot::RwLock;
use std::collections::HashSet;
use std::net::IpAddr;
use std::time::{Duration, Instant};

/// Interface addresses change rarely; re-read them at most this often.
const REFRESH: Duration = Duration::from_secs(30);

/// Cached set of this host's own interface addresses (loopback excluded,
/// loopback is always local).
#[derive(Default)]
pub(super) struct ThisHost {
    cache: RwLock<Option<(Instant, HashSet<IpAddr>)>>,
}

impl ThisHost {
    /// Whether `ip` is a loopback, unspecified or own interface address.
    pub fn contains(&self, ip: IpAddr) -> bool {
        let ip = ip.to_canonical();
        if ip.is_loopback() || ip.is_unspecified() {
            return true;
        }
        if let Some((at, set)) = self.cache.read().as_ref() {
            if at.elapsed() < REFRESH {
                return set.contains(&ip);
            }
        }
        let set = read_interfaces();
        let hit = set.contains(&ip);
        *self.cache.write() = Some((Instant::now(), set));
        hit
    }

    /// The interface addresses, for a scan that runs on another thread.
    pub fn addresses(&self) -> HashSet<IpAddr> {
        // Fills or refreshes the cache first.
        self.contains(IpAddr::V4(std::net::Ipv4Addr::new(192, 0, 2, 1)));
        self.cache
            .read()
            .as_ref()
            .map(|(_, set)| set.clone())
            .unwrap_or_default()
    }

    /// Replace the cached addresses (tests only; avoids depending on the host).
    #[cfg(test)]
    pub fn set_for_test(&self, ips: &[IpAddr]) {
        *self.cache.write() = Some((Instant::now(), ips.iter().copied().collect()));
    }
}

fn read_interfaces() -> HashSet<IpAddr> {
    crate::nic::list_system_interfaces()
        .into_iter()
        .flat_map(|nic| nic.ipv4.into_iter().chain(nic.ipv6))
        .filter_map(|text| {
            // Some platforms report `addr/prefix` or a `%scope` suffix.
            let bare = text.split(['/', '%']).next().unwrap_or_default();
            bare.parse::<IpAddr>().ok().map(|ip| ip.to_canonical())
        })
        .collect()
}
