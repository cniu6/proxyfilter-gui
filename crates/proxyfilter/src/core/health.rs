//! Keep automatic proxy groups honest without the user pressing "probe all".
//!
//! Failover, fastest and load-balanced groups pick members by their last TCP
//! observation. Without fresh observations a dead member stays selected until
//! someone probes by hand. This task re-checks the members of those groups on
//! a fixed cadence while traffic can flow, and immediately when a flow through
//! one of them fails before any reply arrived.
//!
//! Nodes that rules route through directly, or through a manual group, are
//! checked on the same cadence, so the node list never shows a node that is
//! carrying traffic as "not probed" until someone presses "probe all".

use super::UnifiedCore;
use proxyfilter_core::{AppConfig, ProxyGroupStrategy, RuleAction};
use proxyfilter_engine::EngineStatus;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use tokio::time::{interval, MissedTickBehavior};

/// How often failed flows, and an engine that just started, are looked at.
/// Short, because until the first round a dead first member is still picked;
/// a tick with nothing due only drains a set.
const TICK: Duration = Duration::from_millis(500);
/// Regular re-check of every automatic group member.
const PERIOD: Duration = Duration::from_secs(30);
/// A member that just failed is not probed again sooner than this.
const RECHECK: Duration = Duration::from_secs(10);

pub(super) fn spawn(core: &Arc<UnifiedCore>) {
    let weak = Arc::downgrade(core);
    core.runtime().spawn(run(weak));
}

async fn run(core: Weak<UnifiedCore>) {
    let mut tick = interval(TICK);
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    // None: check every member as soon as traffic can flow, so a member that
    // died while the app was closed is not the first pick after a start.
    let mut last_round: Option<Instant> = None;
    let mut last_probe: HashMap<String, Instant> = HashMap::new();
    let mut pending: HashSet<String> = HashSet::new();
    loop {
        tick.tick().await;
        let Some(core) = core.upgrade() else { return };
        // Never wait on the session lock from a runtime worker: a command
        // holding it only delays this round.
        let closed = core
            .lifecycle
            .session
            .try_lock()
            .is_some_and(|session| session.as_ref().is_none_or(|s| s.closing));
        if closed {
            return;
        }
        // Failures wait here until a probe actually runs for them.
        pending.extend(core.telemetry.take_upstream_failures());
        let live =
            core.engine_status() == EngineStatus::Running || core.lifecycle.ports.any_running();
        if !live {
            last_round = None;
            continue;
        }
        let members = watched(&core.config.read());
        pending.retain(|id| members.contains(id));
        if members.is_empty() {
            continue;
        }
        let now = Instant::now();
        let full = last_round.is_none_or(|at| now.duration_since(at) >= PERIOD);
        let mut due: Vec<String> = if full {
            members.iter().cloned().collect()
        } else {
            pending
                .iter()
                .filter(|id| {
                    last_probe
                        .get(*id)
                        .is_none_or(|at| now.duration_since(*at) >= RECHECK)
                })
                .cloned()
                .collect()
        };
        if due.is_empty() {
            continue;
        }
        due.sort();
        // Busy, closing or an already-running probe are all fine to skip:
        // only members actually newly queued are marked done, so failures
        // seen while a stale probe ran are re-checked on a later tick.
        if let Ok(queued) = core.probe_nodes_queued(&due) {
            if full && !queued.is_empty() {
                last_round = Some(now);
            }
            for id in queued {
                pending.remove(&id);
                last_probe.insert(id, now);
            }
        }
        last_probe.retain(|id, _| members.contains(id));
    }
}

/// Everything this task keeps measured: members of health-driven groups plus
/// every node or chain an enabled rule, or the Default rule, can route through.
pub(super) fn watched(cfg: &AppConfig) -> HashSet<String> {
    let mut out = auto_members(cfg);
    out.extend(routed(cfg));
    out
}

/// Node and chain ids an enabled rule or the enabled Default rule names,
/// directly or through any group (manual groups included).
pub(super) fn routed(cfg: &AppConfig) -> HashSet<String> {
    let groups: HashMap<&str, _> = cfg
        .proxy_groups
        .iter()
        .map(|g| (g.id.as_str(), g))
        .collect();
    let rule_actions = cfg
        .rules
        .iter()
        .filter(|rule| rule.enabled)
        .flat_map(|rule| std::iter::once(&rule.action).chain(rule.udp_action.as_ref()));
    let default = cfg.default_rule_enabled.then_some(&cfg.default_action);
    let mut stack: Vec<&str> = Vec::new();
    for action in rule_actions.chain(default) {
        match action {
            RuleAction::Proxy(id) => stack.push(id),
            RuleAction::AdaptiveGroup { candidates, .. } => {
                stack.extend(candidates.iter().map(String::as_str));
            }
            _ => {}
        }
    }
    let mut out = HashSet::new();
    let mut seen = HashSet::new();
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        if let Some(group) = groups.get(id) {
            stack.extend(group.members.iter().map(String::as_str));
        } else if cfg.proxies.iter().any(|p| p.id == id)
            || cfg.proxy_chains.iter().any(|c| c.id == id)
        {
            out.insert(id.to_owned());
        }
    }
    out
}

/// Node and chain ids reachable through groups that choose members by health.
/// Nested groups are followed; manual groups only count when nested inside an
/// automatic one, because their own choice never depends on health.
pub(super) fn auto_members(cfg: &AppConfig) -> HashSet<String> {
    let groups: HashMap<&str, _> = cfg
        .proxy_groups
        .iter()
        .map(|g| (g.id.as_str(), g))
        .collect();
    let mut out = HashSet::new();
    let mut seen = HashSet::new();
    let mut stack: Vec<&str> = cfg
        .proxy_groups
        .iter()
        .filter(|g| g.strategy != ProxyGroupStrategy::Manual)
        .map(|g| g.id.as_str())
        .collect();
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(group) = groups.get(id) else {
            continue;
        };
        for member in &group.members {
            if groups.contains_key(member.as_str()) {
                stack.push(member.as_str());
            } else if cfg.proxies.iter().any(|p| &p.id == member)
                || cfg.proxy_chains.iter().any(|c| &c.id == member)
            {
                out.insert(member.clone());
            }
        }
    }
    out
}
