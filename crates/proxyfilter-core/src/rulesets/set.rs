//! Lookup tables for many names and prefixes at once.

use regex::{RegexSet, RegexSetBuilder};
use std::collections::HashSet;
use std::net::IpAddr;

/// A compiled set of domain patterns and address ranges.
#[derive(Debug, Default)]
pub struct DestSet {
    full: HashSet<Box<str>>,
    suffix: HashSet<Box<str>>,
    keywords: Vec<Box<str>>,
    regex: Vec<RegexSet>,
    /// Sorted and merged, so that a binary search answers.
    v4: Vec<(u32, u32)>,
    v6: Vec<(u128, u128)>,
    entries: usize,
}

#[derive(Default)]
pub(super) struct Builder {
    set: DestSet,
    patterns: Vec<String>,
}

impl Builder {
    pub fn full(&mut self, name: &str) {
        self.set.entries += 1;
        self.set.full.insert(name.to_lowercase().into());
    }

    /// The name and its subdomains.
    pub fn suffix(&mut self, name: &str) {
        self.set.entries += 1;
        self.set.suffix.insert(name.to_lowercase().into());
    }

    pub fn keyword(&mut self, word: &str) {
        self.set.entries += 1;
        self.set.keywords.push(word.to_lowercase().into());
    }

    pub fn regex(&mut self, pattern: &str) {
        self.patterns.push(pattern.to_owned());
    }

    /// `false` when the prefix length does not fit the address.
    pub fn net(&mut self, ip: IpAddr, prefix: u32) -> bool {
        match ip {
            IpAddr::V4(ip) if prefix <= 32 => {
                let host = u32::MAX.checked_shr(prefix).unwrap_or(0);
                let start = u32::from(ip) & !host;
                self.set.v4.push((start, start | host));
            }
            IpAddr::V6(ip) if prefix <= 128 => {
                let host = u128::MAX.checked_shr(prefix).unwrap_or(0);
                let start = u128::from(ip) & !host;
                self.set.v6.push((start, start | host));
            }
            _ => return false,
        }
        self.set.entries += 1;
        true
    }

    /// The finished set and how many regular expressions could not be used.
    pub fn build(self) -> (DestSet, usize) {
        let Self { mut set, patterns } = self;
        let usable: Vec<String> = patterns
            .iter()
            .filter(|p| matcher(std::slice::from_ref(*p)).is_some())
            .cloned()
            .collect();
        let mut unusable = patterns.len() - usable.len();
        if !usable.is_empty() {
            compile_chunks(&usable, &mut set.regex, &mut set.entries, &mut unusable);
        }
        merge(&mut set.v4, |end| end.checked_add(1));
        merge(&mut set.v6, |end| end.checked_add(1));
        (set, unusable)
    }
}

/// The most sets one destination set compiles, which bounds what a huge list of
/// expressions can cost in memory and in matching time.
const MAX_REGEX_SETS: usize = 16;

/// Compile `patterns` into one or more bounded `RegexSet`s instead of dropping
/// the whole group when their combined size exceeds the per-set limit.
fn compile_chunks(
    patterns: &[String],
    out: &mut Vec<RegexSet>,
    entries: &mut usize,
    unusable: &mut usize,
) {
    if patterns.is_empty() {
        return;
    }
    if out.len() >= MAX_REGEX_SETS {
        *unusable += patterns.len();
        return;
    }
    if let Some(compiled) = matcher(patterns) {
        *entries += patterns.len();
        out.push(compiled);
        return;
    }
    if patterns.len() == 1 {
        *unusable += 1;
        return;
    }
    let mid = patterns.len() / 2;
    compile_chunks(&patterns[..mid], out, entries, unusable);
    compile_chunks(&patterns[mid..], out, entries, unusable);
}

fn matcher(patterns: &[String]) -> Option<RegexSet> {
    RegexSetBuilder::new(patterns)
        .case_insensitive(true)
        .size_limit(1 << 20)
        .build()
        .ok()
}

fn merge<T: Ord + Copy>(ranges: &mut Vec<(T, T)>, after: impl Fn(T) -> Option<T>) {
    ranges.sort_unstable();
    ranges.dedup_by(|next, kept| {
        // Overlapping or touching ranges become one.
        let joins = after(kept.1).is_none_or(|limit| next.0 <= limit);
        if joins {
            kept.1 = kept.1.max(next.1);
        }
        joins
    });
    ranges.shrink_to_fit();
}

fn within<T: Ord + Copy>(ranges: &[(T, T)], value: T) -> bool {
    let above = ranges.partition_point(|range| range.0 <= value);
    above > 0 && value <= ranges[above - 1].1
}

impl DestSet {
    /// Entries read into the set.
    pub fn len(&self) -> usize {
        self.entries
    }

    pub fn is_empty(&self) -> bool {
        self.entries == 0
    }

    /// Whether any entry is an address range, so that a name alone may not do.
    pub fn has_addresses(&self) -> bool {
        !self.v4.is_empty() || !self.v6.is_empty()
    }

    /// `host` is lower-case and without a trailing dot.
    pub fn matches_host(&self, host: &str) -> bool {
        if self.full.contains(host) {
            return true;
        }
        if !self.suffix.is_empty() {
            let mut rest = host;
            loop {
                if self.suffix.contains(rest) {
                    return true;
                }
                match rest.split_once('.') {
                    Some((_, tail)) => rest = tail,
                    None => break,
                }
            }
        }
        self.keywords.iter().any(|k| host.contains(&**k))
            || self.regex.iter().any(|r| r.is_match(host))
    }

    pub fn matches_ip(&self, ip: IpAddr) -> bool {
        match ip.to_canonical() {
            IpAddr::V4(v4) => {
                within(&self.v4, u32::from(v4)) || within(&self.v6, u128::from(v4.to_ipv6_mapped()))
            }
            IpAddr::V6(v6) => within(&self.v6, u128::from(v6)),
        }
    }
}
