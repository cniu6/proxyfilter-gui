use super::filters::{best_trigram, Filters, Normalized};
use super::host_index::{file_str, file_trigram, push, HostIndex, Ranks};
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
    by_process_name: HashMap<Box<str>, Ranks>,
    by_process_path: HashMap<Box<str>, Ranks>,
    name_globs: HashMap<[u8; 3], Ranks>,
    path_globs: HashMap<[u8; 3], Ranks>,
    short_name_globs: Vec<usize>,
    short_path_globs: Vec<usize>,
    /// Rules with no process condition, filed by destination.
    global: HostIndex,
    /// Ranks of rules with a domain condition, in priority order.
    by_domain: Vec<usize>,
    /// Ranks of rules whose sets hold addresses, in priority order.
    by_address_set: Vec<usize>,
    /// The rule set data the filters were read from.
    generation: u64,
}

impl RuleIndex {
    fn file_exact_process(&mut self, pattern: &str, rank: usize) {
        if pattern.contains('/') {
            file_str(&mut self.by_process_path, pattern, rank);
        } else {
            file_str(&mut self.by_process_name, pattern, rank);
        }
    }
    /// Whether the rule set data has not changed since this was compiled.
    pub fn current(&self) -> bool {
        self.generation == crate::rulesets::generation()
    }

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
            generation: crate::rulesets::generation(),
            ..Self::default()
        };
        for source in order {
            let rule = &rules[source];
            let mut filters = Filters::compile(rule).context("规则匹配条件无效")?;
            if !rule.enabled {
                continue;
            }
            let rank = index.ranked.len();
            if filters.has_domains() {
                index.by_domain.push(rank);
            }
            if filters.looks_up_names() {
                index.by_address_set.push(rank);
            }
            if filters.processes.is_empty() {
                index.global.insert(rank, &filters);
            } else if !filters.has_glob {
                for process in std::mem::take(&mut filters.processes) {
                    index.file_exact_process(&process, rank);
                }
            } else {
                for pattern in &filters.processes {
                    if !pattern.contains(['*', '?']) {
                        index.file_exact_process(pattern, rank);
                    } else if pattern.contains('/') {
                        match best_trigram(pattern) {
                            Some(tri) => file_trigram(&mut index.path_globs, tri, rank),
                            None => push(&mut index.short_path_globs, rank),
                        }
                    } else {
                        match best_trigram(pattern) {
                            Some(tri) => file_trigram(&mut index.name_globs, tri, rank),
                            None => push(&mut index.short_name_globs, rank),
                        }
                    }
                }
            }
            index.ranked.push(IndexedRule { source, filters });
        }
        index.ranked.shrink_to_fit();
        for r in index.by_process_name.values_mut() {
            r.shrink();
        }
        for r in index.by_process_path.values_mut() {
            r.shrink();
        }
        for r in index.name_globs.values_mut() {
            r.shrink();
        }
        for r in index.path_globs.values_mut() {
            r.shrink();
        }
        index.short_name_globs.shrink_to_fit();
        index.short_path_globs.shrink_to_fit();
        index.global.shrink();
        index.by_domain.shrink_to_fit();
        index.by_address_set.shrink_to_fit();
        Ok(index)
    }

    /// Whether some rule with a domain condition would be tried before the
    /// winner and meets every other condition, so knowing the domain could
    /// change the decision. Rules below priority `floor` never decide. A long
    /// list is not walked to its end: past `DOMAIN_SCAN` rules the answer is
    /// simply yes.
    pub fn domain_matters(
        &self,
        rules: &[RoutingRule],
        query: &FlowQuery<'_>,
        floor: Option<i32>,
    ) -> bool {
        const DOMAIN_SCAN: usize = 2048;
        if self.by_domain.is_empty() {
            return false;
        }
        let norm = Normalized::new(query);
        let best = self.winner_rank(rules, query);
        for (seen, &rank) in self.by_domain.iter().enumerate() {
            let item = &self.ranked[rank];
            let rule = &rules[item.source];
            if rank >= best || floor.is_some_and(|p| p > rule.priority) {
                return false;
            }
            if seen >= DOMAIN_SCAN || item.filters.matches_but_domain(rule, query, &norm) {
                return true;
            }
        }
        false
    }

    pub fn uses_address_sets(&self) -> bool {
        !self.by_address_set.is_empty()
    }

    /// Whether some rule with address sets would be tried before the winner and
    /// meets every other condition, so the name's address could change the
    /// decision. Rules below priority `floor` never decide.
    pub fn address_matters(
        &self,
        rules: &[RoutingRule],
        query: &FlowQuery<'_>,
        floor: Option<i32>,
    ) -> bool {
        if self.by_address_set.is_empty() {
            return false;
        }
        let norm = Normalized::new(query);
        let best = self.winner_rank(rules, query);
        self.by_address_set
            .iter()
            .take_while(|&&rank| rank < best)
            .map(|&rank| &self.ranked[rank])
            .take_while(|item| floor.is_none_or(|p| p <= rules[item.source].priority))
            .any(|item| {
                item.filters
                    .matches_but_address(&rules[item.source], query, &norm)
            })
    }

    pub fn winner<'a>(
        &self,
        rules: &'a [RoutingRule],
        query: &FlowQuery<'_>,
    ) -> Option<&'a RoutingRule> {
        self.ranked
            .get(self.winner_rank(rules, query))
            .map(|item| &rules[item.source])
    }

    /// Rank of the first matching rule, or the number of rules without one.
    fn winner_rank(&self, rules: &[RoutingRule], query: &FlowQuery<'_>) -> usize {
        let norm = Normalized::new(query);
        let mut best = self.ranked.len();
        let mut check_slice = |slice: &[usize]| {
            for &rank in slice {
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
        };

        if !norm.name.is_empty() {
            if let Some(ranks) = self.by_process_name.get(norm.name.as_ref()) {
                check_slice(ranks.as_slice());
            }
        }
        if !norm.path.is_empty() {
            if let Some(ranks) = self.by_process_path.get(norm.path.as_ref()) {
                check_slice(ranks.as_slice());
            }
        }
        if !norm.name.is_empty() {
            if !self.name_globs.is_empty() && norm.name.len() >= 3 {
                for win in norm.name.as_bytes().windows(3) {
                    if let Some(ranks) = self.name_globs.get(win) {
                        check_slice(ranks.as_slice());
                    }
                }
            }
            if !self.short_name_globs.is_empty() {
                check_slice(&self.short_name_globs);
            }
        }
        if !norm.path.is_empty() {
            if !self.path_globs.is_empty() && norm.path.len() >= 3 {
                for win in norm.path.as_bytes().windows(3) {
                    if let Some(ranks) = self.path_globs.get(win) {
                        check_slice(ranks.as_slice());
                    }
                }
            }
            if !self.short_path_globs.is_empty() {
                check_slice(&self.short_path_globs);
            }
        }
        self.global
            .visit_buckets(&norm, query.dst_ip, &mut check_slice);
        best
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
                        !v.is_empty() && (f.has_glob || **p == **v)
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
    const PROCS: &[&str] = &[
        "curl",
        "firefox",
        "fire*",
        "f*",
        "*ox",
        "worker-76-*.exe",
        "/usr/bin/curl",
        "/usr/*/curl",
    ];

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
                        udp_egress: None,
                        match_any_host: rng.next().is_multiple_of(3),
                        group: None,
                        tags: vec![],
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
                    for _ in 0..rng.next() % 3 {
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
                    process_name: rng.pick(&["curl", "firefox", "worker-76-x64.exe", ""]),
                    process_path: rng.pick(&["/usr/bin/curl", "/usr/local/curl", ""]),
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

    #[test]
    fn trigram_index_matches_short_utf8_multi_star_and_bucket_ties() {
        let mk = |id: &str, priority: i32, processes: &[&str], domains: &[&str]| RoutingRule {
            id: id.into(),
            name: id.into(),
            enabled: true,
            priority,
            processes: processes.iter().map(|s| (*s).to_owned()).collect(),
            domains: domains.iter().map(|s| (*s).to_owned()).collect(),
            cidrs: vec![],
            ports: vec![],
            protocol: TransportProtocol::Any,
            action: RuleAction::Direct,
            via_nic: None,
            nic_missing_policy: Default::default(),
            udp_action: None,
            udp_egress: None,
            match_any_host: false,
            group: None,
            tags: vec![],
            hit_count: 0,
        };
        let rules = vec![
            mk("short", 10, &["*x*"], &[]),
            mk("utf8-proc", 10, &["*微信*"], &[]),
            mk("multi-star", 10, &["*wk*76*exe"], &[]),
            mk("kw-tie-first", 20, &[], &["*api-99*"]),
            mk("exact-tie-second", 20, &[], &["v1.api-99.example.test"]),
            mk("utf8-dom", 15, &[], &["*中文*"]),
        ];
        let index = RuleIndex::compile(&rules).unwrap();
        let queries = [
            FlowQuery {
                process_name: "fox.exe",
                process_path: "",
                dst_domain: None,
                dst_ip: None,
                dst_port: 443,
                protocol: TransportProtocol::Tcp,
            },
            FlowQuery {
                process_name: "微信.exe",
                process_path: "",
                dst_domain: None,
                dst_ip: None,
                dst_port: 443,
                protocol: TransportProtocol::Tcp,
            },
            FlowQuery {
                process_name: "my-wk-node-76-x64.exe",
                process_path: "",
                dst_domain: None,
                dst_ip: None,
                dst_port: 443,
                protocol: TransportProtocol::Tcp,
            },
            FlowQuery {
                process_name: "app",
                process_path: "",
                dst_domain: Some("v1.api-99.example.test"),
                dst_ip: None,
                dst_port: 443,
                protocol: TransportProtocol::Tcp,
            },
            FlowQuery {
                process_name: "app",
                process_path: "",
                dst_domain: Some("sub.中文.example.test"),
                dst_ip: None,
                dst_port: 443,
                protocol: TransportProtocol::Tcp,
            },
        ];
        for q in &queries {
            assert_eq!(
                index.winner(&rules, q).map(|r| r.id.as_str()),
                linear(&rules, q).map(|r| r.id.as_str()),
                "mismatch for {q:?}"
            );
        }
        // Earlier rule in the same priority bucket must win tie-breaks even when
        // another bucket (exact domain) also matches at the same priority.
        assert_eq!(
            index.winner(&rules, &queries[3]).map(|r| r.id.as_str()),
            Some("kw-tie-first")
        );
    }

    #[test]
    fn exact_name_and_path_buckets_do_not_cross_match() {
        let mut r = RoutingRule {
            id: "name-only".into(),
            name: "name-only".into(),
            enabled: true,
            priority: 10,
            processes: vec!["curl.exe".into()],
            ..Default::default()
        };
        r.action = RuleAction::Block;
        let rules = vec![r];
        let index = RuleIndex::compile(&rules).unwrap();
        let query = FlowQuery {
            process_name: "wrapper.exe",
            process_path: "curl.exe",
            dst_domain: None,
            dst_ip: None,
            dst_port: 443,
            protocol: TransportProtocol::Tcp,
        };
        assert!(!super::super::program_matches(
            &rules[0].processes,
            query.process_name,
            query.process_path
        ));
        assert_eq!(linear(&rules, &query).map(|r| r.id.as_str()), None);
        assert_eq!(index.winner(&rules, &query).map(|r| r.id.as_str()), None);
    }
}
