//! Node and chain timing. With a test address (the default), a probe runs the
//! proxy handshake with the node's own credentials and times a `HEAD` request to
//! that address through it. With the address cleared, only TCP reachability is
//! checked: no handshake, credentials or payload (see `chain` for chains).

mod chain;
#[cfg(feature = "console")]
mod trial;

use super::{lifecycle::listener, notices, policy::LiveRules, CommandState, Session, UnifiedCore};
use crate::{i18n::runtime as tr, problem::Problem};
use anyhow::{ensure, Context, Result};
use parking_lot::{Mutex, RwLock};
use proxyfilter_core::{
    nic_members, AppConfig, LatencyTarget, NicMissingPolicy, ProxyNode, ProxyProtocol,
    ShadowsocksCipher, UpstreamRoute,
};
use proxyfilter_engine::chain::{check_route, tunnel};
use proxyfilter_engine::dns::resolve_node;
use proxyfilter_engine::mixed::{vpn_sign_in, vpn_tunnel};
use proxyfilter_engine::upstream::UpstreamStream;
use proxyfilter_engine::{
    latency::request_delay,
    nic::{connect_tcp_interface, NicFamilyMismatch},
    LoopGuard,
};
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::{lookup_host, TcpSocket, TcpStream, ToSocketAddrs};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::{AbortHandle, JoinHandle};
use tokio::time::timeout;

const MAX_PROBES: usize = 8;
/// Upper bound on pending jobs accepted by one batch, so a large or hostile
/// id list cannot grow the queue without limit. Eight are in flight at most.
const MAX_QUEUED: usize = 1024;
const TIMEOUT: Duration = Duration::from_secs(3);
/// Proxy handshake, TLS and two requests to the test address, after the
/// node's port has answered.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);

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
    username: Option<String>,
    password: Option<String>,
    ipsec_psk: Option<String>,
    cipher: Option<ShadowsocksCipher>,
    tls_skip_verify: bool,
    dns: Vec<String>,
}

/// What a scheduled probe measures. A chain's observation is keyed by its hop
/// list and the listener; its route is resolved once, when the probe is
/// scheduled, from the policy new connections use at that moment.
#[derive(Clone)]
enum Target {
    Node {
        endpoint: Endpoint,
        node: Box<ProxyNode>,
        url: Option<LatencyTarget>,
    },
    Chain {
        signature: Vec<chain::HopSpec>,
        local: SocketAddr,
        route: Option<UpstreamRoute>,
        url: Option<LatencyTarget>,
    },
}

impl Target {
    /// Whether two snapshots describe the same observation. The resolved route
    /// is not compared: it follows group health, not the user's edits.
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Node {
                    endpoint: a,
                    url: ua,
                    ..
                },
                Self::Node {
                    endpoint: b,
                    url: ub,
                    ..
                },
            ) => a == b && ua == ub,
            (
                Self::Chain {
                    signature: a,
                    local: la,
                    url: ua,
                    ..
                },
                Self::Chain {
                    signature: b,
                    local: lb,
                    url: ub,
                    ..
                },
            ) => a == b && la == lb && ua == ub,
            _ => false,
        }
    }
}

pub(super) struct Probes {
    states: RwLock<HashMap<String, Status>>,
    udp_states: RwLock<HashMap<String, UdpStatus>>,
    /// Eight permits bound every probe, batch or single, to the same ceiling.
    /// Batch tasks wait on `acquire_owned`; `launch_probe` uses `try_acquire_owned`
    /// so a single request still fails immediately when all slots are busy.
    permits: Arc<Semaphore>,
    /// Unsaved hops under test in the chain editor.
    #[cfg(feature = "console")]
    trial: Mutex<trial::Trial>,
}

enum Status {
    /// Scheduled but waiting for a permit. Still an active job: `probe_status`
    /// reports progress and duplicate requests are rejected.
    Queued(AbortHandle),
    Running(AbortHandle),
    Finished(Observation),
}

enum UdpStatus {
    Running(AbortHandle, UdpKey),
    Finished(proxyfilter_engine::UdpProbeOutcome),
}

#[derive(Clone, PartialEq, Eq)]
struct UdpKey {
    endpoint: Endpoint,
    supports_udp: bool,
}

impl Default for Probes {
    fn default() -> Self {
        Self {
            states: RwLock::new(HashMap::new()),
            udp_states: RwLock::new(HashMap::new()),
            permits: Arc::new(Semaphore::new(MAX_PROBES)),
            #[cfg(feature = "console")]
            trial: Mutex::default(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Observation {
    Reachable(u32, std::net::IpAddr),
    ChainReachable(u32),
    /// Round trip to the test address through a node.
    Delay(u32, std::net::IpAddr),
    ChainDelay(u32),
    Failed(Problem),
}

impl std::fmt::Display for Observation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Reachable(ms, _) => f.write_str(&tr::reachable(ms)),
            Self::ChainReachable(ms) => f.write_str(&tr::chain_reachable(ms)),
            Self::Delay(ms, _) | Self::ChainDelay(ms) => f.write_str(&tr::delay(ms)),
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
    #[cfg(feature = "console")]
    log: Arc<proxyfilter_core::MemoryLogRing>,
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
            #[cfg(feature = "console")]
            log: Arc::clone(self.telemetry.mem_logs()),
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

/// The path a list of hops would be dialed with right now, saved or not.
#[cfg(feature = "console")]
pub(super) fn draft_route(hops: &[String], cfg: &AppConfig) -> Option<UpstreamRoute> {
    const DRAFT: &str = "chain-draft";
    let chain = proxyfilter_core::ProxyChain {
        id: DRAFT.into(),
        hops: hops.to_vec(),
        ..Default::default()
    };
    proxyfilter_core::preview_chain_route(
        DRAFT,
        &cfg.proxies,
        &cfg.proxy_groups,
        std::slice::from_ref(&chain),
    )
}

/// The first `n` of `hops` as a connection through all of them would dial
/// them: a group picks with the whole chain in view. While a later hop can't be
/// used, the first `n` are resolved on their own.
#[cfg(feature = "console")]
pub(super) fn draft_layer(hops: &[String], n: usize, cfg: &AppConfig) -> Option<UpstreamRoute> {
    let Some(whole) = draft_route(hops, cfg) else {
        return draft_route(&hops[..n], cfg);
    };
    let mut via = whole.via;
    via.push(whole.exit);
    via.truncate(n);
    let exit = via.pop()?;
    Some(UpstreamRoute { via, exit })
}

/// Resolve a node id to the snapshot stored with a scheduled probe.
/// Unknown ids and unavailable listeners are rejected before any task starts.
fn node_target(id: &str, cfg: &AppConfig) -> Result<Target> {
    let node = cfg
        .proxies
        .iter()
        .find(|p| p.id == id)
        .context(Problem::new(tr::no_node, "PF1201"))?;
    let endpoint = Endpoint {
        host: node.host.clone(),
        port: node.port,
        protocol: node.protocol,
        bind_nic_id: node.bind_nic_id.clone(),
        local: listener(cfg)?,
        username: node.username.clone(),
        password: node.password.clone(),
        ipsec_psk: node.ipsec_psk.clone(),
        cipher: node.cipher,
        tls_skip_verify: node.tls_skip_verify,
        dns: node.dns.clone(),
    };
    Ok(Target::Node {
        endpoint,
        node: Box::new(node.clone()),
        url: cfg.latency_target(),
    })
}

/// Resolve a node or chain id to the snapshot stored with a scheduled probe.
fn target_for(id: &str, cfg: &AppConfig, policy: &LiveRules) -> Result<Target> {
    match cfg.proxy_chains.iter().find(|c| c.id == id) {
        Some(chain) => Ok(Target::Chain {
            signature: chain::signature(&chain.hops, cfg),
            local: listener(cfg)?,
            route: policy.0.load().rules.snapshot().lookup_route(id),
            url: cfg.latency_target(),
        }),
        None => node_target(id, cfg),
    }
}

/// Whether `target` still describes what `id` is in the current configuration.
fn still_current(id: &str, cfg: &AppConfig, target: &Target) -> bool {
    let current = match cfg.proxy_chains.iter().find(|c| c.id == id) {
        Some(chain) => listener(cfg).map(|local| Target::Chain {
            signature: chain::signature(&chain.hops, cfg),
            local,
            route: None,
            url: cfg.latency_target(),
        }),
        None => node_target(id, cfg),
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
        Target::Node {
            endpoint,
            node,
            url,
        } => match url {
            Some(url) => measure_delay(node, endpoint.local, &ctx.guard, url).await,
            None if node.protocol.is_vpn() => measure_vpn(node, &ctx.guard, None).await,
            None => {
                let host = proxyfilter_core::bare_ip_host(&endpoint.host);
                match node_addresses(node, host, endpoint.port).await {
                    Ok(targets) => {
                        measure(
                            &targets[..],
                            endpoint.bind_nic_id.as_deref(),
                            endpoint.local,
                            &ctx.guard,
                        )
                        .await
                    }
                    Err(problem) => (false, None, Observation::Failed(problem)),
                }
            }
        },
        Target::Chain {
            local, route, url, ..
        } => chain::measure_chain(route.clone(), *local, &ctx.guard, url.as_ref()).await,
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
        let mut states = ctx.probes.states.write();
        if !matches!(states.get(&id), Some(Status::Running(handle)) if handle.id() == task_id) {
            return;
        }
        // Never apply an observation taken against an old endpoint, hop list or listener.
        if !still_current(&id, &cfg, &target) {
            states.remove(&id);
            return;
        }
        // Keep the job pending until the cache and the routing policy agree.
        // Release the map while compiling, with the session still serializing writers.
        drop(states);
        #[cfg(feature = "console")]
        if let Observation::Failed(problem) = message {
            notices::check_failed(&ctx.log, problem);
        }
        let is_chain = matches!(target, Target::Chain { .. });
        let routing_changed = ctx
            .policy
            .0
            .load()
            .rules
            .snapshot()
            .observation_changes_routing(&id, is_chain, healthy, elapsed);
        match target {
            Target::Node { .. } => {
                if let Some(current) = cfg.proxies.iter_mut().find(|p| p.id == id) {
                    if let Observation::Reachable(_, ip) | Observation::Delay(_, ip) = message {
                        ctx.guard.record_server(current, ip);
                    }
                    current.healthy = healthy;
                    current.latency_ms = elapsed;
                    if routing_changed {
                        republish(&ctx.policy, cfg);
                    } else {
                        drop(cfg);
                        ctx.policy
                            .0
                            .load()
                            .rules
                            .update_node_observation(&id, healthy, elapsed);
                    }
                }
            }
            Target::Chain { .. } => {
                if let Some(current) = cfg.proxy_chains.iter_mut().find(|c| c.id == id) {
                    current.healthy = healthy;
                    current.latency_ms = elapsed;
                    if routing_changed {
                        republish(&ctx.policy, cfg);
                    } else {
                        drop(cfg);
                        ctx.policy
                            .0
                            .load()
                            .rules
                            .update_chain_observation(&id, healthy, elapsed);
                    }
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
        // Numbers taken against another test address are not comparable.
        let same_probe = old.mixed_listen_addr == cfg.mixed_listen_addr
            && old.latency_target() == cfg.latency_target();
        for node in &mut cfg.proxies {
            // Never accept user-provided health or a result from an earlier endpoint.
            node.latency_ms = None;
            node.healthy = false;
            if let Some(prev) = previous.get(&node.id) {
                if prev.host == node.host
                    && prev.port == node.port
                    && prev.protocol == node.protocol
                    && prev.bind_nic_id == node.bind_nic_id
                    && prev.username == node.username
                    && prev.password == node.password
                    && prev.ipsec_psk == node.ipsec_psk
                    && prev.cipher == node.cipher
                    && prev.tls_skip_verify == node.tls_skip_verify
                    && prev.dns == node.dns
                    && prev.supports_udp == node.supports_udp
                    && same_probe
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
        self.udp_states.write().retain(|id, status| {
            let valid = keep.contains(id);
            if !valid {
                if let UdpStatus::Running(task, _) = status {
                    task.abort();
                }
            }
            valid
        });
    }

    pub(super) fn cancel_all(&self) {
        self.retain(&HashSet::new());
        #[cfg(feature = "console")]
        self.trial.lock().clear();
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
    #[cfg(feature = "console")]
    pub fn node_server_ips(
        &self,
        id: &str,
    ) -> (Option<std::net::Ipv4Addr>, Option<std::net::Ipv6Addr>) {
        let live = self.loop_guard.server_ips(id);
        self.lifecycle.ip_info.server_ips(id, live)
    }

    /// The server IP actually reached by the last successful probe, never an exit IP.
    #[cfg(test)]
    pub fn node_server_ip(&self, id: &str) -> Option<std::net::IpAddr> {
        match self.lifecycle.probes.states.read().get(id)? {
            Status::Finished(Observation::Reachable(_, ip) | Observation::Delay(_, ip)) => {
                Some(*ip)
            }
            _ => None,
        }
    }

    /// Whether any node or chain probe is currently queued or running.
    #[cfg(feature = "console")]
    pub fn any_probe_running(&self) -> bool {
        self.lifecycle
            .probes
            .states
            .read()
            .values()
            .any(|s| matches!(s, Status::Queued(_) | Status::Running(_)))
            || self
                .lifecycle
                .probes
                .udp_states
                .read()
                .values()
                .any(|s| matches!(s, UdpStatus::Running(_, _)))
    }

    /// Neither a timed request nor a TCP connect verifies UDP support.
    pub fn probe_status(&self, id: &str) -> Option<String> {
        Some(match self.lifecycle.probes.states.read().get(id)? {
            Status::Queued(_) | Status::Running(_) => tr::probing().to_owned(),
            Status::Finished(label) => label.to_string(),
        })
    }

    /// Latest real UDP relay & NAT mapping check state for one node.
    pub fn udp_probe_state(&self, id: &str) -> Option<super::shared::UdpProbeState> {
        Some(match self.lifecycle.probes.udp_states.read().get(id)? {
            UdpStatus::Running(_, _) => super::shared::UdpProbeState::Running,
            UdpStatus::Finished(outcome) => super::shared::UdpProbeState::Done(*outcome),
        })
    }

    /// Queue real UDP relay & NAT mapping probes for the given node IDs (or
    /// all UDP-enabled nodes when `ids` is empty). Returns how many probes started.
    pub fn probe_nodes_udp(&self, ids: &[String]) -> Result<usize> {
        let ctx = self.probe_context();
        let _gate = self.probe_gate()?;
        let cfg = self.config.read();
        let targets: Vec<String> = if ids.is_empty() {
            cfg.proxies
                .iter()
                .filter(|n| n.supports_udp && n.protocol.supports_mixed_udp())
                .map(|n| n.id.clone())
                .collect()
        } else {
            ids.to_vec()
        };
        let mut states = ctx.probes.udp_states.write();
        let pending = states
            .values()
            .filter(|s| matches!(s, UdpStatus::Running(_, _)))
            .count();
        let unique = targets.iter().collect::<HashSet<_>>();
        ensure!(
            pending
                + unique
                    .iter()
                    .filter(|id| !matches!(states.get(**id), Some(UdpStatus::Running(_, _))))
                    .count()
                <= MAX_QUEUED,
            Problem::new(tr::probe_full, "PF1203")
        );
        let mut started = 0usize;
        let mut seen = HashSet::new();
        for id in targets {
            if !seen.insert(id.clone()) {
                continue;
            }
            let Ok(Target::Node { endpoint, node, .. }) = node_target(&id, &cfg) else {
                continue;
            };
            if !node.supports_udp || !node.protocol.supports_mixed_udp() {
                continue;
            }
            let key = UdpKey {
                endpoint,
                supports_udp: node.supports_udp,
            };
            if matches!(states.get(&id), Some(UdpStatus::Running(_, _))) {
                continue;
            }
            let ctx_c = ctx.clone();
            let id_c = id.clone();
            let key_c = key.clone();
            let task = ctx.runtime.spawn(async move {
                let Ok(_permit) = ctx_c.probes.permits.clone().acquire_owned().await else {
                    return;
                };
                let outcome =
                    proxyfilter_engine::probe_node_udp(&node, key_c.endpoint.local, &ctx_c.guard)
                        .await;
                let task_id = tokio::task::id();
                let gate = ctx_c.session.lock();
                if gate.as_ref().is_none_or(|s| s.closing) {
                    return;
                }
                let cfg = ctx_c.config.0.read();
                let mut states = ctx_c.probes.udp_states.write();
                let still_same = matches!(
                    states.get(&id_c),
                    Some(UdpStatus::Running(handle, cur))
                        if handle.id() == task_id && cur == &key_c
                );
                if !still_same {
                    return;
                }
                let still_matches = node_target(&id_c, &cfg).is_ok_and(|target| {
                    matches!(target, Target::Node { endpoint, node, .. }
                        if endpoint == key_c.endpoint && node.supports_udp == key_c.supports_udp)
                });
                if still_matches {
                    states.insert(id_c, UdpStatus::Finished(outcome));
                } else {
                    states.remove(&id_c);
                }
            });
            states.insert(id, UdpStatus::Running(task.abort_handle(), key));
            started += 1;
        }
        Ok(started)
    }

    /// Run a single node's real UDP probe on the runtime.
    pub fn probe_node_udp(&self, id: &str) -> Result<usize> {
        self.probe_nodes_udp(&[id.to_owned()])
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

fn millis(start: Instant) -> u32 {
    start.elapsed().as_millis().min(u32::MAX as u128) as u32
}

pub(super) async fn measure(
    targets: impl ToSocketAddrs,
    bind_nic_id: Option<&str>,
    local: SocketAddr,
    guard: &LoopGuard,
) -> (bool, Option<u32>, Observation) {
    let start = Instant::now();
    let (attempted, result) = connect(targets, bind_nic_id, local, guard).await;
    let elapsed = millis(start);
    let (ok, message) = match result {
        Ok((_, ip)) => (true, Observation::Reachable(elapsed, ip)),
        Err(reason) => (false, Observation::Failed(reason)),
    };
    // An unavailable NIC or unresolved address cannot authorize a direct fallback.
    (ok, attempted.then_some(elapsed), message)
}

/// The node's server addresses, from its own DNS when it has one.
async fn node_addresses(
    node: &ProxyNode,
    host: &str,
    port: u16,
) -> Result<Vec<SocketAddr>, Problem> {
    match timeout(TIMEOUT, resolve_node(node, host, port)).await {
        Ok(Ok(targets)) => Ok(targets),
        _ => Err(Problem::new(tr::resolve, "PF1204")),
    }
}

/// Time the test address through one node.
async fn measure_delay(
    node: &ProxyNode,
    local: SocketAddr,
    guard: &LoopGuard,
    url: &LatencyTarget,
) -> (bool, Option<u32>, Observation) {
    if check_route(&UpstreamRoute::direct(node.clone())).is_err() {
        let problem = Problem::new(tr::node_incomplete, "PF1213");
        return (false, None, Observation::Failed(problem));
    }
    if node.protocol.is_vpn() {
        return measure_vpn(node, guard, Some(url)).await;
    }
    let start = Instant::now();
    let host = proxyfilter_core::bare_ip_host(&node.host);
    let targets = match node_addresses(node, host, node.port).await {
        Ok(targets) => targets,
        Err(problem) => return (false, None, Observation::Failed(problem)),
    };
    let (attempted, connected) =
        connect(&targets[..], node.bind_nic_id.as_deref(), local, guard).await;
    let (stream, ip) = match connected {
        Ok(connected) => connected,
        Err(reason) => {
            let elapsed = attempted.then_some(millis(start));
            return (false, elapsed, Observation::Failed(reason));
        }
    };
    let result = match UpstreamStream::new(stream) {
        Ok(stream) => through(stream, node, url).await,
        Err(_) => Err(Problem::new(tr::socket, "PF1206")),
    };
    match result {
        Ok(ms) => (true, Some(ms), Observation::Delay(ms, ip)),
        // The node's port answered; only the request through it failed. Leave
        // it unmeasured, so a mistyped or unreachable test address can never
        // make a group with direct fallback leave the proxy.
        Err(reason) => (false, None, Observation::Failed(reason)),
    }
}

/// A VPN server listens on UDP, so signing in is the reachability test, and the
/// timed request goes through the signed-in link.
async fn measure_vpn(
    node: &ProxyNode,
    guard: &LoopGuard,
    url: Option<&LatencyTarget>,
) -> (bool, Option<u32>, Observation) {
    let route = UpstreamRoute::direct(node.clone());
    let start = Instant::now();
    let signed_in = timeout(REQUEST_TIMEOUT, vpn_sign_in(&route, guard)).await;
    let elapsed = millis(start);
    let Ok(Ok(ip)) = signed_in else {
        let problem = Problem::new(tr::refused, "PF1208");
        return (false, Some(elapsed), Observation::Failed(problem));
    };
    let Some(url) = url else {
        return (true, Some(elapsed), Observation::Reachable(elapsed, ip));
    };
    let attempt = async {
        let (stream, _) = vpn_tunnel(&route, &url.host, url.port, guard)
            .await
            .map_err(|_| Problem::new(tr::proxy_refused, "PF1214"))?;
        let delay = request_delay(stream, url)
            .await
            .map_err(|_| Problem::new(tr::site_failed, "PF1215"))?;
        Ok::<_, Problem>(delay.as_millis().min(u32::MAX as u128) as u32)
    };
    match timeout(REQUEST_TIMEOUT, attempt).await {
        Ok(Ok(ms)) => (true, Some(ms), Observation::Delay(ms, ip)),
        Ok(Err(reason)) => (false, None, Observation::Failed(reason)),
        Err(_) => {
            let problem = Problem::new(tr::delay_timeout, "PF1216");
            (false, None, Observation::Failed(problem))
        }
    }
}

/// Ask `exit`, already connected on `stream`, for a tunnel to the test address
/// and time a request through it.
async fn through(
    stream: UpstreamStream,
    exit: &ProxyNode,
    url: &LatencyTarget,
) -> Result<u32, Problem> {
    let attempt = async {
        let stream = tunnel(stream, exit, &url.host, url.port)
            .await
            .map_err(|_| Problem::new(tr::proxy_refused, "PF1214"))?;
        let delay = request_delay(stream, url)
            .await
            .map_err(|_| Problem::new(tr::site_failed, "PF1215"))?;
        Ok(delay.as_millis().min(u32::MAX as u128) as u32)
    };
    timeout(REQUEST_TIMEOUT, attempt)
        .await
        .map_err(|_| Problem::new(tr::delay_timeout, "PF1216"))?
}

/// Open a protected TCP connection to the first address that answers. The flag
/// says whether a connect was actually attempted.
async fn connect(
    targets: impl ToSocketAddrs,
    bind_nic_id: Option<&str>,
    local: SocketAddr,
    guard: &LoopGuard,
) -> (bool, Result<(TcpStream, std::net::IpAddr), Problem>) {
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
            let left = (total - idx) as u32;
            let per_target = (remaining / left)
                .max(Duration::from_millis(250))
                .min(TIMEOUT)
                .min(remaining);
            // Set just before a connect starts, not by a failed bind.
            let started = AtomicBool::new(false);
            let prepare = |socket: &TcpSocket, bound: bool| {
                guard.socket_guard(bound).protect(socket, target)?;
                started.store(true, Ordering::Relaxed);
                Ok(())
            };
            let dial = async {
                let Some(id) = bind_nic_id else {
                    let socket = if target.is_ipv4() {
                        TcpSocket::new_v4()?
                    } else {
                        TcpSocket::new_v6()?
                    };
                    prepare(&socket, false)?;
                    return Ok(socket.connect(target).await);
                };
                // Each adapter of a set gets its share of this address's time.
                let each = per_target / nic_members(id).len().max(1) as u32;
                connect_tcp_interface(target, id, NicMissingPolicy::Block, each, prepare).await
            };
            let outcome: Result<anyhow::Result<_>, _> = timeout(per_target, dial).await;
            attempted = started.load(Ordering::Relaxed);
            match outcome {
                Ok(Ok(Ok(stream))) => return Ok((stream, target.ip())),
                Ok(Ok(Err(_))) => last_err = Problem::new(tr::refused, "PF1208"),
                Ok(Err(err)) if err.is::<NicFamilyMismatch>() => {
                    last_err = Problem::new(tr::bind, "PF1207");
                }
                Ok(Err(_)) => return Err(Problem::new(tr::bind, "PF1207")),
                Err(_) => last_err = Problem::new(tr::timeout, "PF1209"),
            }
        }
        Err(last_err)
    })
    .await;
    let result = result.unwrap_or_else(|_| Err(Problem::new(tr::timeout, "PF1209")));
    (attempted, result)
}
