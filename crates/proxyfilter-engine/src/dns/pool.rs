//! Bounded, in-memory domain <-> FakeIP mapping with LRU eviction.
//!
//! A domain keeps the same address while it stays mapped. Mappings idle past
//! the TTL, or evicted for capacity, release their addresses for reuse; a flow
//! to an address that is inside the pool but no longer mapped must fail closed.

use ipnet::{Ipv4Net, Ipv6Net};
use parking_lot::Mutex;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Entry {
    v4: Option<Ipv4Addr>,
    v6: Option<Ipv6Addr>,
    last: Option<Instant>,
    tick: u64,
}

#[derive(Default)]
struct Inner {
    by_domain: HashMap<String, Entry>,
    by_ip: HashMap<IpAddr, String>,
    /// Least recently used first.
    order: BTreeMap<u64, String>,
    tick: u64,
    next_v4: u64,
    next_v6: u64,
    free_v4: VecDeque<Ipv4Addr>,
    free_v6: VecDeque<Ipv6Addr>,
    evictions: u64,
}

pub struct FakePool {
    v4: Ipv4Net,
    v6: Option<Ipv6Net>,
    v4_hosts: u64,
    v6_hosts: u64,
    capacity: usize,
    ttl: Duration,
    inner: Mutex<Inner>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PoolStats {
    pub mappings: usize,
    pub capacity: usize,
    pub evictions: u64,
}

impl FakePool {
    pub fn new(
        v4: Ipv4Net,
        v6: Option<Ipv6Net>,
        max_mappings: usize,
        ttl: Duration,
    ) -> anyhow::Result<Self> {
        // Offset 1 (e.g. 198.18.0.1) stays free: DNS sent there is answered locally.
        let v4_hosts = (1u64 << (32 - u32::from(v4.prefix_len()))).saturating_sub(3);
        let v6_hosts = v6.map_or(0, |net| {
            let bits = 128 - u32::from(net.prefix_len());
            if bits >= 32 {
                u64::from(u32::MAX)
            } else {
                (1u64 << bits).saturating_sub(3)
            }
        });
        let capacity = max_mappings
            .min(usize::try_from(v4_hosts).unwrap_or(usize::MAX))
            .min(if v6.is_some() {
                usize::try_from(v6_hosts).unwrap_or(usize::MAX)
            } else {
                usize::MAX
            });
        anyhow::ensure!(capacity > 0, "FakeIP 地址池容量为零");
        Ok(Self {
            v4,
            v6,
            v4_hosts,
            v6_hosts,
            capacity,
            ttl,
            inner: Mutex::new(Inner {
                next_v4: 2,
                next_v6: 2,
                ..Inner::default()
            }),
        })
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn has_v6(&self) -> bool {
        self.v6.is_some()
    }

    /// Whether `ip` lies inside a configured pool, mapped or not.
    pub fn contains(&self, ip: IpAddr) -> bool {
        match ip.to_canonical() {
            IpAddr::V4(v4) => self.v4.contains(&v4),
            IpAddr::V6(v6) => self.v6.is_some_and(|net| net.contains(&v6)),
        }
    }

    /// Whether `ip` is the pool's first host address (reserved for the TUN adapter).
    pub fn is_gateway(&self, ip: IpAddr) -> bool {
        match ip.to_canonical() {
            IpAddr::V4(v4) => u32::from(v4) == u32::from(self.v4.network()).wrapping_add(1),
            IpAddr::V6(v6) => self
                .v6
                .is_some_and(|net| u128::from(v6) == u128::from(net.network()) + 1),
        }
    }

    pub fn len(&self) -> usize {
        self.inner.lock().by_domain.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Address for `domain` in the requested family, allocating if needed.
    pub fn map(&self, domain: &str, want_v6: bool) -> Option<IpAddr> {
        self.map_at(domain, want_v6, Instant::now())
    }

    pub(crate) fn map_at(&self, domain: &str, want_v6: bool, now: Instant) -> Option<IpAddr> {
        let domain = domain.trim_end_matches('.').to_ascii_lowercase();
        if domain.is_empty() || (want_v6 && self.v6.is_none()) {
            return None;
        }
        let mut inner = self.inner.lock();
        self.purge(&mut inner, now);
        if !inner.by_domain.contains_key(&domain) {
            while inner.by_domain.len() >= self.capacity {
                if !Self::evict_oldest(&mut inner) {
                    return None;
                }
            }
            inner.by_domain.insert(domain.clone(), Entry::default());
        }
        let existing = inner.by_domain.get(&domain).and_then(|e| {
            if want_v6 {
                e.v6.map(IpAddr::V6)
            } else {
                e.v4.map(IpAddr::V4)
            }
        });
        let ip = match existing {
            Some(ip) => ip,
            None => {
                let fresh = if want_v6 {
                    self.alloc_v6(&mut inner).map(IpAddr::V6)
                } else {
                    self.alloc_v4(&mut inner).map(IpAddr::V4)
                };
                let Some(ip) = fresh else {
                    // Never leave an address-less entry that holds capacity.
                    if inner
                        .by_domain
                        .get(&domain)
                        .is_some_and(|e| e.v4.is_none() && e.v6.is_none())
                    {
                        inner.by_domain.remove(&domain);
                    }
                    return None;
                };
                inner.by_ip.insert(ip, domain.clone());
                if let Some(entry) = inner.by_domain.get_mut(&domain) {
                    match ip {
                        IpAddr::V4(v4) => entry.v4 = Some(v4),
                        IpAddr::V6(v6) => entry.v6 = Some(v6),
                    }
                }
                ip
            }
        };
        Self::touch(&mut inner, &domain, now);
        Some(ip)
    }

    /// Domain behind a fake address, refreshing its lifetime. `None` for an
    /// address that was never allocated, expired or was evicted.
    pub fn lookup(&self, ip: IpAddr) -> Option<String> {
        self.lookup_at(ip, Instant::now())
    }

    pub(crate) fn lookup_at(&self, ip: IpAddr, now: Instant) -> Option<String> {
        let ip = ip.to_canonical();
        let mut inner = self.inner.lock();
        self.purge(&mut inner, now);
        let domain = inner.by_ip.get(&ip)?.clone();
        Self::touch(&mut inner, &domain, now);
        Some(domain)
    }

    pub fn stats(&self) -> PoolStats {
        let inner = self.inner.lock();
        PoolStats {
            mappings: inner.by_domain.len(),
            capacity: self.capacity,
            evictions: inner.evictions,
        }
    }

    fn touch(inner: &mut Inner, domain: &str, now: Instant) {
        inner.tick += 1;
        let tick = inner.tick;
        if let Some(entry) = inner.by_domain.get_mut(domain) {
            if entry.last.is_some() {
                inner.order.remove(&entry.tick);
            }
            entry.tick = tick;
            entry.last = Some(now);
            inner.order.insert(tick, domain.to_owned());
        }
    }

    /// Drop idle mappings; `order` is sorted by last use so only the front is checked.
    fn purge(&self, inner: &mut Inner, now: Instant) {
        while let Some((_, domain)) = inner.order.first_key_value() {
            let idle = inner
                .by_domain
                .get(domain)
                .and_then(|e| e.last)
                .is_none_or(|last| now.saturating_duration_since(last) >= self.ttl);
            if !idle || !Self::evict_oldest(inner) {
                break;
            }
        }
    }

    fn evict_oldest(inner: &mut Inner) -> bool {
        let Some((_, domain)) = inner.order.pop_first() else {
            return false;
        };
        inner.evictions += 1;
        if let Some(entry) = inner.by_domain.remove(&domain) {
            if let Some(v4) = entry.v4 {
                inner.by_ip.remove(&IpAddr::V4(v4));
                inner.free_v4.push_back(v4);
            }
            if let Some(v6) = entry.v6 {
                inner.by_ip.remove(&IpAddr::V6(v6));
                inner.free_v6.push_back(v6);
            }
        }
        true
    }

    fn alloc_v4(&self, inner: &mut Inner) -> Option<Ipv4Addr> {
        if inner.next_v4 <= self.v4_hosts + 1 {
            let ip =
                Ipv4Addr::from(u32::from(self.v4.network()).wrapping_add(inner.next_v4 as u32));
            inner.next_v4 += 1;
            return Some(ip);
        }
        inner.free_v4.pop_front()
    }

    fn alloc_v6(&self, inner: &mut Inner) -> Option<Ipv6Addr> {
        let net = self.v6?;
        if inner.next_v6 <= self.v6_hosts + 1 {
            let ip = Ipv6Addr::from(u128::from(net.network()) + u128::from(inner.next_v6));
            inner.next_v6 += 1;
            return Some(ip);
        }
        inner.free_v6.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pool(prefix: u8, max: usize, ttl: u64) -> FakePool {
        FakePool::new(
            format!("198.18.0.0/{prefix}").parse().unwrap(),
            Some("fdfe:dcba:9876::/64".parse().unwrap()),
            max,
            Duration::from_secs(ttl),
        )
        .unwrap()
    }

    #[test]
    fn same_domain_is_stable_and_skips_network_address() {
        let p = pool(24, 100, 60);
        let a = p.map("a.example", false).unwrap();
        let b = p.map("b.example", false).unwrap();
        assert_eq!(a, "198.18.0.2".parse::<IpAddr>().unwrap());
        assert_ne!(a, b);
        assert_eq!(p.map("a.example", false), Some(a));
        assert_eq!(p.lookup(b).as_deref(), Some("b.example"));
        assert!(p.contains(a) && !p.contains("198.20.0.1".parse().unwrap()));
        assert!(p.contains("::ffff:198.18.0.77".parse().unwrap()));
        assert!(p.is_gateway("198.18.0.1".parse().unwrap()));
        assert!(p.is_gateway("fdfe:dcba:9876::1".parse().unwrap()));
        assert!(!p.is_gateway(a));
    }

    #[test]
    fn v4_and_v6_share_one_mapping_per_domain() {
        let p = pool(24, 100, 60);
        let v4 = p.map("dual.example", false).unwrap();
        let v6 = p.map("dual.example", true).unwrap();
        assert!(v4.is_ipv4() && v6.is_ipv6());
        assert_eq!(p.len(), 1);
        assert_eq!(p.lookup(v6).as_deref(), Some("dual.example"));
        assert_eq!(p.lookup(v4).as_deref(), Some("dual.example"));
        assert!(p.contains(v6));
    }

    #[test]
    fn no_v6_pool_means_no_v6_answers() {
        let p = FakePool::new(
            "198.18.0.0/24".parse().unwrap(),
            None,
            10,
            Duration::from_secs(60),
        )
        .unwrap();
        assert_eq!(p.map("x.example", true), None);
        assert!(!p.has_v6());
    }

    #[test]
    fn lru_eviction_releases_oldest_and_recycles_address() {
        let p = pool(24, 3, 3600);
        let first = p.map("1.example", false).unwrap();
        for name in ["2.example", "3.example"] {
            p.map(name, false).unwrap();
        }
        // Refresh the oldest so "2.example" becomes least recently used.
        assert!(p.lookup(first).is_some());
        let four = p.map("4.example", false).unwrap();
        assert_eq!(p.len(), 3);
        assert_eq!(p.lookup(first).as_deref(), Some("1.example"));
        assert_eq!(p.lookup(four).as_deref(), Some("4.example"));
        // "2.example" was evicted and its address recycled to "4.example".
        assert!(p.map("3.example", false).is_some());
        assert_eq!(p.len(), 3);
    }

    #[test]
    fn lookup_refreshes_lru_and_protects_active_mappings() {
        let p = pool(24, 3, 3600);
        let hot = p.map("hot.example", false).unwrap();
        let cold1 = p.map("cold1.example", false).unwrap();
        let cold2 = p.map("cold2.example", false).unwrap();
        // Repeatedly touching the oldest mapping via reverse lookup must keep it
        // alive across continuous pool churn.
        for i in 0..10 {
            assert_eq!(p.lookup(hot).as_deref(), Some("hot.example"));
            let _ = p.map(&format!("temp{i}.example"), false).unwrap();
            assert_eq!(p.len(), 3);
        }
        assert_eq!(p.lookup(hot).as_deref(), Some("hot.example"));
        assert!(p.lookup(cold1).is_none());
        assert!(p.lookup(cold2).is_none());
        assert_eq!(p.stats().evictions, 10);

        // IPv4-mapped IPv6 and dual-stack v6 lookups also refresh LRU recency.
        let dual_p = pool(24, 2, 3600);
        let d1_v4 = dual_p.map("dual1.example", false).unwrap();
        let d1_v6 = dual_p.map("dual1.example", true).unwrap();
        let d2_v4 = dual_p.map("dual2.example", false).unwrap();
        assert_eq!(dual_p.lookup(d1_v6).as_deref(), Some("dual1.example"));
        let _d3 = dual_p.map("dual3.example", false).unwrap();
        assert_eq!(dual_p.lookup(d1_v4).as_deref(), Some("dual1.example"));
        assert!(dual_p.lookup(d2_v4).is_none());

        let mapped_v4 = match d1_v4 {
            IpAddr::V4(v4) => IpAddr::V6(v4.to_ipv6_mapped()),
            IpAddr::V6(_) => unreachable!(),
        };
        assert_eq!(dual_p.lookup(mapped_v4).as_deref(), Some("dual1.example"));
        let _d4 = dual_p.map("dual4.example", false).unwrap();
        assert_eq!(dual_p.lookup(d1_v4).as_deref(), Some("dual1.example"));
        assert_eq!(dual_p.stats().evictions, 2);
    }

    #[test]
    fn exhaustion_clamps_capacity_and_never_hands_out_duplicates() {
        // /24 has 253 usable hosts (no .0, .1 or .255) even if 10_000 are requested.
        let p = pool(24, 10_000, 3600);
        assert_eq!(p.capacity(), 253);
        let mut seen = std::collections::HashSet::new();
        for i in 0..1000 {
            let ip = p.map(&format!("h{i}.example"), false).unwrap();
            assert!(p.contains(ip));
            let live = p.lookup(ip).unwrap();
            assert_eq!(live, format!("h{i}.example"));
            seen.insert(ip);
        }
        assert!(seen.len() <= 253);
        assert_eq!(p.len(), 253);
        // Every live address maps back to exactly one domain.
        let inner = p.inner.lock();
        assert_eq!(inner.by_ip.len(), inner.by_domain.len());
    }

    #[test]
    fn idle_mappings_expire_and_fail_closed() {
        let p = pool(24, 10, 60);
        let t0 = Instant::now();
        let ip = p.map_at("old.example", false, t0).unwrap();
        assert_eq!(
            p.lookup_at(ip, t0 + Duration::from_secs(59)).as_deref(),
            Some("old.example")
        );
        // The lookup above refreshed the lifetime.
        assert!(p.lookup_at(ip, t0 + Duration::from_secs(118)).is_some());
        assert!(p.lookup_at(ip, t0 + Duration::from_secs(300)).is_none());
        assert!(p.contains(ip), "expired address stays inside the pool");
        assert!(p.is_empty());
    }

    #[test]
    fn zero_capacity_is_rejected() {
        assert!(FakePool::new("198.18.0.0/24".parse().unwrap(), None, 0, Duration::ZERO).is_err());
    }

    #[test]
    fn map_normalizes_case_and_trailing_dot() {
        let p = pool(24, 100, 60);
        let a = p.map("Mixed.Example.", false).unwrap();
        let b = p.map("mixed.example", false).unwrap();
        assert_eq!(a, b);
        assert_eq!(p.len(), 1);
        assert_eq!(p.lookup(a).as_deref(), Some("mixed.example"));
    }
}
