//! On-demand TCP reachability only. Never send credentials or payload. A node probe
//! sends no proxy handshake; a chain probe (see `chain`) only asks its front hops to
//! open tunnels up to the exit node's TCP port.

mod chain;

use super::{lifecycle::listener, notices, CommandState, UnifiedCore};
use crate::{i18n::runtime as tr, problem::Problem};
use anyhow::{ensure, Context, Result};
use parking_lot::RwLock;
use proxyfilter_core::AppConfig;
use proxyfilter_engine::{nic::bind_tcp_interface, LoopGuard};
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::{lookup_host, TcpSocket, ToSocketAddrs};
use tokio::task::AbortHandle;
use tokio::time::timeout;

const MAX_PROBES: usize = 8;
const TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(super) struct Probes(RwLock<HashMap<String, Status>>);

enum Status {
    Running(AbortHandle),
    Finished(Observation),
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Observation {
    Reachable(u32),
    ChainReachable(u32),
    Failed(Problem),
}

impl std::fmt::Display for Observation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Reachable(ms) => f.write_str(&tr::reachable(ms)),
            Self::ChainReachable(ms) => f.write_str(&tr::chain_reachable(ms)),
            Self::Failed(problem) => std::fmt::Display::fmt(problem, f),
        }
    }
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
        self.0.write().retain(|id, status| {
            let valid = keep.contains(id);
            if !valid {
                if let Status::Running(task) = status {
                    task.abort();
                }
            }
            valid
        });
    }

    pub(super) fn cancel_all(&self) {
        self.retain(&HashSet::new());
    }
}

impl UnifiedCore {
    /// Probe multiple nodes cleanly (up to `MAX_PROBES` concurrent probes).
    /// Returns how many probes were queued immediately.
    pub fn probe_all_nodes(&self, ids: &[String]) -> Result<usize> {
        let targets: Vec<String> = if ids.is_empty() {
            self.config
                .read()
                .proxies
                .iter()
                .map(|n| n.id.clone())
                .chain(self.config.read().proxy_chains.iter().map(|c| c.id.clone()))
                .collect()
        } else {
            ids.to_vec()
        };
        let mut started = 0usize;
        for id in targets {
            match self.launch_probe(&id) {
                Ok(_) => started += 1,
                Err(err) => {
                    // Stop cleanly if the concurrency pool is full or another probe is already running.
                    if let Some(problem) = err.downcast_ref::<Problem>() {
                        if problem.code() == "PF1202" {
                            continue;
                        }
                        if problem.code() == "PF1203" {
                            break;
                        }
                    }
                    if started == 0 {
                        return Err(err);
                    }
                    break;
                }
            }
        }
        Ok(started)
    }

    /// Schedule a bounded check of a configured node, never blocking the UI on DNS or TCP.
    pub fn probe_node(&self, id: &str) -> Result<()> {
        self.launch_probe(id).map(drop)
    }

    pub(super) fn launch_probe(&self, id: &str) -> Result<tokio::task::JoinHandle<()>> {
        let session = Arc::clone(&self.lifecycle.session);
        let gate = self.lifecycle.session.try_lock().context(notices::BUSY)?;
        ensure!(gate.as_ref().is_some_and(|s| !s.closing), notices::CLOSING);
        ensure!(self.command_state() == CommandState::Idle, notices::BUSY);
        let cfg = self.config.read();
        if cfg.proxy_chains.iter().any(|c| c.id == id) {
            drop(cfg);
            return self.launch_chain_probe(id);
        }
        let node = cfg
            .proxies
            .iter()
            .find(|p| p.id == id)
            .context(Problem::new(tr::no_node, "PF1201"))?
            .clone();
        let local = listener(&cfg)?;
        let mut states = self.lifecycle.probes.0.write();
        ensure!(
            !matches!(states.get(id), Some(Status::Running(_))),
            Problem::new(tr::probe_busy, "PF1202")
        );
        ensure!(
            states
                .values()
                .filter(|s| matches!(s, Status::Running(_)))
                .count()
                < MAX_PROBES,
            Problem::new(tr::probe_full, "PF1203")
        );
        let pending = Arc::downgrade(&self.lifecycle.probes);
        let guard = Arc::clone(&self.loop_guard);
        let config = self.config.clone();
        let policy = self.rule_engine.clone();
        let task = self.runtime().spawn(async move {
            let (healthy, elapsed, message) = measure(
                (node.host.as_str(), node.port),
                node.bind_nic_id.as_deref(),
                local,
                &guard,
            ).await;
            let Some(probes) = pending.upgrade() else {
                return;
            };
            let gate = session.lock();
            if gate.as_ref().is_none_or(|s| s.closing) {
                return;
            }
            // A node may have been edited, removed and recreated under the same ID.
            let mut cfg = config.0.write();
            let mut states = probes.0.write();
            if !matches!(states.get(&node.id), Some(Status::Running(handle)) if handle.id() == tokio::task::id()) {
                return;
            }
            // A reachability failure is an expected probe result, not a journal event.
            states.insert(node.id.clone(), Status::Finished(message));
            drop(states);
            if let Some(current) = cfg.proxies.iter_mut().find(|p| p.id == node.id) {
                current.healthy = healthy;
                current.latency_ms = elapsed;
                republish(&policy, cfg);
            }
        });
        states.insert(id.to_owned(), Status::Running(task.abort_handle()));
        Ok(task)
    }

    /// A TCP connect result does not verify a proxy protocol or UDP capability.
    pub fn probe_status(&self, id: &str) -> Option<String> {
        Some(match self.lifecycle.probes.0.read().get(id)? {
            Status::Running(_) => tr::probing().to_owned(),
            Status::Finished(label) => label.to_string(),
        })
    }
}

/// Publish probe observations to new connections without touching other settings.
fn republish(policy: &super::policy::LiveRules, cfg: parking_lot::RwLockWriteGuard<'_, AppConfig>) {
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
        let targets = lookup_host(targets)
            .await
            .map_err(|_| Problem::new(tr::resolve, "PF1204"))?;
        for target in targets.take(8) {
            // A previous refusal cannot authorize fallback if this address is
            // denied locally or times out before reaching the connect step.
            attempted = false;
            if guard
                .check_listener_loop(&target.ip().to_string(), target.port(), local)
                .is_some()
            {
                return Err(Problem::new(tr::self_loop, "PF1205"));
            }
            let socket = if target.is_ipv4() {
                TcpSocket::new_v4()
            } else {
                TcpSocket::new_v6()
            }
            .map_err(|_| Problem::new(tr::socket, "PF1206"))?;
            if let Some(id) = bind_nic_id {
                bind_tcp_interface(&socket, target, id)
                    .await
                    .map_err(|_| Problem::new(tr::bind, "PF1207"))?;
            }
            attempted = true;
            if socket.connect(target).await.is_ok() {
                return Ok(());
            }
        }
        Err(Problem::new(tr::refused, "PF1208"))
    })
    .await;
    let elapsed = start.elapsed().as_millis().min(u32::MAX as u128) as u32;
    let (ok, message) = match result {
        Ok(Ok(())) => (true, Observation::Reachable(elapsed)),
        Ok(Err(reason)) => (false, Observation::Failed(reason)),
        Err(_) => (
            false,
            Observation::Failed(Problem::new(tr::timeout, "PF1209")),
        ),
    };
    // An unavailable NIC or unresolved address cannot authorize a direct fallback.
    (ok, attempted.then_some(elapsed), message)
}
