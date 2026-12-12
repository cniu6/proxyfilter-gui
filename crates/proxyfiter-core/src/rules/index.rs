use super::filters::{Filters, Normalized};
use super::{FlowQuery, RoutingRule};
use anyhow::{Context, Result};
use std::cmp::Reverse;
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
    global: Vec<usize>,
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
            })
    }

    pub fn compile(rules: &[RoutingRule]) -> Result<Self> {
        // Move small indices, not entire configuration records. Input order breaks ties.
        let mut order: Vec<_> = (0..rules.len()).collect();
        order.sort_unstable_by_key(|&i| (Reverse(rules[i].priority), i));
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
                index.global.push(rank);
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
        for bucket in [
            self.by_process.get(&norm.name),
            self.by_process.get(&norm.path),
            Some(&self.global),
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
