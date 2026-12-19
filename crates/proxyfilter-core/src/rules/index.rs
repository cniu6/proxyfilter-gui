use super::filters::{Filters, Normalized};
use super::host_index::HostIndex;
use super::{FlowQuery, RoutingRule};
use anyhow::{Context, Result};
use std::collections::HashMap;

/// Index positions are priority ranks; `source` points into the profile's input order.
#[derive(Debug)]
struct IndexedRule {
    source: usize,
    filters: Filters,
}

#[derive(Debug, Default)]
pub(super) struct RuleIndex {
    ranked: Vec<IndexedRule>,
    by_process: HashMap<String, Vec<usize>>,
    /// Rules not tied to one exact process name, filed by destination.
    global: HostIndex,
}

impl RuleIndex {
    /// Compare the actual source fields (not just a hash). Actions, protocol and node
    /// health are read from the new snapshot, never from the cached index.
    pub fn reusable(old: &[RoutingRule], new: &[RoutingRule]) -> bool {
        old.len() == new.len()
            && old.iter().zip(new).all(|(a, b)| {
                a.enabled == b.enabled
                    && a.priority == b.priority
                    && a.processes == b.processes
                    && a.domains == b.domains
                    && a.cidrs == b.cidrs
                    && a.ports == b.ports
                    && a.match_any_host == b.match_any_host
            })
    }

    pub fn compile(rules: &[RoutingRule]) -> Result<Self> {
        // Move small indices, not entire configuration records. Input order breaks ties.
        let order = super::order::evaluation_order(rules);
        let mut index = Self {
            ranked: Vec::with_capacity(rules.len()),
            ..Self::default()
        };
        for source in order {
            let rule = &rules[source];
            let mut filters = Filters::compile(rule).context("规则匹配条件无效")?;
            if !rule.enabled {
                continue;
            }
            let rank = index.ranked.len();
            if filters.processes.is_empty() || filters.has_glob {
                index.global.insert(rank, &filters);
            } else {
                for process in std::mem::take(&mut filters.processes) {
                    let bucket = index.by_process.entry(process).or_default();
                    if bucket.last() != Some(&rank) {
                        bucket.push(rank);
                    }
                }
            }
            index.ranked.push(IndexedRule { source, filters });
        }
        Ok(index)
    }

    pub fn winner<'a>(
        &self,
        rules: &'a [RoutingRule],
        query: &FlowQuery<'_>,
    ) -> Option<&'a RoutingRule> {
        let norm = Normalized::new(query);
        let mut best = self.ranked.len();
        let global = self.global.candidates(&norm, query.dst_ip);
        for bucket in [
            self.by_process.get(&norm.name),
            self.by_process.get(&norm.path),
            Some(&global),
        ]
        .into_iter()
        .flatten()
        {
            for &rank in bucket {
                if rank >= best {
                    break;
                }
                let indexed = &self.ranked[rank];
                if indexed
                    .filters
                    .matches(rules[indexed.source].protocol, query, &norm)
                {
                    best = rank;
                    break;
                }
            }
        }
        self.ranked.get(best).map(|item| &rules[item.source])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RuleAction, TransportProtocol};
    use std::net::IpAddr;

    /// The plain priority-order scan the index must agree with.
    fn linear<'a>(rules: &'a [RoutingRule], query: &FlowQuery<'_>) -> Option<&'a RoutingRule> {
        let norm = Normalized::new(query);
        super::super::order::evaluation_order(rules)
            .into_iter()
            .map(|i| &rules[i])
            .filter(|r| r.enabled)
            .find(|r| {
                let mut f = Filters::compile(r).unwrap();
                // Exact process names are matched by the index buckets; check
                // them here the same way the filter would for a glob.
                let procs = std::mem::take(&mut f.processes);
                let proc_ok = procs.is_empty()
                    || procs.iter().any(|p| {
                        let v = if p.contains('/') {
                            &norm.path
                        } else {
                            &norm.name
                        };
                        !v.is_empty() && (f.has_glob || p == v)
                    });
                if f.has_glob {
                    f.processes = procs;
                    f.matches(r.protocol, query, &norm)
                } else {
                    proc_ok && f.matches(r.protocol, query, &norm)
                }
            })
    }

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
            &items[(self.next() % items.len() as u64) as usize]
        }
    }

    const NAMES: &[&str] = &[
        "a.example",
        "b.example",
        "x.a.example",
        "cdn.net",
        "net",
        "zz.org",
    ];
    const DOMAINS: &[&str] = &[
        "a.example",
        "*.a.example",
        ".example",
        "cdn.net",
        "*.net",
        "*cdn*",
        "zz.org",
        "*.org",
    ];
    const CIDRS: &[&str] = &[
        "10.0.0.0/8",
        "10.1.0.0/16",
        "10.1.2.3",
        "192.168.0.0/24",
        "::ffff:10.0.0.0/104",
        "2001:db8::/32",
        "0.0.0.0/0",
        "8.8.8.0-8.8.8.255",
    ];
    const IPS: &[&str] = &[
        "10.1.2.3",
        "10.9.9.9",
        "192.168.0.7",
        "8.8.8.8",
        "2001:db8::1",
        "::ffff:10.1.2.3",
        "1.1.1.1",
    ];
    const PROCS: &[&str] = &["curl", "firefox", "fire*", "/usr/bin/curl"];

    #[test]
    fn index_picks_the_same_rule_as_a_priority_scan() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for round in 0..300 {
            let rules: Vec<RoutingRule> = (0..(rng.next() % 30 + 1))
                .map(|i| {
                    let mut r = RoutingRule {
                        id: format!("r{i}"),
                        name: format!("r{i}"),
                        enabled: !rng.next().is_multiple_of(10),
                        priority: (rng.next() % 5) as i32,
                        processes: vec![],
                        domains: vec![],
                        cidrs: vec![],
                        ports: vec![],
                        protocol: *rng.pick(&[
                            TransportProtocol::Any,
                            TransportProtocol::Tcp,
                            TransportProtocol::Udp,
                        ]),
                        action: RuleAction::Direct,
                        via_nic: None,
                        nic_missing_policy: Default::default(),
                        udp_action: None,
                        match_any_host: rng.next().is_multiple_of(3),
                        hit_count: 0,
                    };
                    for _ in 0..rng.next() % 3 {
                        r.domains.push(rng.pick(DOMAINS).to_string());
                    }
                    for _ in 0..rng.next() % 3 {
                        r.cidrs.push(rng.pick(CIDRS).to_string());
                    }
                    if rng.next().is_multiple_of(3) {
                        r.ports.push(rng.pick(&["443", "80-90", "53"]).to_string());
                    }
                    if rng.next().is_multiple_of(3) {
                        r.processes.push(rng.pick(PROCS).to_string());
                    }
                    r
                })
                .collect();
            let index = RuleIndex::compile(&rules).unwrap();
            for _ in 0..40 {
                let ip: Option<IpAddr> =
                    (!rng.next().is_multiple_of(4)).then(|| rng.pick(IPS).parse().unwrap());
                let domain = (!rng.next().is_multiple_of(3)).then(|| *rng.pick(NAMES));
                let query = FlowQuery {
                    process_name: rng.pick(&["curl", "firefox", ""]),
                    process_path: rng.pick(&["/usr/bin/curl", ""]),
                    dst_domain: domain,
                    dst_ip: ip,
                    dst_port: *rng.pick(&[443u16, 85, 53, 8080]),
                    protocol: *rng.pick(&[TransportProtocol::Tcp, TransportProtocol::Udp]),
                };
                assert_eq!(
                    index.winner(&rules, &query).map(|r| &r.id),
                    linear(&rules, &query).map(|r| &r.id),
                    "round {round}: {query:?}"
                );
            }
        }
    }
}
