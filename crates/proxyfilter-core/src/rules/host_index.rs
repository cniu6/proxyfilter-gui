//! Destination lookup for rules that are not tied to one exact process name.
//!
//! Each rule is filed under what its destination condition needs: exact
//! domains in a hash map, domain suffixes in a hash map keyed by the suffix,
//! address prefixes in one hash map per prefix length, and rules without a
//! destination condition (or with a substring keyword) in a short list that
//! every flow checks. A flow then only looks at the rules its host can match,
//! instead of every rule in order. Candidates are still confirmed with the
//! rule's full filter and taken in priority order, so the winner is the same
//! one the linear scan would pick.

use super::filters::{best_trigram, regional_names, Domain, Filters, Normalized};
use ipnet::IpNet;
use std::collections::HashMap;
use std::net::IpAddr;

/// Ranks are positions in priority order; lists stay sorted and duplicate-free.
pub(super) fn push(list: &mut Vec<usize>, rank: usize) {
    if list.last() != Some(&rank) {
        list.push(rank);
    }
}

/// Most keys name a single rule, so that case needs no extra allocation;
/// a million-domain list would otherwise cost a heap block per domain.
#[derive(Debug)]
pub(super) enum Ranks {
    One(usize),
    Many(Vec<usize>),
}

impl Ranks {
    pub fn add(&mut self, rank: usize) {
        match self {
            Self::One(first) if *first == rank => {}
            Self::One(first) => *self = Self::Many(vec![*first, rank]),
            Self::Many(list) => push(list, rank),
        }
    }

    #[inline]
    pub fn as_slice(&self) -> &[usize] {
        match self {
            Self::One(rank) => std::slice::from_ref(rank),
            Self::Many(list) => list.as_slice(),
        }
    }

    /// Shrink any multi-item vector to exact capacity once compilation finishes.
    pub fn shrink(&mut self) {
        if let Self::Many(list) = self {
            list.shrink_to_fit();
        }
    }
}

pub(super) fn file_str(map: &mut HashMap<Box<str>, Ranks>, key: &str, rank: usize) {
    match map.get_mut(key) {
        Some(ranks) => ranks.add(rank),
        None => {
            map.insert(key.into(), Ranks::One(rank));
        }
    }
}

pub(super) fn file_trigram(map: &mut HashMap<[u8; 3], Ranks>, key: [u8; 3], rank: usize) {
    match map.get_mut(&key) {
        Some(ranks) => ranks.add(rank),
        None => {
            map.insert(key, Ranks::One(rank));
        }
    }
}

#[derive(Debug, Default)]
struct Prefixes<K> {
    /// Prefix length -> masked network -> sorted ranks.
    by_len: HashMap<u8, HashMap<K, Ranks>>,
    /// Lengths in use, longest first (order does not affect the result).
    lens: Vec<u8>,
}

impl<K: std::hash::Hash + Eq + Copy> Prefixes<K> {
    fn insert(&mut self, len: u8, key: K, rank: usize) {
        if !self.lens.contains(&len) {
            self.lens.push(len);
            self.lens.sort_unstable_by(|a, b| b.cmp(a));
        }
        let table = self.by_len.entry(len).or_default();
        match table.get_mut(&key) {
            Some(ranks) => ranks.add(rank),
            None => {
                table.insert(key, Ranks::One(rank));
            }
        }
    }

    #[inline]
    fn visit(&self, key_for: impl Fn(u8) -> K, mut f: impl FnMut(&[usize])) {
        for &len in &self.lens {
            if let Some(ranks) = self.by_len[&len].get(&key_for(len)) {
                f(ranks.as_slice());
            }
        }
    }

    fn shrink(&mut self) {
        self.lens.shrink_to_fit();
        for table in self.by_len.values_mut() {
            for ranks in table.values_mut() {
                ranks.shrink();
            }
            table.shrink_to_fit();
        }
        self.by_len.shrink_to_fit();
    }
}

fn v4_mask(len: u8) -> u32 {
    if len == 0 {
        0
    } else {
        u32::MAX << (32 - u32::from(len))
    }
}

fn v6_mask(len: u8) -> u128 {
    if len == 0 {
        0
    } else {
        u128::MAX << (128 - u32::from(len))
    }
}

#[derive(Debug, Default)]
pub(super) struct HostIndex {
    exact: HashMap<Box<str>, Ranks>,
    suffix: HashMap<Box<str>, Ranks>,
    keywords: HashMap<[u8; 3], Ranks>,
    /// `name.*` rules, by name; the second table also covers subdomains.
    regional: HashMap<Box<str>, Ranks>,
    regional_suffix: HashMap<Box<str>, Ranks>,
    v4: Prefixes<u32>,
    v6: Prefixes<u128>,
    /// Sorted ranks of rules with no destination condition or a `<3`-char/non-ASCII keyword.
    always: Vec<usize>,
}

impl HostIndex {
    /// File one rule. Call in increasing rank order.
    pub fn insert(&mut self, rank: usize, filters: &Filters) {
        let domains = filters.domain_patterns();
        let nets = filters.networks();
        // Sets are not filed by key: every flow asks them.
        if (domains.is_empty() && nets.is_empty()) || filters.has_sets() {
            push(&mut self.always, rank);
            return;
        }
        // A rule with domains needs a domain match, unless either is enough.
        let by_domain = !domains.is_empty();
        let by_address = domains.is_empty() || filters.either_host();
        if by_domain {
            for domain in domains {
                match domain {
                    Domain::Exact(name) => file_str(&mut self.exact, name, rank),
                    Domain::Suffix(name) => file_str(&mut self.suffix, name, rank),
                    Domain::Regional { name, subdomains } => {
                        let table = if *subdomains {
                            &mut self.regional_suffix
                        } else {
                            &mut self.regional
                        };
                        file_str(table, name, rank);
                    }
                    Domain::Keyword(kw) => match best_trigram(kw) {
                        Some(tri) => file_trigram(&mut self.keywords, tri, rank),
                        None => push(&mut self.always, rank),
                    },
                }
            }
        }
        if by_address {
            for net in nets {
                match net {
                    IpNet::V4(n) => self.v4.insert(n.prefix_len(), u32::from(n.network()), rank),
                    IpNet::V6(n) => self
                        .v6
                        .insert(n.prefix_len(), u128::from(n.network()), rank),
                }
            }
        }
    }

    pub fn shrink(&mut self) {
        for r in self.exact.values_mut() {
            r.shrink();
        }
        for r in self.suffix.values_mut() {
            r.shrink();
        }
        for r in self.keywords.values_mut() {
            r.shrink();
        }
        for r in self.regional.values_mut() {
            r.shrink();
        }
        for r in self.regional_suffix.values_mut() {
            r.shrink();
        }
        self.v4.shrink();
        self.v6.shrink();
        self.always.shrink_to_fit();
    }

    /// Visit every sorted candidate bucket this flow's destination could match,
    /// with zero heap allocations and zero cloning of `self.always`.
    #[inline]
    pub fn visit_buckets(
        &self,
        norm: &Normalized<'_>,
        ip: Option<IpAddr>,
        mut visit: impl FnMut(&[usize]),
    ) {
        if let Some(host) = norm.domain.as_deref() {
            if let Some(ranks) = self.exact.get(host) {
                visit(ranks.as_slice());
            }
            if !self.suffix.is_empty() {
                let mut rest = host;
                loop {
                    if let Some(ranks) = self.suffix.get(rest) {
                        visit(ranks.as_slice());
                    }
                    match rest.split_once('.') {
                        Some((_, tail)) => rest = tail,
                        None => break,
                    }
                }
            }
            if !self.regional.is_empty() || !self.regional_suffix.is_empty() {
                for name in regional_names(host) {
                    if let Some(ranks) = self.regional.get(name) {
                        visit(ranks.as_slice());
                    }
                    let mut rest = name;
                    loop {
                        if let Some(ranks) = self.regional_suffix.get(rest) {
                            visit(ranks.as_slice());
                        }
                        match rest.split_once('.') {
                            Some((_, tail)) => rest = tail,
                            None => break,
                        }
                    }
                }
            }
            if !self.keywords.is_empty() && host.len() >= 3 {
                for win in host.as_bytes().windows(3) {
                    if let Some(ranks) = self.keywords.get(win) {
                        visit(ranks.as_slice());
                    }
                }
            }
        }
        if let Some(ip) = ip {
            match ip.to_canonical() {
                IpAddr::V4(v4) => {
                    let bits = u32::from(v4);
                    self.v4.visit(|len| bits & v4_mask(len), &mut visit);
                    if !self.v6.by_len.is_empty() {
                        let mapped = u128::from(v4.to_ipv6_mapped());
                        self.v6.visit(|len| mapped & v6_mask(len), &mut visit);
                    }
                }
                IpAddr::V6(v6) => {
                    let bits = u128::from(v6);
                    self.v6.visit(|len| bits & v6_mask(len), &mut visit);
                }
            }
        }
        if !self.always.is_empty() {
            visit(&self.always);
        }
    }
}
