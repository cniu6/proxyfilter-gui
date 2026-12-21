//! On-demand TCP reachability only. Never send credentials or payload. A node probe
//! sends no proxy handshake; a chain probe (see `chain`) only asks its front hops to
//! open tunnels up to the exit node's TCP port.

mod chain;

use super::{lifecycle::listener, notices, policy::LiveRules, CommandState, Session, UnifiedCore};
use crate::{i18n::runtime as tr, problem::Problem};
use anyhow::{ensure, Context, Result};
use parking_lot::{Mutex, RwLock};
use proxyfilter_core::{AppConfig, ProxyProtocol, UpstreamRoute};
use proxyfilter_engine::{nic::bind_tcp_interface, LoopGuard};
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::{lookup_host, TcpSocket, ToSocketAddrs};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::{AbortHandle, JoinHandle};
use tokio::time::timeout;

const MAX_PROBES: usize = 8;
/// Upper bound on pending jobs accepted by one batch, so a large or hostile
/// id list cannot grow the queue without limit. Eight are in flight at most.
const MAX_QUEUED: usize = 1024;
const TIMEOUT: Duration = Duration::from_secs(3);

/// Identity of a probe observation. A result is only published if the node's
/// endpoint and the listener it was checked against have not changed since the
/// probe was scheduled. Protocol is included so changing it invalidates the
/// existing session observation, matching `restore_observations`.
#[derive(Clone, PartialEq, Eq)]
struct Endpoint {
    host: String,
    port: u16,
    protocol: ProxyProtocol,
    bind_nic_id: Option<String>,
    local: SocketAddr,
}

/// What a scheduled probe measures. A chain's observation is keyed by its hop
/// list and the listener; its route is resolved once, when the probe is
/// scheduled, from the policy new connections use at that moment.
#[derive(Clone)]
enum Target {
    Node(Endpoint),
    Chain {
        signature: Vec<chain::HopSpec>,
        local: SocketAddr,
        route: Option<UpstreamRoute>,
    },
}

impl Target {
    /// Whether two snapshots describe the same observation. The resolved route
    /// is not compared: it follows group health, not the user's edits.
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Node(a), Self::Node(b)) => a == b,
            (
                Self::Chain {
                    signature: a,
                    local: la,
                    ..
                },
                Self::Chain {
                    signature: b,
                    local: lb,
                    ..
                },
            ) => a == b && la == lb,
            _ => false,
        }
    }
}

pub(super) struct Probes {
    states: RwLock<HashMap<String, Status>>,
    /// Eight permits bound every probe, batch or single, to the same ceiling.
    /// Batch tasks wait on `acquire_owned`; `launch_probe` uses `try_acquire_owned`
    /// so a single request still fails immediately when all slots are busy.
    permits: Arc<Semaphore>,
}

enum Status {
    /// Scheduled but waiting for a permit. Still an active job: `probe_status`
    /// reports progress and duplicate requests are rejected.
    Queued(AbortHandle),
    Running(AbortHandle),
    Finished(Observation),
}

impl Default for Probes {
    fn default() -> Self {
        Self {
            states: RwLock::new(HashMap::new()),
            permits: Arc::new(Semaphore::new(MAX_PROBES)),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Observation {
    Reachable(u32, std::net::IpAddr),
    ChainReachable(u32),
    Failed(Problem),
}

impl std::fmt::Display for Observation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Reachable(ms, _) => f.write_str(&tr::reachable(ms)),
            Self::ChainReachable(ms) => f.write_str(&tr::chain_reachable(ms)),
            Self::Failed(problem) => std::fmt::Display::fmt(problem, f),
        }
    }
}

/// Everything a probe task needs without owning `UnifiedCore`. Cloning these
/// handles keeps the UI thread free of DNS and TCP work.
#[derive(Clone)]
struct ProbeContext {
    session: Arc<Mutex<Option<Session>>>,
    probes: Arc<Probes>,
    config: super::ConfigView,
    policy: LiveRules,
    guard: Arc<LoopGuard>,
    runtime: tokio::runtime::Handle,
}

impl UnifiedCore {
    fn probe_context(&self) -> ProbeContext {
        ProbeContext {
            session: Arc::clone(&self.lifecycle.session),
            probes: Arc::clone(&self.lifecycle.probes),
            config: self.config.clone(),
            policy: self.rule_engine.clone(),
            guard: Arc::clone(&self.loop_guard),
            runtime: self.runtime().handle().clone(),
        }
    }

    /// Reject scheduling while closing or while a configuration command is
    /// in flight. Admission is checked on the caller's thread, never in a task.
    pub(super) fn probe_gate(&self) -> Result<parking_lot::MutexGuard<'_, Option<Session>>> {
        let gate = self.lifecycle.session.try_lock().context(notices::BUSY)?;
        ensure!(gate.as_ref().is_some_and(|s| !s.closing), notices::CLOSING);
        ensure!(self.command_state() == CommandState::Idle, notices::BUSY);
        Ok(gate)
    }
}

/// Resolve an id to the endpoint snapshot stored with a scheduled probe.
/// Unknown ids and unavailable listeners are rejected before any task starts.
fn endpoint_for(id: &str, cfg: &AppConfig) -> Result<Endpoint> {
    let node = cfg
        .proxies
        .iter()
        .find(|p| p.id == id)
        .context(Problem::new(tr::no_node, "PF1201"))?;
    let local = listener(cfg)?;
    Ok(Endpoint {
        host: node.host.clone(),
        port: node.port,
        protocol: node.protocol,
        bind_nic_id: node.bind_nic_id.clone(),
        local,
    })
}

/// Resolve a node or chain id to the snapshot stored with a scheduled probe.
fn target_for(id: &str, cfg: &AppConfig, policy: &LiveRules) -> Result<Target> {
    match cfg.proxy_chains.iter().find(|c| c.id == id) {
        Some(chain) => Ok(Target::Chain {
            signature: chain::signature(&chain.hops, cfg),
            local: listener(cfg)?,
            route: policy.0.load().rules.snapshot().lookup_route(id),
        }),
        None => endpoint_for(id, cfg).map(Target::Node),
    }
}

/// Whether `target` still describes what `id` is in the current configuration.
fn still_current(id: &str, cfg: &AppConfig, target: &Target) -> bool {
    let current = match cfg.proxy_chains.iter().find(|c| c.id == id) {
        Some(chain) => listener(cfg).map(|local| Target::Chain {
            signature: chain::signature(&chain.hops, cfg),
            local,
            route: None,
        }),
        None => endpoint_for(id, cfg).map(Target::Node),
    };
    current.is_ok_and(|current| current.same(target))
}

/// Schedule a probe. `queued` selects the bounded queue (`true`) used by
/// `probe_all_nodes`, or fail-fast admission (`false`) kept by `probe_node`.
/// Returns the task only for the immediate path, where callers await it.
fn schedule(
    ctx: &ProbeContext,
    id: String,
    target: Target,
    queued: bool,
) -> Result<Option<JoinHandle<()>>> {
    let mut states = ctx.probes.states.write();
    ensure!(
        !matches!(
            states.get(&id),
            Some(Status::Running(_) | Status::Queued(_))
        ),
        Problem::new(tr::probe_busy, "PF1202")
    );
    let permit = if queued {
        None
    } else {
        Some(
            ctx.probes
                .permits
                .clone()
                .try_acquire_owned()
                .map_err(|_| Problem::new(tr::probe_full, "PF1203"))?,
        )
    };
    let task = ctx
        .runtime
        .spawn(probe_task(ctx.clone(), id.clone(), target, permit));
    let handle = task.abort_handle();
    states.insert(
        id,
        if queued {
            Status::Queued(handle)
        } else {
            Status::Running(handle)
        },
    );
    Ok((!queued).then_some(task))
}

/// Measure a single endpoint, then publish only if this task still owns the
/// current observation for an unchanged endpoint.
async fn probe_task(
    ctx: ProbeContext,
    id: String,
    target: Target,
    permit: Option<OwnedSemaphorePermit>,
) {
    let permit = match permit {
        Some(permit) => permit,
        None => {
            let Ok(permit) = ctx.probes.permits.clone().acquire_owned().await else {
                return;
            };
            // Waiting counts as queued, not as an in-flight connection. Use
            // the blocking lock: publishing later requires this transition.
            {
                let mut states = ctx.probes.states.write();
                let Some(Status::Queued(handle)) = states.get(&id) else {
                    return;
                };
                if handle.id() != tokio::task::id() {
                    return;
                }
                let handle = handle.clone();
                states.insert(id.clone(), Status::Running(handle));
            }
            permit
        }
    };
    let (healthy, elapsed, message) = match &target {
        Target::Node(endpoint) => {
            measure(
                (
                    proxyfilter_core::bare_ip_host(&endpoint.host),
                    endpoint.port,
                ),
                endpoint.bind_nic_id.as_deref(),
                endpoint.local,
                &ctx.guard,
            )
            .await
        }
        Target::Chain { local, route, .. } => {
            chain::measure_chain(route.clone(), *local, &ctx.guard).await
        }
    };
    let _permit = permit;
    let task_id = tokio::task::id();
    let _ = tokio::task::spawn_blocking(move || {
        let gate = ctx.session.lock();
        if gate.as_ref().is_none_or(|s| s.closing) {
            return;
        }
        // A node may have been edited, removed and recreated under the same ID.
        let mut cfg = ctx.config.0.write();
        let states = ctx.probes.states.read();
        if !matches!(states.get(&id), Some(Status::Running(handle)) if handle.id() == task_id) {
            return;
        }
        // Never apply an observation taken against an old endpoint, hop list or listener.
        if !still_current(&id, &cfg, &target) {
            return;
        }
        // Keep the job pending until the cache and the routing policy agree.
        // Release the map while compiling, with the session still serializing writers.
        drop(states);
        match target {
            Target::Node(_) => {
                if let Some(current) = cfg.proxies.iter_mut().find(|p| p.id == id) {
                    if let Observation::Reachable(_, ip) = message {
                        ctx.guard.record_server(current, ip);
                    }
                    current.healthy = healthy;
                    current.latency_ms = elapsed;
                    republish(&ctx.policy, cfg);
                }
            }
            Target::Chain { .. } => {
                if let Some(current) = cfg.proxy_chains.iter_mut().find(|c| c.id == id) {
                    current.healthy = healthy;
                    current.latency_ms = elapsed;
                    republish(&ctx.policy, cfg);
                }
            }
        }
        // Readers must not see Finished and immediately get Busy on the next
        // refresh because the previous batch still holds the session lock.
        let mut states = ctx.probes.states.write();
        states.insert(id, Status::Finished(message));
        drop(gate);
        drop(states);
    })
    .await;
}

impl Probes {
    pub(super) fn restore_observations(old: &AppConfig, cfg: &mut AppConfig) -> HashSet<String> {
        let previous: HashMap<_, _> = old.proxies.iter().map(|p| (&p.id, p)).collect();
        let mut keep = HashSet::new();
        for node in &mut cfg.proxies {
            // Never accept user-provided health or a result from an earlier endpoint.
            node.latency_ms = None;
            node.healthy = false;
            if let Some(prev) = previous.get(&node.id) {
                if prev.host == node.host
                    && prev.port == node.port
                    && prev.protocol == node.protocol
                    && prev.bind_nic_id == node.bind_nic_id
                    && old.mixed_listen_addr == cfg.mixed_listen_addr
                {
                    node.latency_ms = prev.latency_ms;
                    node.healthy = prev.healthy;
                    keep.insert(node.id.clone());
                }
            }
        }
        chain::restore(old, cfg, &mut keep);
        keep
    }

    pub(super) fn retain(&self, keep: &HashSet<String>) {
        self.states.write().retain(|id, status| {
            let valid = keep.contains(id);
            if !valid {
                match status {
                    Status::Running(task) | Status::Queued(task) => task.abort(),
                    Status::Finished(_) => {}
                }
            }
            valid
        });
    }

    pub(super) fn cancel_all(&self) {
        self.retain(&HashSet::new());
    }

    /// Counts of queued and in-flight tasks. An in-flight task owns a permit,
    /// so `running` can never exceed `MAX_PROBES`. Test-only introspection.
    #[cfg(test)]
    pub(super) fn counts(&self) -> (usize, usize) {
        let states = self.states.read();
        let queued = states
            .values()
            .filter(|s| matches!(s, Status::Queued(_)))
            .count();
        let running = states
            .values()
            .filter(|s| matches!(s, Status::Running(_)))
            .count();
        (queued, running)
    }

    #[cfg(test)]
    pub(super) fn has_pending(&self) -> bool {
        self.states
            .read()
            .values()
            .any(|s| matches!(s, Status::Queued(_) | Status::Running(_)))
    }
}

impl UnifiedCore {
    /// Schedule all requested nodes (or every configured node when `ids` is
    /// empty) through one bounded queue. Returns how many unique probes were
    /// queued immediately. Nodes beyond the eight-slot limit wait for a slot.
    pub fn probe_all_nodes(&self, ids: &[String]) -> Result<usize> {
        self.probe_nodes_queued(ids).map(|queued| queued.len())
    }

    pub(super) fn probe_nodes_queued(&self, ids: &[String]) -> Result<Vec<String>> {
        let ctx = self.probe_context();
        let _gate = self.probe_gate()?;
        let cfg = self.config.read();
        let targets: Vec<String> = if ids.is_empty() {
            cfg.proxies
                .iter()
                .map(|n| n.id.clone())
                .chain(cfg.proxy_chains.iter().map(|c| c.id.clone()))
                .collect()
        } else {
            ids.to_vec()
        };
        let pending = ctx
            .probes
            .states
            .read()
            .values()
            .filter(|s| !matches!(s, Status::Finished(_)))
            .count();
        let unique = targets.iter().collect::<HashSet<_>>();
        ensure!(
            pending
                + unique
                    .iter()
                    .filter(|id| !matches!(
                        ctx.probes.states.read().get(**id),
                        Some(Status::Queued(_) | Status::Running(_))
                    ))
                    .count()
                <= MAX_QUEUED,
            Problem::new(tr::probe_full, "PF1203")
        );
        let mut queued = Vec::new();
        let mut first_error = None;
        let mut seen = HashSet::new();
        for id in targets {
            if !seen.insert(id.clone()) {
                continue;
            }
            let target = match target_for(&id, &cfg, &ctx.policy) {
                Ok(target) => target,
                Err(err) => {
                    first_error.get_or_insert(err);
                    continue;
                }
            };
            match schedule(&ctx, id.clone(), target, true) {
                Ok(_) => queued.push(id),
                Err(err) => {
                    // An already-running or already-queued node is a benign
                    // duplicate in a batch, never a batch-level failure.
                    let benign = err
                        .downcast_ref::<Problem>()
                        .is_some_and(|problem| problem.code() == "PF1202");
                    if !benign {
                        first_error.get_or_insert(err);
                    }
                }
            }
        }
        if queued.is_empty() {
            if let Some(err) = first_error {
                return Err(err);
            }
        }
        Ok(queued)
    }

    /// Schedule a bounded check of a configured node, never blocking the UI on DNS or TCP.
    pub fn probe_node(&self, id: &str) -> Result<()> {
        self.launch_probe(id).map(drop)
    }

    pub(super) fn launch_probe(&self, id: &str) -> Result<JoinHandle<()>> {
        let ctx = self.probe_context();
        let _gate = self.probe_gate()?;
        let cfg = self.config.read();
        let target = target_for(id, &cfg, &ctx.policy)?;
        drop(cfg);
        let task = schedule(&ctx, id.to_owned(), target, false)?
            .expect("immediate probes always return their join handle");
        Ok(task)
    }

    /// Most recently observed server address of each family for this endpoint.
    #[cfg(feature = "desktop")]
    pub fn node_server_ips(
        &self,
        id: &str,
    ) -> (Option<std::net::Ipv4Addr>, Option<std::net::Ipv6Addr>) {
        self.loop_guard.server_ips(id)
    }

    /// The server IP actually reached by the last successful TCP probe, never an exit IP.
    #[cfg(test)]
    pub fn node_server_ip(&self, id: &str) -> Option<std::net::IpAddr> {
        match self.lifecycle.probes.states.read().get(id)? {
            Status::Finished(Observation::Reachable(_, ip)) => Some(*ip),
            _ => None,
        }
    }

    /// Whether any node or chain probe is currently queued or running.
    #[cfg(feature = "desktop")]
    pub fn any_probe_running(&self) -> bool {
        self.lifecycle
            .probes
            .states
            .read()
            .values()
            .any(|s| matches!(s, Status::Queued(_) | Status::Running(_)))
    }

    /// A TCP connect result does not verify a proxy protocol or UDP capability.
    pub fn probe_status(&self, id: &str) -> Option<String> {
        Some(match self.lifecycle.probes.states.read().get(id)? {
            Status::Queued(_) | Status::Running(_) => tr::probing().to_owned(),
            Status::Finished(label) => label.to_string(),
        })
    }
}

/// Publish probe observations to new connections without touching other settings.
fn republish(policy: &LiveRules, cfg: parking_lot::RwLockWriteGuard<'_, AppConfig>) {
    let tables = super::policy::tables(&cfg);
    let default = cfg.default_action.clone();
    let default_policy = proxyfilter_core::DefaultRulePolicy {
        enabled: cfg.default_rule_enabled,
        priority: cfg.default_rule_priority,
    };
    drop(cfg);
    policy
        .0
        .load()
        .rules
        .hot_reload_with_chains(tables, default, default_policy);
}

pub(super) async fn measure(
    targets: impl ToSocketAddrs,
    bind_nic_id: Option<&str>,
    local: SocketAddr,
    guard: &LoopGuard,
) -> (bool, Option<u32>, Observation) {
    let start = Instant::now();
    let mut attempted = false;
    let result = timeout(TIMEOUT, async {
        let targets: Vec<_> = lookup_host(targets)
            .await
            .map_err(|_| Problem::new(tr::resolve, "PF1204"))?
            .take(8)
            .collect();
        let total = targets.len();
        let deadline = start + TIMEOUT;
        let mut last_err = Problem::new(tr::refused, "PF1208");
        for (idx, target) in targets.into_iter().enumerate() {
            // A previous refusal cannot authorize fallback if this address is
            // denied locally or times out before reaching the connect step.
            attempted = false;
            if guard
                .check_listener_loop(&target.ip().to_string(), target.port(), local)
                .is_some()
            {
                return Err(Problem::new(tr::self_loop, "PF1205"));
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                last_err = Problem::new(tr::timeout, "PF1209");
                break;
            }
            let socket = if target.is_ipv4() {
                TcpSocket::new_v4()
            } else {
                TcpSocket::new_v6()
            }
            .map_err(|_| Problem::new(tr::socket, "PF1206"))?;
            if let Some(id) = bind_nic_id {
                if let Err(err) = bind_tcp_interface(&socket, target, id).await {
                    if err
                        .downcast_ref::<proxyfilter_engine::nic::NicFamilyMismatch>()
                        .is_some()
                    {
                        last_err = Problem::new(tr::bind, "PF1207");
                        continue;
                    }
                    return Err(Problem::new(tr::bind, "PF1207"));
                }
            }
            guard
                .socket_guard(bind_nic_id.is_some())
                .protect(&socket, target)
                .map_err(|_| Problem::new(tr::bind, "PF1207"))?;
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                last_err = Problem::new(tr::timeout, "PF1209");
                break;
            }
            let left = (total - idx) as u32;
            let per_target = (remaining / left)
                .max(Duration::from_millis(250))
                .min(TIMEOUT)
                .min(remaining);
            attempted = true;
            match timeout(per_target, socket.connect(target)).await {
                Ok(Ok(_)) => return Ok(target.ip()),
                Ok(Err(_)) => last_err = Problem::new(tr::refused, "PF1208"),
                Err(_) => last_err = Problem::new(tr::timeout, "PF1209"),
            }
        }
        Err(last_err)
    })
    .await;
    let elapsed = start.elapsed().as_millis().min(u32::MAX as u128) as u32;
    let (ok, message) = match result {
        Ok(Ok(ip)) => (true, Observation::Reachable(elapsed, ip)),
        Ok(Err(reason)) => (false, Observation::Failed(reason)),
        Err(_) => (
            false,
            Observation::Failed(Problem::new(tr::timeout, "PF1209")),
        ),
    };
    // An unavailable NIC or unresolved address cannot authorize a direct fallback.
    (ok, attempted.then_some(elapsed), message)
}
