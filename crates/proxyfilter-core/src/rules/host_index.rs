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

use super::filters::{Domain, Filters, Normalized};
use ipnet::IpNet;
use std::collections::HashMap;
use std::net::IpAddr;

/// Ranks are positions in priority order; lists stay sorted and duplicate-free.
fn push(list: &mut Vec<usize>, rank: usize) {
    if list.last() != Some(&rank) {
        list.push(rank);
    }
}

/// Most keys name a single rule, so that case needs no extra allocation;
/// a million-domain list would otherwise cost a heap block per domain.
#[derive(Debug)]
enum Ranks {
    One(usize),
    Many(Vec<usize>),
}

impl Ranks {
    fn add(&mut self, rank: usize) {
        match self {
            Self::One(first) if *first == rank => {}
            Self::One(first) => *self = Self::Many(vec![*first, rank]),
            Self::Many(list) => push(list, rank),
        }
    }

    fn extend_into(&self, out: &mut Vec<usize>) {
        match self {
            Self::One(rank) => out.push(*rank),
            Self::Many(list) => out.extend_from_slice(list),
        }
    }
}

fn file(map: &mut HashMap<Box<str>, Ranks>, key: &str, rank: usize) {
    match map.get_mut(key) {
        Some(ranks) => ranks.add(rank),
        None => {
            map.insert(key.into(), Ranks::One(rank));
        }
    }
}

#[derive(Debug, Default)]
struct Prefixes<K> {
    /// Prefix length -> masked network -> ranks.
    by_len: HashMap<u8, HashMap<K, Vec<usize>>>,
    /// Lengths in use, longest first (order does not affect the result).
    lens: Vec<u8>,
}

impl<K: std::hash::Hash + Eq + Copy> Prefixes<K> {
    fn insert(&mut self, len: u8, key: K, rank: usize) {
        if !self.lens.contains(&len) {
            self.lens.push(len);
            self.lens.sort_unstable_by(|a, b| b.cmp(a));
        }
        push(
            self.by_len.entry(len).or_default().entry(key).or_default(),
            rank,
        );
    }

    fn collect(&self, out: &mut Vec<usize>, key_for: impl Fn(u8) -> K) {
        for &len in &self.lens {
            if let Some(ranks) = self.by_len[&len].get(&key_for(len)) {
                out.extend_from_slice(ranks);
            }
        }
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
    v4: Prefixes<u32>,
    v6: Prefixes<u128>,
    /// Rules every flow must check: no destination condition, or a keyword.
    always: Vec<usize>,
}

impl HostIndex {
    /// File one rule. Call in increasing rank order.
    pub fn insert(&mut self, rank: usize, filters: &Filters) {
        let domains = filters.domain_patterns();
        let nets = filters.networks();
        if domains.is_empty() && nets.is_empty() {
            push(&mut self.always, rank);
            return;
        }
        // A rule with domains needs a domain match, unless either is enough.
        let by_domain = !domains.is_empty();
        let by_address = domains.is_empty() || filters.either_host();
        if by_domain {
            for domain in domains {
                match domain {
                    Domain::Exact(name) => file(&mut self.exact, name, rank),
                    Domain::Suffix(name) => file(&mut self.suffix, name, rank),
                    Domain::Keyword(_) => push(&mut self.always, rank),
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

    /// Sorted, duplicate-free ranks of every rule this flow's host could match.
    pub fn candidates(&self, norm: &Normalized, ip: Option<IpAddr>) -> Vec<usize> {
        let mut out = self.always.clone();
        if let Some(host) = norm.domain.as_deref() {
            if let Some(ranks) = self.exact.get(host) {
                ranks.extend_into(&mut out);
            }
            if !self.suffix.is_empty() {
                // `a.b.c` can match suffixes `a.b.c`, `b.c` and `c`.
                let mut rest = host;
                loop {
                    if let Some(ranks) = self.suffix.get(rest) {
                        ranks.extend_into(&mut out);
                    }
                    match rest.split_once('.') {
                        Some((_, tail)) => rest = tail,
                        None => break,
                    }
                }
            }
        }
        if let Some(ip) = ip {
            // Rules may be written for the IPv4 form of a mapped address.
            let canonical = ip.to_canonical();
            for addr in [ip, canonical] {
                match addr {
                    IpAddr::V4(v4) => {
                        let bits = u32::from(v4);
                        self.v4.collect(&mut out, |len| bits & v4_mask(len));
                    }
                    IpAddr::V6(v6) => {
                        let bits = u128::from(v6);
                        self.v6.collect(&mut out, |len| bits & v6_mask(len));
                    }
                }
                if canonical == ip {
                    break;
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}
