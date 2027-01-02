//! Proxy cores that serve a configured node on this machine.
//!
//! A node at `127.0.0.1:7890` is served by some local program (Clash, Xray,
//! sing-box …). Its own outbound connections must go direct, or a capturing
//! engine hands them back to that same node forever. The built-in name list
//! cannot know every core, so the serving processes are found from the kernel
//! socket table instead (see [`super::chain`]) and matched by process.
//!
//! The table is read before this program dials a local node: the core cannot
//! connect onwards for that request until it has been asked, so a freshly
//! started core is known before its first connection shows up.

use super::chain;
use super::LoopGuard;
use parking_lot::{Condvar, Mutex};
use proxyfilter_core::{AutoBypassReason, CompiledRuleSnapshot, DnsAndLeakConfig};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Cores may restart with a new process id; look again at most this often.
const REFRESH: Duration = Duration::from_secs(15);
/// Before dialing a local node, the table may be at most this old.
const BEFORE_DIAL: Duration = Duration::from_secs(1);
/// Local addresses learned from dialing nodes by name.
const MAX_DIALED: usize = 64;
/// Callers that have had their own look, forgotten when the list fills.
const MAX_VETTED: usize = 1024;

type Endpoint = (Option<IpAddr>, u16);

fn normalize_path(path: &str) -> String {
    let path = path.replace('\\', "/");
    if cfg!(any(windows, target_os = "macos")) || path.contains(':') {
        path.to_lowercase()
    } else {
        path
    }
}

#[derive(Default)]
struct State {
    /// Snapshot `(lineage_id, endpoints_epoch)` the endpoints were taken from.
    /// Unrelated rule reloads and probe observations keep this key unchanged.
    version: Option<(u64, u64)>,
    /// Monotonic generation bumped on every version change to discard stale scans.
    generation: u64,
    /// Endpoints `(ip, port)` of nodes whose host is this machine.
    /// `ip == None` represents `localhost` / `*.localhost` (matches loopback).
    endpoints: Vec<Endpoint>,
    /// Addresses of this machine that a node's host name turned out to be.
    dialed: Vec<Endpoint>,
    /// Processes serving those endpoints at the last look, with their paths.
    owners: HashMap<u32, String>,
    /// Processes `(pid, normalized_path)` whose dial already caused a look.
    vetted: HashSet<(u32, String)>,
    loaded_at: Option<Instant>,
    /// Last scan attempt timestamp, used to throttle failed background retries
    /// without overwriting `loaded_at` or clearing `owners`.
    last_attempt: Option<Instant>,
    /// Active scans currently running for this generation.
    in_flight: usize,
}

impl State {
    fn is_refreshing(&self) -> bool {
        self.in_flight > 0
    }

    fn all_endpoints(&self) -> Vec<Endpoint> {
        self.endpoints.iter().chain(&self.dialed).copied().collect()
    }

    fn covers(&self, hop: SocketAddr) -> bool {
        let ip = hop.ip().to_canonical();
        self.endpoints
            .iter()
            .chain(&self.dialed)
            .any(|&(known, port)| {
                port == hop.port() && known.map_or(ip.is_loopback(), |known| known == ip)
            })
    }

    /// Whether `pid` is one of the serving processes. A path that differs means
    /// the id was reused by another program.
    fn serves(&self, pid: u32, path: &str) -> bool {
        self.owners.get(&pid).is_some_and(|known| {
            known.is_empty() || path.is_empty() || chain::same_path(known, path)
        })
    }
}

/// Processes of local proxy cores, refreshed off the packet path.
#[derive(Default, Clone)]
pub(super) struct LocalCores {
    state: Arc<Mutex<State>>,
    /// Wakes `contains()` callers waiting on an in-flight initial scan.
    ready: Arc<Condvar>,
    /// One look at a time before a dial; the rest wait for its answer.
    gate: Arc<tokio::sync::Mutex<()>>,
}

/// Decrements `in_flight` and wakes waiters even if a scan panics or cancels.
struct Refreshing {
    state: Arc<Mutex<State>>,
    ready: Arc<Condvar>,
    generation: u64,
}

impl Drop for Refreshing {
    fn drop(&mut self) {
        {
            let mut state = self.state.lock();
            if state.generation == self.generation {
                state.in_flight = state.in_flight.saturating_sub(1);
            }
        }
        self.ready.notify_all();
    }
}

impl LocalCores {
    fn sync_version(
        state: &mut State,
        ready: &Condvar,
        guard: &LoopGuard,
        snapshot: &CompiledRuleSnapshot,
    ) {
        let key = (snapshot.lineage_id, snapshot.endpoints_epoch);
        if state.version != Some(key) {
            state.version = Some(key);
            state.generation = state.generation.wrapping_add(1);
            state.endpoints = local_node_endpoints(guard, snapshot);
            state.dialed.clear();
            state.owners.clear();
            state.vetted.clear();
            state.loaded_at = None;
            state.last_attempt = None;
            state.in_flight = 0;
            ready.notify_all();
        }
    }

    /// Store a fresh owner map for `generation`. When `owners` is `None` (table
    /// read failed), preserve the last valid `owners` instead of clearing it.
    fn store(state: &mut State, generation: u64, owners: Option<HashMap<u32, String>>) -> bool {
        if state.generation != generation {
            return false;
        }
        let now = Instant::now();
        state.last_attempt = Some(now);
        let Some(owners) = owners else {
            return false;
        };
        state.owners = owners;
        state.vetted.clear();
        state.loaded_at = Some(now);
        true
    }

    fn spawn_refresh(&self, state: &mut State) {
        let endpoints = state.all_endpoints();
        let generation = state.generation;
        state.in_flight += 1;
        state.last_attempt = Some(Instant::now());
        let shared = Arc::clone(&self.state);
        let ready = Arc::clone(&self.ready);
        let spawn = std::thread::Builder::new().spawn(move || {
            let _reset = Refreshing {
                state: Arc::clone(&shared),
                ready: Arc::clone(&ready),
                generation,
            };
            let owners = scan(&endpoints);
            Self::store(&mut shared.lock(), generation, owners);
        });
        if spawn.is_err() {
            state.in_flight = state.in_flight.saturating_sub(1);
            self.ready.notify_all();
        }
    }

    /// Look before `caller` is relayed to the node address `hop`. Returns
    /// whether `caller` itself serves a local node and must not be sent there.
    async fn before_dial(
        &self,
        guard: &LoopGuard,
        snapshot: &CompiledRuleSnapshot,
        hop: SocketAddr,
        (pid, path): (u32, &str),
    ) -> bool {
        if !guard.this_host.contains(hop.ip()) {
            return false;
        }
        let caller_key = (pid != 0).then(|| (pid, normalize_path(path)));
        // Fast path: only for an identified, already-vetted `(pid, path)` whose
        // hop is covered and whose snapshot is strictly fresher than `BEFORE_DIAL`.
        // Unknown callers (`pid == 0`) or expired caches (`>= BEFORE_DIAL` / `>= REFRESH`)
        // always run a synchronous gate-serialized scan instead of reusing stale data.
        if let Some(key) = caller_key.as_ref() {
            let mut state = self.state.lock();
            Self::sync_version(&mut state, &self.ready, guard, snapshot);
            if state.loaded_at.is_some_and(|at| at.elapsed() < BEFORE_DIAL)
                && state.covers(hop)
                && state.vetted.contains(key)
            {
                return state.serves(pid, path);
            }
        }
        let _turn = self.gate.lock().await;
        let job = {
            let mut state = self.state.lock();
            Self::sync_version(&mut state, &self.ready, guard, snapshot);
            let added = !state.covers(hop) && state.dialed.len() < MAX_DIALED;
            if added {
                state
                    .dialed
                    .push((Some(hop.ip().to_canonical()), hop.port()));
            }
            let stale = state.loaded_at.is_none_or(|at| at.elapsed() >= BEFORE_DIAL);
            let needs_vet = caller_key
                .as_ref()
                .is_none_or(|key| !state.vetted.contains(key));
            if added || stale || needs_vet {
                state.in_flight += 1;
                state.last_attempt = Some(Instant::now());
                Some((state.all_endpoints(), state.generation))
            } else {
                None
            }
        };
        if let Some((endpoints, generation)) = job {
            let shared = Arc::clone(&self.state);
            let ready = Arc::clone(&self.ready);
            let _ = tokio::task::spawn_blocking(move || {
                let _reset = Refreshing {
                    state: Arc::clone(&shared),
                    ready: Arc::clone(&ready),
                    generation,
                };
                let owners = scan(&endpoints);
                let mut state = shared.lock();
                if Self::store(&mut state, generation, owners) {
                    if let Some(key) = caller_key {
                        if state.vetted.len() >= MAX_VETTED {
                            state.vetted.clear();
                        }
                        state.vetted.insert(key);
                    }
                }
            })
            .await;
        }
        pid != 0 && self.state.lock().serves(pid, path)
    }

    fn contains(
        &self,
        guard: &LoopGuard,
        snapshot: &CompiledRuleSnapshot,
        pid: u32,
        path: &str,
    ) -> bool {
        if pid == 0 {
            return false;
        }
        let mut state = self.state.lock();
        Self::sync_version(&mut state, &self.ready, guard, snapshot);
        if state.endpoints.is_empty() && state.dialed.is_empty() {
            return false;
        }
        let Some(loaded_at) = state.loaded_at else {
            if state.is_refreshing() {
                // Another caller is already running the initial scan for this
                // generation; wait until it completes so the core's very first
                // outbound connections are judged against real owner data.
                let generation = state.generation;
                while state.generation == generation
                    && state.loaded_at.is_none()
                    && state.is_refreshing()
                {
                    self.ready.wait(&mut state);
                }
                Self::sync_version(&mut state, &self.ready, guard, snapshot);
                if state.endpoints.is_empty() && state.dialed.is_empty() {
                    return false;
                }
                return state.serves(pid, path);
            }
            if state
                .last_attempt
                .is_some_and(|at| at.elapsed() < BEFORE_DIAL)
            {
                return false;
            }
            // First look after a change: answer from fresh data while
            // preventing concurrent callers from issuing duplicate scans.
            let endpoints = state.all_endpoints();
            let generation = state.generation;
            state.in_flight += 1;
            state.last_attempt = Some(Instant::now());
            drop(state);
            let _reset = Refreshing {
                state: Arc::clone(&self.state),
                ready: Arc::clone(&self.ready),
                generation,
            };
            let owners = scan(&endpoints);
            let mut state = self.state.lock();
            Self::store(&mut state, generation, owners);
            return state.serves(pid, path);
        };
        let stale = loaded_at.elapsed() >= REFRESH;
        let retry_ready = state
            .last_attempt
            .is_none_or(|at| at.elapsed() >= BEFORE_DIAL);
        if stale && retry_ready && !state.is_refreshing() {
            self.spawn_refresh(&mut state);
        }
        state.serves(pid, path)
    }

    #[cfg(test)]
    pub fn set_for_test(&self, snapshot: &CompiledRuleSnapshot, ports: &[u16], pids: &[u32]) {
        let mut state = self.state.lock();
        state.version = Some((snapshot.lineage_id, snapshot.endpoints_epoch));
        state.generation = state.generation.wrapping_add(1);
        state.endpoints = ports.iter().map(|&p| (None, p)).collect();
        state.owners = pids.iter().map(|&pid| (pid, String::new())).collect();
        state.vetted.clear();
        state.loaded_at = Some(Instant::now());
        state.last_attempt = state.loaded_at;
        state.in_flight = 0;
        self.ready.notify_all();
    }
}

/// One look at the machine: the processes serving `endpoints`. Our own process
/// is left out; it is our Mixed port, never a separate core. Returns `None`
/// when the kernel socket table could not be read.
fn scan(endpoints: &[Endpoint]) -> Option<HashMap<u32, String>> {
    if endpoints.is_empty() {
        return Some(HashMap::new());
    }
    let sockets = crate::connections::try_owned_sockets()?;
    let procs = crate::process::list_process_nodes()
        .into_iter()
        .map(|node| {
            let process = chain::Process {
                parent: node.parent,
                path: node.path,
            };
            (node.pid, process)
        })
        .collect();
    Some(chain::serving(
        &sockets,
        &procs,
        endpoints,
        std::process::id(),
    ))
}

fn local_node_endpoints(
    guard: &LoopGuard,
    snapshot: &CompiledRuleSnapshot,
) -> Vec<(Option<IpAddr>, u16)> {
    let mut endpoints: Vec<(Option<IpAddr>, u16)> = snapshot
        .proxies()
        .into_iter()
        .filter_map(|node| {
            let host = node.host.trim().trim_matches(['[', ']']);
            match host.parse::<IpAddr>() {
                Ok(ip) if guard.this_host.contains(ip) => {
                    Some((Some(ip.to_canonical()), node.port))
                }
                Err(_) => {
                    let name = host.trim_end_matches('.').to_ascii_lowercase();
                    (name == "localhost" || name.ends_with(".localhost"))
                        .then_some((None, node.port))
                }
                _ => None,
            }
        })
        .collect();
    endpoints.sort_unstable();
    endpoints.dedup();
    endpoints
}

#[cfg(test)]
fn local_node_ports(guard: &LoopGuard, snapshot: &CompiledRuleSnapshot) -> Vec<u16> {
    let mut ports: Vec<u16> = local_node_endpoints(guard, snapshot)
        .into_iter()
        .map(|(_, port)| port)
        .collect();
    ports.sort_unstable();
    ports.dedup();
    ports
}

/// How a flow matched loop-prevention auto-bypass rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AutoBypassKind {
    /// Windows Dnscache (`svchost.exe` -> port 53): always direct.
    DnsCacheLoop,
    /// The process serves a configured local node: never
    /// proxy (would loop back into itself), though physical `DirectNic` and
    /// explicit non-proxy rules remain safe.
    LocalUpstreamPid,
    /// Matched `BUILTIN_PROXY_CORES` or `exempt_process_names` only: bypass to
    /// direct unless an explicit user process rule or `DirectNic` rule matched.
    StaticNameList,
}

impl AutoBypassKind {
    pub(crate) fn reason(self) -> AutoBypassReason {
        match self {
            Self::DnsCacheLoop => AutoBypassReason::DnsCacheLoop,
            Self::LocalUpstreamPid | Self::StaticNameList => AutoBypassReason::ProxyCore,
        }
    }
}

impl LoopGuard {
    /// One decision for every engine: the configured name list and Windows
    /// Dnscache guard first, then the owner of a local proxy node's listener.
    pub fn auto_bypass(
        &self,
        dns: &DnsAndLeakConfig,
        snapshot: &CompiledRuleSnapshot,
        pid: u32,
        name: &str,
        path: &str,
        dst_port: u16,
    ) -> Option<AutoBypassReason> {
        self.auto_bypass_kind(dns, snapshot, pid, name, path, dst_port)
            .map(AutoBypassKind::reason)
    }

    /// Classify loop-prevention matches so explicit user rules targeting a
    /// non-upstream proxy core (and physical `DirectNic` bindings) can still run.
    pub(crate) fn auto_bypass_kind(
        &self,
        dns: &DnsAndLeakConfig,
        snapshot: &CompiledRuleSnapshot,
        pid: u32,
        name: &str,
        path: &str,
        dst_port: u16,
    ) -> Option<AutoBypassKind> {
        let name_hit = dns.check_auto_bypass(name, path, dst_port);
        if name_hit == Some(AutoBypassReason::DnsCacheLoop) {
            return Some(AutoBypassKind::DnsCacheLoop);
        }
        if dns.auto_exempt_proxy_cores && self.cores.contains(self, snapshot, pid, path) {
            return Some(AutoBypassKind::LocalUpstreamPid);
        }
        if name_hit == Some(AutoBypassReason::ProxyCore) {
            return Some(AutoBypassKind::StaticNameList);
        }
        None
    }

    /// Decide whether a loop-prevention match overrides `preview`.
    /// - `DnsCacheLoop`: always bypasses to `Direct`.
    /// - `LocalUpstreamPid`: never proxies (would loop), but allows physical
    ///   `DirectNic` and explicit non-proxy user rules targeting the process.
    /// - `StaticNameList`: allows `DirectNic` or any explicit user rule that
    ///   names a process (non-empty, non-`"*"`); otherwise bypasses to `Direct`.
    pub(crate) fn bypass_applies(
        kind: AutoBypassKind,
        snapshot: &CompiledRuleSnapshot,
        preview: &proxyfilter_core::MatchOutcome,
    ) -> bool {
        use proxyfilter_core::{RuleAction, RuleSource};
        let explicit_process = preview.rule_source == RuleSource::User
            && snapshot.rule_targets_process(&preview.rule_id);
        let is_direct_nic = matches!(preview.action, RuleAction::DirectNic(_));
        let is_proxy = matches!(
            preview.action,
            RuleAction::Proxy(_) | RuleAction::AdaptiveGroup { .. }
        );
        match kind {
            AutoBypassKind::DnsCacheLoop => true,
            AutoBypassKind::LocalUpstreamPid => is_proxy || (!is_direct_nic && !explicit_process),
            AutoBypassKind::StaticNameList => !is_direct_nic && !explicit_process,
        }
    }

    /// Call before relaying `caller` (pid, path) to the node address `hop`.
    /// Looks at who serves it, so that a core is known before it connects
    /// onwards. Returns `true` when `caller` is itself one of those processes.
    pub(crate) async fn before_local_dial(
        &self,
        snapshot: &CompiledRuleSnapshot,
        hop: std::net::SocketAddr,
        caller: (u32, &str),
    ) -> bool {
        self.cores.before_dial(self, snapshot, hop, caller).await
    }

    #[cfg(test)]
    pub(crate) fn set_local_cores_for_test(
        &self,
        snapshot: &CompiledRuleSnapshot,
        ports: &[u16],
        pids: &[u32],
    ) {
        self.cores.set_for_test(snapshot, ports, pids);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxyfilter_core::{ProxyNode, ProxyProtocol, RuleAction, RuleEngine};

    fn node(id: &str, host: &str, port: u16) -> ProxyNode {
        ProxyNode {
            ipsec_psk: None,
            id: id.into(),
            name: id.into(),
            protocol: ProxyProtocol::Socks5,
            host: host.into(),
            port,
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            supports_udp: false,
            bind_nic_id: None,
            dns: Vec::new(),
            tags: vec![],
            latency_ms: None,
            healthy: false,
        }
    }

    #[test]
    fn local_node_listener_owner_goes_direct_whatever_its_name() {
        let guard = LoopGuard::new();
        let rules = RuleEngine::new(
            vec![],
            vec![node("core", "127.0.0.1", 7890)],
            RuleAction::Direct,
        );
        let snap = rules.snapshot();
        guard.set_local_cores_for_test(&snap, &[7890], &[4242]);
        let dns = DnsAndLeakConfig::default();
        assert_eq!(
            guard.auto_bypass(&dns, &snap, 4242, "my-own-core", "/opt/x/my-own-core", 443),
            Some(AutoBypassReason::ProxyCore)
        );
        assert_eq!(guard.auto_bypass(&dns, &snap, 4243, "curl", "", 443), None);

        assert_eq!(guard.auto_bypass(&dns, &snap, 0, "", "", 443), None);
        let off = DnsAndLeakConfig {
            auto_exempt_proxy_cores: false,
            ..DnsAndLeakConfig::default()
        };
        assert_eq!(
            guard.auto_bypass(&off, &snap, 4242, "my-own-core", "", 443),
            None
        );
    }

    #[test]
    fn remote_nodes_never_trigger_a_socket_table_scan() {
        let guard = LoopGuard::new();
        let rules = RuleEngine::new(
            vec![],
            vec![
                node("far", "203.0.113.9", 7890),
                node("name", "proxy.example", 1080),
            ],
            RuleAction::Direct,
        );
        let snap = rules.snapshot();
        assert!(local_node_ports(&guard, &snap).is_empty());
        assert!(!guard.cores.contains(&guard, &snap, 4242, ""));
        assert!(guard.cores.state.lock().loaded_at.is_none());
    }

    #[test]
    fn loopback_names_and_addresses_count_as_local_nodes() {
        let guard = LoopGuard::new();
        let rules = RuleEngine::new(
            vec![],
            vec![
                node("a", "localhost", 7890),
                node("b", "[::1]", 1080),
                node("c", "127.0.0.1", 7890),
                node("d", "198.51.100.1", 8080),
            ],
            RuleAction::Direct,
        );
        assert_eq!(
            local_node_ports(&guard, &rules.snapshot()),
            vec![1080, 7890]
        );
    }

    #[test]
    fn explicit_process_and_direct_nic_rules_work_for_proxy_cores_without_loops() {
        use proxyfilter_core::{FlowQuery, RoutingRule, TransportProtocol};
        let make_rule =
            |id: &str, procs: Vec<&str>, domains: Vec<&str>, action: RuleAction| RoutingRule {
                id: id.into(),
                name: id.into(),
                enabled: true,
                priority: 100,
                processes: procs.into_iter().map(str::to_owned).collect(),
                domains: domains.into_iter().map(str::to_owned).collect(),
                cidrs: vec![],
                ports: vec![],
                protocol: TransportProtocol::Any,
                action,
                via_nic: None,
                nic_missing_policy: Default::default(),
                udp_action: None,
                udp_egress: None,
                match_any_host: false,
                group: None,
                tags: vec![],
                hit_count: 0,
            };
        let rules = RuleEngine::new(
            vec![
                make_rule(
                    "r-mihomo-nic",
                    vec!["mihomo.exe"],
                    vec![],
                    RuleAction::DirectNic("eth1".into()),
                ),
                make_rule(
                    "r-singbox-proxy",
                    vec!["sing-box"],
                    vec![],
                    RuleAction::Proxy("hk".into()),
                ),
                make_rule(
                    "r-xray-domain",
                    vec!["xray.exe"],
                    vec!["example.com"],
                    RuleAction::DirectNic("eth2".into()),
                ),
                make_rule(
                    "r-wildcard",
                    vec!["*"],
                    vec!["google.com"],
                    RuleAction::Proxy("hk".into()),
                ),
            ],
            vec![
                node("hk", "203.0.113.10", 443),
                node("local", "127.0.0.1", 7890),
            ],
            RuleAction::Proxy("hk".into()),
        );
        let snap = rules.snapshot();
        let guard = LoopGuard::new();
        guard.set_local_cores_for_test(&snap, &[7890], &[9001]);
        let dns = DnsAndLeakConfig::default();

        // Non-upstream mihomo / sing-box / xray with explicit process rules run normally.
        let mihomo_q = FlowQuery {
            process_name: "mihomo.exe",
            process_path: "",
            dst_domain: None,
            dst_ip: None,
            dst_port: 443,
            protocol: TransportProtocol::Tcp,
        };
        let kind = guard
            .auto_bypass_kind(&dns, &snap, 100, "mihomo.exe", "", 443)
            .unwrap();
        assert_eq!(kind, AutoBypassKind::StaticNameList);
        assert!(!LoopGuard::bypass_applies(
            kind,
            &snap,
            &snap.preview(&mihomo_q)
        ));

        let singbox_q = FlowQuery {
            process_name: "sing-box",
            ..mihomo_q
        };
        let kind = guard
            .auto_bypass_kind(&dns, &snap, 101, "sing-box", "", 443)
            .unwrap();
        assert!(!LoopGuard::bypass_applies(
            kind,
            &snap,
            &snap.preview(&singbox_q)
        ));
        assert!(snap.has_process_rule_for("xray.exe", ""));
        assert!(!snap.has_process_rule_for("v2rayN.exe", ""));

        // Broad wildcard rule still safely bypasses built-in proxy cores.
        let v2ray_q = FlowQuery {
            process_name: "v2rayN.exe",
            dst_domain: Some("google.com"),
            ..mihomo_q
        };
        let kind = guard
            .auto_bypass_kind(&dns, &snap, 102, "v2rayN.exe", "", 443)
            .unwrap();
        assert!(LoopGuard::bypass_applies(
            kind,
            &snap,
            &snap.preview(&v2ray_q)
        ));

        // Local upstream PID (9001) still blocks Proxy to prevent loops,
        // but allows physical DirectNic binding.
        let local_kind = guard
            .auto_bypass_kind(&dns, &snap, 9001, "sing-box", "", 443)
            .unwrap();
        assert_eq!(local_kind, AutoBypassKind::LocalUpstreamPid);
        assert!(LoopGuard::bypass_applies(
            local_kind,
            &snap,
            &snap.preview(&singbox_q)
        ));
        let local_nic_q = FlowQuery {
            process_name: "mihomo.exe",
            ..mihomo_q
        };
        assert!(!LoopGuard::bypass_applies(
            local_kind,
            &snap,
            &snap.preview(&local_nic_q)
        ));
    }

    #[tokio::test]
    async fn a_core_is_known_before_it_is_dialed_by_name_or_address() {
        if !cfg!(any(windows, target_os = "linux", target_os = "macos")) {
            return;
        }
        // A real listener of another process.
        let port = {
            let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            probe.local_addr().unwrap().port()
        };
        let guard = LoopGuard::new();
        // The node's host is a name, so nothing is known until it is dialed.
        let rules = RuleEngine::new(
            vec![],
            vec![node("core", "my-core.test", port)],
            RuleAction::Direct,
        );
        let snap = rules.snapshot();
        let hop = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        let _listener = std::net::TcpListener::bind(hop).unwrap();
        // Our own listener never counts, whatever dials it.
        assert!(
            !guard
                .before_local_dial(&snap, hop, (std::process::id(), ""))
                .await
        );
        assert!(guard.cores.state.lock().covers(hop));
        assert!(guard.cores.state.lock().loaded_at.is_some());
        // Addresses of other machines are never looked up.
        let far = "203.0.113.9:443".parse().unwrap();
        assert!(!guard.before_local_dial(&snap, far, (1234, "")).await);
        assert!(!guard.cores.state.lock().covers(far));
    }

    #[tokio::test]
    async fn before_dial_fast_path_skips_blocking_scan_for_vetted_caller() {
        let guard = LoopGuard::new();
        let rules = RuleEngine::new(
            vec![],
            vec![node("core", "127.0.0.1", 7890)],
            RuleAction::Direct,
        );
        let snap = rules.snapshot();
        let hop: SocketAddr = "127.0.0.1:7890".parse().unwrap();
        let me = std::process::id();
        let _ = guard.before_local_dial(&snap, hop, (me, "")).await;
        let first_loaded = guard.cores.state.lock().loaded_at.expect("initial scan");
        tokio::time::sleep(Duration::from_millis(5)).await;
        let _ = guard.before_local_dial(&snap, hop, (me, "")).await;
        assert_eq!(
            guard.cores.state.lock().loaded_at,
            Some(first_loaded),
            "vetted caller hitting a known local hop must reuse the cached scan"
        );
    }

    #[test]
    fn a_reused_process_id_is_not_taken_for_the_core() {
        let mut state = State::default();
        state.owners.insert(4242, "/opt/core/xray".into());
        assert!(state.serves(4242, "/opt/core/xray"));
        assert!(state.serves(4242, ""));
        assert!(!state.serves(4242, "/usr/bin/curl"));
        assert!(!state.serves(4243, "/opt/core/xray"));
    }

    #[test]
    fn unrelated_reloads_and_observations_preserve_cached_local_cores() {
        let guard = LoopGuard::new();
        let mut core = node("core", "127.0.0.1", 7890);
        let rules = RuleEngine::new(vec![], vec![core.clone()], RuleAction::Direct);
        let snap1 = rules.snapshot();
        guard.set_local_cores_for_test(&snap1, &[7890], &[4242]);
        let (gen1, loaded1) = {
            let state = guard.cores.state.lock();
            (state.generation, state.loaded_at)
        };

        // In-place observation update leaves both lineage_id and endpoints_epoch untouched.
        assert!(rules.update_node_observation("core", true, Some(12)));
        assert!(guard.cores.contains(&guard, &rules.snapshot(), 4242, ""));
        {
            let state = guard.cores.state.lock();
            assert_eq!(state.generation, gen1);
            assert_eq!(state.loaded_at, loaded1);
            assert_eq!(state.owners.get(&4242).map(String::as_str), Some(""));
        }

        // Reloading default action or latency without changing (id, host, port) keeps the cache.
        core.latency_ms = Some(25);
        core.healthy = true;
        rules.hot_reload(vec![], vec![core.clone()], RuleAction::Block);
        let snap2 = rules.snapshot();
        assert_eq!(snap2.lineage_id, snap1.lineage_id);
        assert_eq!(snap2.endpoints_epoch, snap1.endpoints_epoch);
        assert!(guard.cores.contains(&guard, &snap2, 4242, ""));
        {
            let state = guard.cores.state.lock();
            assert_eq!(state.generation, gen1);
            assert_eq!(state.loaded_at, loaded1);
            assert_eq!(state.owners.get(&4242).map(String::as_str), Some(""));
        }

        // Changing a node's port bumps endpoints_epoch and invalidates cached owners.
        core.port = 7891;
        rules.hot_reload(vec![], vec![core.clone()], RuleAction::Block);
        let snap3 = rules.snapshot();
        assert!(snap3.endpoints_epoch > snap2.endpoints_epoch);
        {
            let mut state = guard.cores.state.lock();
            LocalCores::sync_version(&mut state, &guard.cores.ready, &guard, &snap3);
            assert_eq!(state.generation, gen1.wrapping_add(1));
            assert!(state.owners.is_empty());
            assert!(state.vetted.is_empty());
            assert!(state.dialed.is_empty());
            assert!(state.loaded_at.is_none());
            assert_eq!(
                state.endpoints,
                vec![(Some("127.0.0.1".parse().unwrap()), 7891)]
            );
        }

        // Adding another local node also bumps endpoints_epoch and refreshes endpoints.
        guard.set_local_cores_for_test(&snap3, &[7891], &[4242]);
        let gen2 = guard.cores.state.lock().generation;
        rules.hot_reload(
            vec![],
            vec![core.clone(), node("core2", "localhost", 1080)],
            RuleAction::Block,
        );
        let snap4 = rules.snapshot();
        assert!(snap4.endpoints_epoch > snap3.endpoints_epoch);
        {
            let mut state = guard.cores.state.lock();
            LocalCores::sync_version(&mut state, &guard.cores.ready, &guard, &snap4);
            assert_eq!(state.generation, gen2.wrapping_add(1));
            assert!(state.owners.is_empty());
            assert_eq!(
                state.endpoints,
                vec![(None, 1080), (Some("127.0.0.1".parse().unwrap()), 7891)]
            );
        }

        // A separate RuleEngine with identical endpoints has a distinct lineage_id.
        guard.set_local_cores_for_test(&snap4, &[1080, 7891], &[4242]);
        let gen3 = guard.cores.state.lock().generation;
        let other = RuleEngine::new(
            vec![],
            vec![core, node("core2", "localhost", 1080)],
            RuleAction::Block,
        );
        let other_snap = other.snapshot();
        assert_ne!(other_snap.lineage_id, snap4.lineage_id);
        {
            let mut state = guard.cores.state.lock();
            LocalCores::sync_version(&mut state, &guard.cores.ready, &guard, &other_snap);
            assert_eq!(state.generation, gen3.wrapping_add(1));
            assert!(state.owners.is_empty());
            assert!(state.loaded_at.is_none());
        }
    }

    #[test]
    fn contains_waits_for_in_flight_initial_scan_via_condvar() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let guard = Arc::new(LoopGuard::new());
        let rules = RuleEngine::new(
            vec![],
            vec![node("core", "127.0.0.1", 7890)],
            RuleAction::Direct,
        );
        let snap = rules.snapshot();
        {
            let mut state = guard.cores.state.lock();
            LocalCores::sync_version(&mut state, &guard.cores.ready, &guard, &snap);
            state.in_flight = 1;
            assert!(state.loaded_at.is_none());
        }

        let finished = Arc::new(AtomicBool::new(false));
        let finished_bg = Arc::clone(&finished);
        let guard_bg = Arc::clone(&guard);
        let snap_bg = Arc::clone(&snap);
        let waiter = std::thread::spawn(move || {
            let matched = guard_bg
                .cores
                .contains(&guard_bg, &snap_bg, 4242, "/opt/core/mihomo");
            finished_bg.store(true, Ordering::SeqCst);
            matched
        });

        std::thread::sleep(Duration::from_millis(30));
        assert!(
            !finished.load(Ordering::SeqCst),
            "contains() must block on Condvar while initial scan is still running"
        );

        {
            let mut state = guard.cores.state.lock();
            let generation = state.generation;
            let mut owners = HashMap::new();
            owners.insert(4242, "/opt/core/mihomo".into());
            assert!(LocalCores::store(&mut state, generation, Some(owners)));
            state.in_flight = 0;
        }
        guard.cores.ready.notify_all();

        assert!(
            waiter.join().unwrap(),
            "first connection must see the freshly scanned proxy core owner"
        );
    }

    #[test]
    fn store_preserves_owners_on_scan_failure_and_clears_vetted_on_success() {
        let mut state = State {
            generation: 7,
            loaded_at: Some(Instant::now()),
            ..State::default()
        };
        state.owners.insert(4242, "/opt/core/xray".into());
        state.vetted.insert((100, "/usr/bin/curl".into()));

        // Failed socket table read must keep last valid owners and vetted entries.
        assert!(!LocalCores::store(&mut state, 7, None));
        assert_eq!(
            state.owners.get(&4242).map(String::as_str),
            Some("/opt/core/xray")
        );
        assert!(state.vetted.contains(&(100, "/usr/bin/curl".into())));

        // Successful refresh replaces owners and clears vetted cache.
        let mut fresh = HashMap::new();
        fresh.insert(5050, "/opt/core/sing-box".into());
        assert!(LocalCores::store(&mut state, 7, Some(fresh)));
        assert_eq!(
            state.owners.get(&5050).map(String::as_str),
            Some("/opt/core/sing-box")
        );
        assert!(!state.owners.contains_key(&4242));
        assert!(state.vetted.is_empty());
    }

    #[tokio::test]
    async fn before_dial_rechecks_pid_zero_changed_path_and_expired_cache() {
        let guard = LoopGuard::new();
        let rules = RuleEngine::new(
            vec![],
            vec![node("core", "127.0.0.1", 7890)],
            RuleAction::Direct,
        );
        let snap = rules.snapshot();
        let hop: SocketAddr = "127.0.0.1:7890".parse().unwrap();
        let me = std::process::id();

        let _ = guard
            .before_local_dial(&snap, hop, (me, "/opt/app/a"))
            .await;
        let t1 = guard.cores.state.lock().loaded_at.expect("initial scan");
        assert!(guard
            .cores
            .state
            .lock()
            .vetted
            .contains(&(me, normalize_path("/opt/app/a"))));

        // Different path under same PID (PID reuse) must not hit vetted fast path.
        tokio::time::sleep(Duration::from_millis(5)).await;
        let _ = guard
            .before_local_dial(&snap, hop, (me, "/opt/app/b"))
            .await;
        let t2 = guard
            .cores
            .state
            .lock()
            .loaded_at
            .expect("path-change scan");
        assert!(t2 > t1, "changed executable path must trigger a fresh scan");

        // Unknown caller (`pid == 0`) must trigger a synchronous scan.
        tokio::time::sleep(Duration::from_millis(5)).await;
        let _ = guard.before_local_dial(&snap, hop, (0, "")).await;
        let t3 = guard.cores.state.lock().loaded_at.expect("pid-zero scan");
        assert!(t3 > t2, "pid == 0 must not bypass before_dial scan");

        // Expired cache (`>= BEFORE_DIAL`) must rescan synchronously even for vetted caller.
        let _ = guard
            .before_local_dial(&snap, hop, (me, "/opt/app/b"))
            .await;
        if let Some(expired) = Instant::now().checked_sub(BEFORE_DIAL + Duration::from_millis(50)) {
            guard.cores.state.lock().loaded_at = Some(expired);
            let _ = guard
                .before_local_dial(&snap, hop, (me, "/opt/app/b"))
                .await;
            let t4 = guard.cores.state.lock().loaded_at.expect("expired rescan");
            assert!(
                t4 > expired,
                "expired cache must rescan synchronously under gate"
            );
        }
    }
}
