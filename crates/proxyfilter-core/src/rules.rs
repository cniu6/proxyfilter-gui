//! Pure, ordered rule evaluation. Selectors in a field are alternatives. Different
//! fields are conjunctive, so unavailable metadata cannot satisfy a required field.
mod chains;
pub use chains::preview_chain_route;
#[cfg(test)]
mod chains_tests;
#[cfg(test)]
mod ext_tests;
mod filters;

/// Single-entry checks for importers that convert entry by entry and must
/// drop an unsupported entry instead of failing a whole rule.
pub(crate) mod terms {
    pub(crate) use super::filters::{
        address_net_count, valid_domain_term, valid_port_term, MAX_RULE_NETS,
    };
}
#[cfg(test)]
mod groups_tests;
mod host_index;
mod index;
mod order;
mod policy;
#[cfg(test)]
mod tests;

use crate::chain::{ProxyChain, UpstreamRoute};
use crate::model::{
    NicMissingPolicy, ProxyGroup, ProxyNode, RoutingRule, RuleAction, RuleSource, TransportProtocol,
};
use anyhow::Result;
use arc_swap::ArcSwap;
pub use filters::{program_matches, rule_networks, ProgramPatterns};
use index::RuleIndex;
pub use order::{
    evaluation_order, evaluation_order_with_default, insert_rule_with_default, move_entry,
    move_entry_to, move_selection, shadowed_by_with_default, sort_preserving_priorities, Move,
    OrderEntry, Place, DEFAULT_RULE_ID,
};
use parking_lot::Mutex;
pub use policy::{
    preview_group_resolution, preview_group_resolution_with_chains, validate_routing,
    validate_routing_with_chains, validate_rules, GroupResolution,
};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use web_time::Instant;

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
    pub rule_source: RuleSource,
    pub action: RuleAction,
    /// Egress override for a proxied hop. Direct actions carry their own interface instead.
    pub via_nic: Option<String>,
    /// Fallback vs block policy when the selected egress NIC is unavailable.
    pub nic_missing_policy: NicMissingPolicy,
    pub eval_ns: u64,
}

/// Evaluation state for the built-in non-deletable Default rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DefaultRulePolicy {
    pub enabled: bool,
    /// `None` keeps the Default rule at the bottom after all user rules;
    /// `Some(p)` evaluates it at priority `p` alongside user rules.
    pub priority: Option<i32>,
}

impl Default for DefaultRulePolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            priority: None,
        }
    }
}

/// Routing tables compiled into one snapshot. IDs share one namespace across
/// nodes, groups and chains.
#[derive(Debug, Clone, Default)]
pub struct Tables {
    pub rules: Vec<RoutingRule>,
    pub proxies: Vec<ProxyNode>,
    pub groups: Vec<ProxyGroup>,
    pub chains: Vec<ProxyChain>,
}

/// Immutable routing and proxy configuration with per-rule shared live counters.
#[derive(Debug)]
pub struct CompiledRuleSnapshot {
    pub version: u64,
    /// Monotonic identifier inherited across hot reloads of the same rule engine lineage.
    pub lineage_id: u64,
    /// Monotonic epoch incremented only when the set of proxy `(id, host, port)` endpoints changes.
    pub endpoints_epoch: u64,
    rules: Vec<RoutingRule>,
    index: Arc<RuleIndex>,
    hits: Arc<HashMap<String, Arc<AtomicU64>>>,
    default_hits: Arc<AtomicU64>,
    node_obs: Arc<HashMap<String, Arc<AtomicU64>>>,
    chain_obs: Arc<HashMap<String, Arc<AtomicU64>>>,
    proxies: HashMap<String, ProxyNode>,
    groups: HashMap<String, ProxyGroup>,
    chains: HashMap<String, ProxyChain>,
    rr: Arc<AtomicUsize>,
    default_action: RuleAction,
    default_policy: DefaultRulePolicy,
    invalid: bool,
}

const OBS_HEALTHY: u64 = 1 << 0;
const OBS_HAS_LATENCY: u64 = 1 << 1;

#[inline]
pub(super) fn encode_obs(healthy: bool, latency_ms: Option<u32>) -> u64 {
    let mut bits = u64::from(healthy);
    if let Some(ms) = latency_ms {
        bits |= OBS_HAS_LATENCY | ((ms as u64) << 32);
    }
    bits
}

#[inline]
pub(super) fn decode_obs(bits: u64) -> (bool, Option<u32>) {
    let healthy = (bits & OBS_HEALTHY) != 0;
    let latency_ms = ((bits & OBS_HAS_LATENCY) != 0).then_some((bits >> 32) as u32);
    (healthy, latency_ms)
}

fn next_lineage_id() -> u64 {
    static NEXT_LINEAGE_ID: AtomicU64 = AtomicU64::new(1);
    NEXT_LINEAGE_ID.fetch_add(1, Ordering::Relaxed)
}

fn same_proxy_endpoints(old: &HashMap<String, ProxyNode>, new: &[ProxyNode]) -> bool {
    old.len() == new.len()
        && new.iter().all(|node| {
            old.get(&node.id)
                .is_some_and(|prev| prev.host == node.host && prev.port == node.port)
        })
}

fn build_obs<'a>(
    previous: Option<&Arc<HashMap<String, Arc<AtomicU64>>>>,
    items: impl Iterator<Item = (&'a str, bool, Option<u32>)> + Clone,
    len: usize,
) -> Arc<HashMap<String, Arc<AtomicU64>>> {
    if let Some(old) = previous {
        if old.len() == len
            && items.clone().all(|(id, healthy, latency_ms)| {
                old.get(id).is_some_and(|slot| {
                    slot.load(Ordering::Acquire) == encode_obs(healthy, latency_ms)
                })
            })
        {
            return Arc::clone(old);
        }
    }
    let mut next = HashMap::with_capacity(len);
    for (id, healthy, latency_ms) in items {
        let encoded = encode_obs(healthy, latency_ms);
        // Reuse slots whose observation is unchanged, but allocate a fresh slot when the
        // new snapshot carries a different value so a failed forked candidate or an older
        // pinned snapshot never has its live observations overwritten.
        let slot = previous
            .and_then(|old| old.get(id))
            .filter(|slot| slot.load(Ordering::Acquire) == encoded)
            .cloned()
            .unwrap_or_else(|| Arc::new(AtomicU64::new(encoded)));
        next.insert(id.to_owned(), slot);
    }
    Arc::new(next)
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
        Self::compile_with_groups(version, rules, proxies, Vec::new(), default_action)
    }

    /// Infallible compile supporting logical proxy groups alongside nodes.
    pub fn compile_with_groups(
        version: u64,
        rules: Vec<RoutingRule>,
        proxies: Vec<ProxyNode>,
        groups: Vec<ProxyGroup>,
        default_action: RuleAction,
    ) -> Self {
        Self::compile_with_policy(
            version,
            rules,
            proxies,
            groups,
            default_action,
            DefaultRulePolicy::default(),
        )
    }

    /// Infallible compile supporting groups and toggleable/reorderable Default rule policy.
    pub fn compile_with_policy(
        version: u64,
        rules: Vec<RoutingRule>,
        proxies: Vec<ProxyNode>,
        groups: Vec<ProxyGroup>,
        default_action: RuleAction,
        default_policy: DefaultRulePolicy,
    ) -> Self {
        Self::compile_with_chains(
            version,
            Tables {
                rules,
                proxies,
                groups,
                chains: Vec::new(),
            },
            default_action,
            default_policy,
        )
    }

    /// Infallible compile that also knows proxy chains.
    pub fn compile_with_chains(
        version: u64,
        tables: Tables,
        default_action: RuleAction,
        default_policy: DefaultRulePolicy,
    ) -> Self {
        Self::build(version, tables, default_action, default_policy, None)
            .unwrap_or_else(|_| Self::blocked(version, None))
    }

    fn blocked(version: u64, previous: Option<&Self>) -> Self {
        Self {
            version,
            lineage_id: previous.map_or_else(next_lineage_id, |old| old.lineage_id),
            endpoints_epoch: match previous {
                None => 1,
                Some(old) if old.proxies.is_empty() => old.endpoints_epoch,
                Some(old) => old.endpoints_epoch.saturating_add(1),
            },
            rules: Vec::new(),
            index: Arc::default(),
            hits: Arc::default(),
            default_hits: Arc::default(),
            node_obs: Arc::default(),
            chain_obs: Arc::default(),
            proxies: HashMap::new(),
            groups: HashMap::new(),
            chains: HashMap::new(),
            rr: Arc::default(),
            default_action: RuleAction::Block,
            default_policy: DefaultRulePolicy::default(),
            invalid: true,
        }
    }

    fn build(
        version: u64,
        tables: Tables,
        default_action: RuleAction,
        default_policy: DefaultRulePolicy,
        previous: Option<&Self>,
    ) -> Result<Self> {
        let Tables {
            rules,
            proxies,
            groups,
            chains,
        } = tables;
        policy::validate_actions(&rules, &proxies, &groups, &chains, &default_action)?;
        let lineage_id = previous.map_or_else(next_lineage_id, |old| old.lineage_id);
        let endpoints_epoch = match previous {
            None => 1,
            Some(old) if same_proxy_endpoints(&old.proxies, &proxies) => old.endpoints_epoch,
            Some(old) => old.endpoints_epoch.saturating_add(1),
        };
        let previous = previous.filter(|old| !old.invalid);
        let index = match previous {
            Some(old) if old.index.current() && RuleIndex::reusable(&old.rules, &rules) => {
                Arc::clone(&old.index)
            }
            _ => Arc::new(RuleIndex::compile(&rules)?),
        };
        let hits = if let Some(old) = previous.filter(|old| {
            old.hits.len() == rules.len() && old.rules.iter().zip(&rules).all(|(a, b)| a.id == b.id)
        }) {
            Arc::clone(&old.hits)
        } else {
            let mut next = HashMap::with_capacity(rules.len());
            for rule in &rules {
                let count = previous
                    .and_then(|snap| snap.hits.get(&rule.id))
                    .cloned()
                    .unwrap_or_else(|| Arc::new(AtomicU64::new(rule.hit_count)));
                next.insert(rule.id.clone(), count);
            }
            Arc::new(next)
        };
        let default_hits = previous
            .map(|old| Arc::clone(&old.default_hits))
            .unwrap_or_default();
        let node_obs = build_obs(
            previous.map(|old| &old.node_obs),
            proxies
                .iter()
                .map(|p| (p.id.as_str(), p.healthy, p.latency_ms)),
            proxies.len(),
        );
        let chain_obs = build_obs(
            previous.map(|old| &old.chain_obs),
            chains
                .iter()
                .map(|c| (c.id.as_str(), c.healthy, c.latency_ms)),
            chains.len(),
        );
        let rr = previous.map(|old| Arc::clone(&old.rr)).unwrap_or_default();
        Ok(Self {
            version,
            lineage_id,
            endpoints_epoch,
            rules,
            index,
            hits,
            default_hits,
            node_obs,
            chain_obs,
            proxies: proxies.into_iter().map(|p| (p.id.clone(), p)).collect(),
            groups: groups.into_iter().map(|g| (g.id.clone(), g)).collect(),
            chains: chains.into_iter().map(|c| (c.id.clone(), c)).collect(),
            rr,
            default_action,
            default_policy,
            invalid: false,
        })
    }

    fn hydrated_proxy(&self, node: &ProxyNode) -> ProxyNode {
        let mut out = node.clone();
        if let Some(slot) = self.node_obs.get(&node.id) {
            let (healthy, latency_ms) = decode_obs(slot.load(Ordering::Acquire));
            out.healthy = healthy;
            out.latency_ms = latency_ms;
        }
        out
    }

    /// Return whether changing `id`'s probe observation to `(new_healthy, new_latency_ms)`
    /// could alter routing for any enabled rule, default rule, non-Manual proxy group,
    /// `AdaptiveGroup`, or proxy chain, without mutating any atomic observation slot.
    pub fn observation_changes_routing(
        &self,
        id: &str,
        is_chain: bool,
        new_healthy: bool,
        new_latency_ms: Option<u32>,
    ) -> bool {
        if self.invalid {
            return false;
        }
        policy::observation_changes_routing(
            &self.rules,
            &self.proxies,
            &self.groups,
            &self.chains,
            &self.node_obs,
            &self.chain_obs,
            &self.default_action,
            self.default_policy,
            id,
            is_chain,
            new_healthy,
            new_latency_ms,
        )
    }

    /// Whether the user rule identified by `rule_id` explicitly targets at
    /// least one process pattern (ignoring empty entries and bare `"*"`).
    pub fn rule_targets_process(&self, rule_id: &str) -> bool {
        self.rules.iter().any(|rule| {
            rule.id == rule_id
                && rule.processes.iter().any(|spec| {
                    let trimmed = spec.trim();
                    !trimmed.is_empty() && trimmed != "*"
                })
        })
    }

    /// Whether any enabled user rule explicitly targeting a process (not bare
    /// `"*"`) matches `(process_name, process_path)`.
    pub fn has_process_rule_for(&self, process_name: &str, process_path: &str) -> bool {
        let query = FlowQuery {
            process_name,
            process_path,
            dst_domain: None,
            dst_ip: None,
            dst_port: 0,
            protocol: TransportProtocol::Any,
        };
        let norm = filters::Normalized::new(&query);
        self.rules.iter().any(|rule| {
            if !rule.enabled {
                return false;
            }
            let explicit: Vec<String> = rule
                .processes
                .iter()
                .map(|p| p.trim())
                .filter(|p| !p.is_empty() && *p != "*")
                .map(filters::normalized_path)
                .collect();
            !explicit.is_empty()
                && filters::process_match(explicit.iter().map(String::as_str), &norm)
        })
    }

    /// Evaluate a real flow and count one hit for the winning rule.
    pub fn evaluate(&self, query: &FlowQuery<'_>) -> MatchOutcome {
        self.decide(query, true)
    }

    /// Evaluate the same policy without changing hit counts.
    pub fn preview(&self, query: &FlowQuery<'_>) -> MatchOutcome {
        self.decide(query, false)
    }

    /// Whether learning the destination's domain could change the decision
    /// for `query`, which has none. Engines that only see an address use this
    /// to look for a host name in the first bytes the app sends, and only then.
    pub fn domain_matters(&self, query: &FlowQuery<'_>) -> bool {
        if self.invalid || query.dst_domain.is_some() {
            return false;
        }
        let floor = self
            .default_policy
            .priority
            .filter(|_| self.default_policy.enabled);
        self.index.domain_matters(&self.rules, query, floor)
    }

    /// Whether some rule asks about addresses through `geoip:` or a list.
    pub fn uses_address_sets(&self) -> bool {
        !self.invalid && self.index.uses_address_sets()
    }

    /// Whether looking up the name `query` carries could change the decision.
    /// Engines that only get a name resolve it first, and only then; the answer
    /// goes into [`crate::rulesets::resolved`].
    pub fn wants_address(&self, query: &FlowQuery<'_>) -> bool {
        let Some(name) = query.dst_domain else {
            return false;
        };
        if self.invalid || query.dst_ip.is_some() || crate::rulesets::resolved::settled(name) {
            return false;
        }
        let floor = self
            .default_policy
            .priority
            .filter(|_| self.default_policy.enabled);
        self.index.address_matters(&self.rules, query, floor)
    }

    /// The route for a UDP DNS question whose proxy carries no UDP: the same
    /// rule, its action resolved for TCP, which resolvers answer too. `None`
    /// when the rules block or bypass the question themselves. For engines
    /// that can ask over TCP; no hit is counted.
    pub fn dns_over_tcp(&self, query: &FlowQuery<'_>) -> Option<MatchOutcome> {
        if query.protocol != TransportProtocol::Udp || query.dst_port != 53 {
            return None;
        }
        let outcome = self.decide_as(query, false, TransportProtocol::Tcp);
        matches!(outcome.action, RuleAction::Proxy(_)).then_some(outcome)
    }

    fn decide(&self, query: &FlowQuery<'_>, count: bool) -> MatchOutcome {
        self.decide_as(query, count, query.protocol)
    }

    /// Match the rules for `query` and resolve the winning action for a
    /// connection of protocol `resolve`.
    fn decide_as(
        &self,
        query: &FlowQuery<'_>,
        count: bool,
        resolve: TransportProtocol,
    ) -> MatchOutcome {
        let start = Instant::now();
        let winner = self.index.winner(&self.rules, query);
        let default_outranks_winner = self.default_policy.enabled
            && self
                .default_policy
                .priority
                .is_some_and(|dp| winner.is_none_or(|rule| dp > rule.priority));
        let (id, name, rule_source, stored, via_nic, nic_missing_policy) = if self.invalid {
            (
                "invalid",
                "规则配置无效，已阻断",
                RuleSource::Invalid,
                &self.default_action,
                None,
                NicMissingPolicy::Block,
            )
        } else if default_outranks_winner {
            if count {
                let _ = self
                    .default_hits
                    .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1));
            }
            (
                "default",
                "默认兜底策略",
                RuleSource::Default,
                &self.default_action,
                None,
                NicMissingPolicy::Block,
            )
        } else if let Some(rule) = winner {
            if count {
                let _ = self.hits[&rule.id]
                    .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1));
            }
            // UDP and QUIC flows may select a separate stored action.
            let stored = if matches!(
                query.protocol,
                TransportProtocol::Udp | TransportProtocol::Quic
            ) {
                rule.udp_action.as_ref().unwrap_or(&rule.action)
            } else {
                &rule.action
            };
            (
                rule.id.as_str(),
                rule.name.as_str(),
                RuleSource::User,
                stored,
                rule.via_nic_for(query.protocol),
                rule.nic_missing_policy,
            )
        } else if self.default_policy.enabled {
            if count {
                let _ = self
                    .default_hits
                    .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1));
            }
            (
                "default",
                "默认兜底策略",
                RuleSource::Default,
                &self.default_action,
                None,
                NicMissingPolicy::Block,
            )
        } else {
            // Default rule is disabled and no user rule matched: safe direct passthrough.
            (
                "passthrough",
                "直连放行",
                RuleSource::Default,
                &RuleAction::Direct,
                None,
                NicMissingPolicy::Block,
            )
        };
        let obs = policy::Observations::live(&self.node_obs, &self.chain_obs);
        let resolved = policy::resolve_with_groups(
            stored,
            resolve,
            &self.proxies,
            &self.groups,
            &self.chains,
            &obs,
            count.then_some(self.rr.as_ref()),
        );
        let mut action = resolved.action;
        let mut nic = None;
        // Override priority: explicit rule via_nic > resolved proxy-group bind_nic_id > node bind_nic_id.
        let proxied_stored = matches!(
            stored,
            RuleAction::Proxy(_) | RuleAction::AdaptiveGroup { .. }
        );
        if proxied_stored {
            match (&action, via_nic, resolved.via_nic.as_deref()) {
                (RuleAction::Proxy(_), Some(rule_nic), _) => nic = Some(rule_nic.to_owned()),
                (RuleAction::Proxy(_), None, Some(group_nic)) => nic = Some(group_nic.to_owned()),
                (RuleAction::Direct, Some(rule_nic), _) => {
                    action = RuleAction::DirectNic(rule_nic.to_owned());
                }
                (RuleAction::Direct, None, Some(group_nic)) => {
                    action = RuleAction::DirectNic(group_nic.to_owned());
                }
                _ => {}
            }
        }
        MatchOutcome {
            rule_id: id.to_owned(),
            rule_name: name.to_owned(),
            rule_source,
            action,
            via_nic: nic,
            nic_missing_policy,
            eval_ns: start.elapsed().as_nanos() as u64,
        }
    }

    /// Resolve an explicitly pinned port on this immutable routing snapshot.
    /// A group configured for general direct fallback cannot leak a pinned flow.
    pub fn port_route(
        &self,
        port: &crate::ProxyPort,
        query: &FlowQuery<'_>,
        count: bool,
    ) -> MatchOutcome {
        let mut decision = if port.follow_rules {
            self.decide(query, count)
        } else {
            let start = Instant::now();
            let (action, via_nic) = if self.invalid {
                (RuleAction::Block, None)
            } else if let Some(id) = port.proxy_id.as_ref() {
                self.pinned_target(id, query.protocol, count)
            } else {
                (RuleAction::Direct, None)
            };
            MatchOutcome {
                rule_id: port.id.clone(),
                rule_name: port.name.clone(),
                rule_source: RuleSource::User,
                action,
                via_nic,
                nic_missing_policy: NicMissingPolicy::Block,
                eval_ns: start.elapsed().as_nanos() as u64,
            }
        };
        if let Some(nic) = port.outbound_nic_id.as_ref() {
            match decision.action {
                RuleAction::Direct | RuleAction::DirectNic(_) => {
                    decision.action = RuleAction::DirectNic(nic.clone())
                }
                RuleAction::Proxy(_) => decision.via_nic = Some(nic.clone()),
                _ => {}
            }
            decision.nic_missing_policy = NicMissingPolicy::Block;
        }
        decision
    }

    /// What a listener pinned to the node, group or chain `id` dials for one
    /// flow of `proto`: a concrete node or chain ID and the adapter a group
    /// binds it to, or [`RuleAction::Block`]. A pinned flow never goes direct.
    /// `count` advances round-robin groups.
    pub fn pinned_target(
        &self,
        id: &str,
        proto: TransportProtocol,
        count: bool,
    ) -> (RuleAction, Option<String>) {
        let obs = policy::Observations::live(&self.node_obs, &self.chain_obs);
        let route = policy::resolve_with_groups(
            &RuleAction::Proxy(id.to_owned()),
            proto,
            &self.proxies,
            &self.groups,
            &self.chains,
            &obs,
            count.then_some(self.rr.as_ref()),
        );
        match route.action {
            RuleAction::Proxy(_) => (route.action, route.via_nic),
            _ => (RuleAction::Block, None),
        }
    }

    /// Return the rules as they were given; see [`Self::reachable_rules`] for
    /// the order they are decided in.
    pub fn rules(&self) -> &[RoutingRule] {
        &self.rules
    }

    /// Return all configured upstream proxy nodes in this snapshot.
    pub fn proxies(&self) -> Vec<ProxyNode> {
        self.proxies
            .values()
            .map(|node| self.hydrated_proxy(node))
            .collect()
    }

    /// The rules that can still decide something, highest priority first:
    /// those placed below the Default rule never do. For engines that turn the
    /// whole list into filters or routes instead of asking per flow.
    pub fn reachable_rules(&self) -> Vec<&RoutingRule> {
        let floor = self
            .default_policy
            .priority
            .filter(|_| self.default_policy.enabled);
        order::evaluation_order(&self.rules)
            .into_iter()
            .map(|index| &self.rules[index])
            .take_while(|rule| floor.is_none_or(|floor| rule.priority >= floor))
            .collect()
    }

    /// What happens to a flow no rule matches: with the Default rule switched
    /// off it goes direct.
    pub fn fallback_action(&self) -> &RuleAction {
        if self.invalid || self.default_policy.enabled {
            &self.default_action
        } else {
            &RuleAction::Direct
        }
    }

    /// Return the snapshot's fallback default action.
    pub fn default_action(&self) -> &RuleAction {
        &self.default_action
    }

    /// Look up the upstream in the exact policy version that selected its ID.
    pub fn lookup_proxy(&self, id: &str) -> Option<ProxyNode> {
        self.proxies.get(id).map(|node| self.hydrated_proxy(node))
    }

    /// Health and latency last probed for the chain `id`.
    pub fn chain_observation(&self, id: &str) -> Option<(bool, Option<u32>)> {
        let chain = self.chains.get(id)?;
        Some(policy::Observations::live(&self.node_obs, &self.chain_obs).chain(chain))
    }

    /// Concrete upstream path for a resolved proxy target: a node, or every
    /// hop of a proxy chain with group hops resolved as the decision did.
    pub fn lookup_route(&self, id: &str) -> Option<UpstreamRoute> {
        self.lookup_route_for(id, TransportProtocol::Tcp)
    }

    /// [`Self::lookup_route`] for a flow of `proto`: for datagrams a chain's
    /// group hops pick members that relay UDP. A chain that can't carry them is
    /// returned as TCP dials it, for DNS questions asked over TCP, so check
    /// [`UpstreamRoute::carries_udp`].
    pub fn lookup_route_for(&self, id: &str, proto: TransportProtocol) -> Option<UpstreamRoute> {
        if let Some(node) = self.proxies.get(id) {
            return Some(UpstreamRoute::direct(self.hydrated_proxy(node)));
        }
        let chain = self.chains.get(id)?;
        let obs = policy::Observations::live(&self.node_obs, &self.chain_obs);
        let hops = |proto| chains::hop_nodes(chain, proto, &self.proxies, &self.groups, &obs);
        let (mut nodes, _) = hops(proto).or_else(|| hops(TransportProtocol::Tcp))?;
        let exit = self.hydrated_proxy(nodes.pop()?);
        Some(UpstreamRoute {
            via: nodes
                .into_iter()
                .map(|node| self.hydrated_proxy(node))
                .collect(),
            exit,
        })
    }

    /// Look up a configured logical proxy group by ID.
    pub fn lookup_group(&self, id: &str) -> Option<ProxyGroup> {
        self.groups.get(id).cloned()
    }

    /// Return current counts for all configured rules, including disabled ones.
    pub fn hit_snapshot(&self) -> HashMap<String, u64> {
        self.hits
            .iter()
            .map(|(id, hits)| (id.clone(), hits.load(Ordering::Relaxed)))
            .collect()
    }

    /// Return live hit count for the built-in Default rule.
    pub fn default_hit_count(&self) -> u64 {
        self.default_hits.load(Ordering::Relaxed)
    }

    /// Take back the hit [`Self::evaluate`] counted for `outcome`, when the
    /// flow turns out to repeat an attempt already counted (a resent SYN or
    /// datagram of a blocked connection).
    pub fn uncount(&self, outcome: &MatchOutcome) {
        let counter = match outcome.rule_source {
            RuleSource::User => self.hits.get(&outcome.rule_id).map(Arc::as_ref),
            RuleSource::Default if outcome.rule_id == "default" => Some(self.default_hits.as_ref()),
            _ => None,
        };
        if let Some(counter) = counter {
            let _ = counter.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1));
        }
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
        Self::new_with_policy(
            rules,
            proxies,
            Vec::new(),
            default_action,
            DefaultRulePolicy::default(),
        )
    }

    /// Start at version one with groups and toggleable/reorderable Default rule policy.
    pub fn new_with_policy(
        rules: Vec<RoutingRule>,
        proxies: Vec<ProxyNode>,
        groups: Vec<ProxyGroup>,
        default_action: RuleAction,
        default_policy: DefaultRulePolicy,
    ) -> Self {
        Self::new_with_chains(
            Tables {
                rules,
                proxies,
                groups,
                chains: Vec::new(),
            },
            default_action,
            default_policy,
        )
    }

    /// Start at version one with groups, proxy chains and Default rule policy.
    pub fn new_with_chains(
        tables: Tables,
        default_action: RuleAction,
        default_policy: DefaultRulePolicy,
    ) -> Self {
        Self {
            snapshot: ArcSwap::from_pointee(CompiledRuleSnapshot::compile_with_chains(
                1,
                tables,
                default_action,
                default_policy,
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
        self.hot_reload_with_policy(
            rules,
            proxies,
            Vec::new(),
            default_action,
            DefaultRulePolicy::default(),
        )
    }

    /// Publish the next policy including groups and Default rule enabled/priority state atomically.
    pub fn hot_reload_with_policy(
        &self,
        rules: Vec<RoutingRule>,
        proxies: Vec<ProxyNode>,
        groups: Vec<ProxyGroup>,
        default_action: RuleAction,
        default_policy: DefaultRulePolicy,
    ) -> u64 {
        self.hot_reload_with_chains(
            Tables {
                rules,
                proxies,
                groups,
                chains: Vec::new(),
            },
            default_action,
            default_policy,
        )
    }

    /// Publish the next policy including proxy chains atomically.
    pub fn hot_reload_with_chains(
        &self,
        tables: Tables,
        default_action: RuleAction,
        default_policy: DefaultRulePolicy,
    ) -> u64 {
        // Serialize only writers so a slow earlier compilation cannot replace a newer version.
        let _guard = self.reload.lock();
        let current = self.snapshot.load();
        let version = current.version.saturating_add(1);
        let next = CompiledRuleSnapshot::build(
            version,
            tables,
            default_action,
            default_policy,
            Some(&current),
        )
        .unwrap_or_else(|_| CompiledRuleSnapshot::blocked(version, Some(&current)));
        self.snapshot.store(Arc::new(next));
        version
    }

    /// Atomically update a node's live health and latency in place without advancing version.
    /// Returns `true` when the node exists in the current snapshot.
    pub fn update_node_observation(
        &self,
        id: &str,
        healthy: bool,
        latency_ms: Option<u32>,
    ) -> bool {
        let snap = self.snapshot.load();
        let Some(slot) = snap.node_obs.get(id) else {
            return false;
        };
        slot.store(encode_obs(healthy, latency_ms), Ordering::Release);
        true
    }

    /// Atomically update a chain's live health and latency in place without advancing version.
    /// Returns `true` when the chain exists in the current snapshot.
    pub fn update_chain_observation(
        &self,
        id: &str,
        healthy: bool,
        latency_ms: Option<u32>,
    ) -> bool {
        let snap = self.snapshot.load();
        let Some(slot) = snap.chain_obs.get(id) else {
            return false;
        };
        slot.store(encode_obs(healthy, latency_ms), Ordering::Release);
        true
    }

    /// Return live hit count for the built-in Default rule.
    pub fn default_hit_count(&self) -> u64 {
        self.snapshot.load().default_hit_count()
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
