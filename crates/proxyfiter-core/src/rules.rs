//! Pure, ordered rule evaluation. Selectors in a field are alternatives. Different
//! fields are conjunctive, so unavailable metadata cannot satisfy a required field.
mod filters;
mod policy;
#[cfg(test)]
mod tests;

use crate::model::{EngineMode, ProxyNode, RoutingRule, RuleAction, TransportProtocol};
use anyhow::{Context, Result};
use arc_swap::ArcSwap;
use filters::{Filters, Normalized};
use parking_lot::Mutex;
pub use policy::validate_rules;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

/// Available flow metadata. The engine never resolves addresses or opens sockets.
#[derive(Debug, Clone)]
pub struct FlowQuery<'a> {
    pub process_name: &'a str,
    pub process_path: &'a str,
    pub dst_domain: Option<&'a str>,
    pub dst_ip: Option<IpAddr>,
    pub dst_port: u16,
    pub protocol: TransportProtocol,
}

/// Decision for a flow, including adaptive resolution and local evaluation time.
#[derive(Debug, Clone)]
pub struct MatchOutcome {
    pub rule_id: String,
    pub rule_name: String,
    pub action: RuleAction,
    pub preferred_engine: Option<EngineMode>,
    pub eval_ns: u64,
}

#[derive(Debug)]
struct CompiledRule {
    id: String,
    name: String,
    protocol: TransportProtocol,
    preferred_engine: Option<EngineMode>,
    action: RuleAction,
    filters: Filters,
}

/// Immutable routing and proxy configuration with per-rule shared live counters.
#[derive(Debug)]
pub struct CompiledRuleSnapshot {
    pub version: u64,
    rules: Vec<CompiledRule>,
    process_index: HashMap<String, Vec<usize>>,
    global_indices: Vec<usize>,
    hits: HashMap<String, Arc<AtomicU64>>,
    proxies: HashMap<String, ProxyNode>,
    default_action: RuleAction,
    invalid: bool,
}

impl CompiledRuleSnapshot {
    /// Infallible compatibility entry point. Malformed input blocks all flows.
    /// Use [`validate_rules`] before applying changes to report configuration errors.
    pub fn compile(
        version: u64,
        rules: Vec<RoutingRule>,
        proxies: Vec<ProxyNode>,
        default_action: RuleAction,
    ) -> Self {
        Self::build(version, rules, proxies, default_action, None)
            .unwrap_or_else(|_| Self::blocked(version))
    }

    fn blocked(version: u64) -> Self {
        Self {
            version,
            rules: Vec::new(),
            process_index: HashMap::new(),
            global_indices: Vec::new(),
            hits: HashMap::new(),
            proxies: HashMap::new(),
            default_action: RuleAction::Block,
            invalid: true,
        }
    }

    fn build(
        version: u64,
        mut rules: Vec<RoutingRule>,
        proxies: Vec<ProxyNode>,
        default_action: RuleAction,
        previous: Option<&Self>,
    ) -> Result<Self> {
        policy::validate_actions(&rules, &proxies, &default_action)?;
        // Stable sort keeps the editor's order on ties, including across index buckets.
        rules.sort_by_key(|rule| Reverse(rule.priority));
        let mut snapshot = Self {
            version,
            rules: Vec::with_capacity(rules.len()),
            process_index: HashMap::new(),
            global_indices: Vec::new(),
            hits: HashMap::with_capacity(rules.len()),
            proxies: proxies.into_iter().map(|p| (p.id.clone(), p)).collect(),
            default_action,
            invalid: false,
        };
        for raw in rules {
            let mut filters = Filters::compile(&raw).context("规则匹配条件无效")?;
            let hits = previous
                .and_then(|snap| snap.hits.get(&raw.id))
                .cloned()
                .unwrap_or_else(|| Arc::new(AtomicU64::new(raw.hit_count)));
            snapshot.hits.insert(raw.id.clone(), hits);
            if !raw.enabled {
                continue;
            }
            let idx = snapshot.rules.len();
            if filters.processes.is_empty() || filters.has_glob {
                snapshot.global_indices.push(idx);
            } else {
                for process in filters.processes.drain(..) {
                    let bucket = snapshot.process_index.entry(process).or_default();
                    if bucket.last() != Some(&idx) {
                        bucket.push(idx);
                    }
                }
            }
            snapshot.rules.push(CompiledRule {
                id: raw.id,
                name: raw.name,
                protocol: raw.protocol,
                preferred_engine: raw.preferred_engine,
                action: raw.action,
                filters,
            });
        }
        Ok(snapshot)
    }

    /// Evaluate a real flow and count one hit for the winning rule.
    pub fn evaluate(&self, query: &FlowQuery<'_>) -> MatchOutcome {
        self.decide(query, true)
    }

    /// Evaluate the same policy without changing hit counts.
    pub fn preview(&self, query: &FlowQuery<'_>) -> MatchOutcome {
        self.decide(query, false)
    }

    fn decide(&self, query: &FlowQuery<'_>, count: bool) -> MatchOutcome {
        let start = Instant::now();
        let norm = Normalized::new(query);
        let mut best = self.rules.len();
        let buckets = [
            self.process_index.get(&norm.name),
            self.process_index.get(&norm.path),
            Some(&self.global_indices),
        ];
        for bucket in buckets.into_iter().flatten() {
            for &idx in bucket {
                if idx >= best {
                    break;
                }
                let rule = &self.rules[idx];
                if rule.filters.matches(rule.protocol, query, &norm) {
                    best = idx;
                    break;
                }
            }
        }
        let (id, name, action, preferred_engine) = if let Some(rule) = self.rules.get(best) {
            if count {
                let _ = self.hits[&rule.id]
                    .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1));
            }
            (
                rule.id.as_str(),
                rule.name.as_str(),
                &rule.action,
                rule.preferred_engine,
            )
        } else if self.invalid {
            (
                "invalid",
                "规则配置无效，已阻断",
                &self.default_action,
                None,
            )
        } else {
            ("default", "默认兜底策略", &self.default_action, None)
        };
        MatchOutcome {
            rule_id: id.to_owned(),
            rule_name: name.to_owned(),
            action: policy::resolve(action, query.protocol, &self.proxies),
            preferred_engine,
            eval_ns: start.elapsed().as_nanos() as u64,
        }
    }

    /// Look up the upstream in the exact policy version that selected its ID.
    pub fn lookup_proxy(&self, id: &str) -> Option<ProxyNode> {
        self.proxies.get(id).cloned()
    }

    /// Return current counts for all configured rules, including disabled ones.
    pub fn hit_snapshot(&self) -> HashMap<String, u64> {
        self.hits
            .iter()
            .map(|(id, hits)| (id.clone(), hits.load(Ordering::Relaxed)))
            .collect()
    }
}

/// Concurrent rule engine. Readers do not take the reload mutex.
pub struct RuleEngine {
    snapshot: ArcSwap<CompiledRuleSnapshot>,
    reload: Mutex<()>,
}

impl RuleEngine {
    /// Start at version one. Invalid configuration yields a blocking snapshot.
    pub fn new(
        rules: Vec<RoutingRule>,
        proxies: Vec<ProxyNode>,
        default_action: RuleAction,
    ) -> Self {
        Self {
            snapshot: ArcSwap::from_pointee(CompiledRuleSnapshot::compile(
                1,
                rules,
                proxies,
                default_action,
            )),
            reload: Mutex::new(()),
        }
    }

    /// Start an independent publication stream pinned to the current snapshot.
    /// Counters are still shared for retained IDs, so use preview for tentative decisions.
    pub fn fork(&self) -> Self {
        Self {
            snapshot: ArcSwap::from(self.snapshot()),
            reload: Mutex::new(()),
        }
    }

    /// Pin this policy across selection and subsequent proxy lookup for a flow.
    pub fn snapshot(&self) -> Arc<CompiledRuleSnapshot> {
        self.snapshot.load_full()
    }

    /// Match one flow and increment its winning rule's hit counter.
    pub fn evaluate(&self, query: &FlowQuery<'_>) -> MatchOutcome {
        self.snapshot.load().evaluate(query)
    }

    /// Run local rule selection without recording a hit.
    pub fn preview(&self, query: &FlowQuery<'_>) -> MatchOutcome {
        self.snapshot.load().preview(query)
    }

    /// Publish the next policy atomically, preserving counters for retained rule IDs.
    /// Call [`validate_rules`] first. Invalid input installs a blocking policy.
    pub fn hot_reload(
        &self,
        rules: Vec<RoutingRule>,
        proxies: Vec<ProxyNode>,
        default_action: RuleAction,
    ) -> u64 {
        // Serialize only writers so a slow earlier compilation cannot replace a newer version.
        let _guard = self.reload.lock();
        let current = self.snapshot.load();
        let version = current.version.saturating_add(1);
        let next =
            CompiledRuleSnapshot::build(version, rules, proxies, default_action, Some(&current))
                .unwrap_or_else(|_| CompiledRuleSnapshot::blocked(version));
        self.snapshot.store(Arc::new(next));
        version
    }

    /// Return the version actually published to readers.
    pub fn version(&self) -> u64 {
        self.snapshot.load().version
    }

    /// Read the latest policy's live hit counts.
    pub fn hit_snapshot(&self) -> HashMap<String, u64> {
        self.snapshot.load().hit_snapshot()
    }

    /// Read the latest proxy, e.g. for diagnostics. Use [`Self::snapshot`] for routing.
    pub fn lookup_proxy(&self, id: &str) -> Option<ProxyNode> {
        self.snapshot.load().lookup_proxy(id)
    }
}

/// Compatibility helper. A new profile contains no example upstreams.
pub fn default_sample_proxies() -> Vec<ProxyNode> {
    Vec::new()
}

/// Compatibility helper. A new profile contains no sample actions or hit counts.
pub fn default_sample_rules() -> Vec<RoutingRule> {
    Vec::new()
}
