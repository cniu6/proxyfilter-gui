//! Proxy cores that serve a configured node on this machine.
//!
//! A node at `127.0.0.1:7890` is served by some local program (Clash, Xray,
//! sing-box …). Its own outbound connections must go direct, or a capturing
//! engine hands them back to that same node forever. The built-in name list
//! cannot know every core, so the listener's owner is found from the kernel
//! socket table instead and matched by process id.

use super::LoopGuard;
use parking_lot::Mutex;
use proxyfilter_core::{AutoBypassReason, CompiledRuleSnapshot, DnsAndLeakConfig};
use std::collections::HashSet;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Cores may restart with a new process id; look again at most this often.
const REFRESH: Duration = Duration::from_secs(15);

#[derive(Default)]
struct State {
    /// Snapshot (address, version) the endpoints were taken from. Engines
    /// built from scratch restart at version 1, so the address is kept too.
    version: Option<(usize, u64)>,
    /// Monotonic generation bumped on every version change to discard stale scans.
    generation: u64,
    /// Endpoints `(ip, port)` of nodes whose host is this machine.
    /// `ip == None` represents `localhost` / `*.localhost` (matches loopback).
    endpoints: Vec<(Option<IpAddr>, u16)>,
    /// Owners of those listeners at the last refresh.
    pids: HashSet<u32>,
    loaded_at: Option<Instant>,
    refreshing: bool,
}

/// Process ids of local proxy cores, refreshed off the packet path.
#[derive(Default, Clone)]
pub(super) struct LocalCores {
    state: Arc<Mutex<State>>,
}

impl LocalCores {
    fn contains(&self, guard: &LoopGuard, snapshot: &CompiledRuleSnapshot, pid: u32) -> bool {
        if pid == 0 {
            return false;
        }
        let key = (std::ptr::from_ref(snapshot) as usize, snapshot.version);
        let mut state = self.state.lock();
        if state.version != Some(key) {
            state.version = Some(key);
            state.generation = state.generation.wrapping_add(1);
            state.endpoints = local_node_endpoints(guard, snapshot);
            state.pids.clear();
            state.loaded_at = None;
            state.refreshing = false;
        }
        if state.endpoints.is_empty() {
            return false;
        }
        let stale = state.loaded_at.is_none_or(|at| at.elapsed() >= REFRESH);
        if stale && !state.refreshing {
            let endpoints = state.endpoints.clone();
            let generation = state.generation;
            state.refreshing = true;
            if state.loaded_at.is_none() {
                // First look after a change: answer from fresh data while
                // preventing concurrent callers from issuing duplicate scans.
                struct RefreshReset {
                    shared: Arc<Mutex<State>>,
                    generation: u64,
                    done: bool,
                }
                impl Drop for RefreshReset {
                    fn drop(&mut self) {
                        if !self.done {
                            let mut state = self.shared.lock();
                            if state.generation == self.generation {
                                state.refreshing = false;
                            }
                        }
                    }
                }
                let mut reset = RefreshReset {
                    shared: Arc::clone(&self.state),
                    generation,
                    done: false,
                };
                drop(state);
                let pids = listener_owners(&endpoints);
                let mut state = self.state.lock();
                let hit = pids.contains(&pid);
                if state.generation == generation {
                    state.pids = pids;
                    state.loaded_at = Some(Instant::now());
                    state.refreshing = false;
                }
                reset.done = true;
                return hit;
            }
            let shared = Arc::clone(&self.state);
            let spawn = std::thread::Builder::new().spawn(move || {
                struct RefreshGuard {
                    shared: Arc<Mutex<State>>,
                    generation: u64,
                    done: bool,
                }
                impl Drop for RefreshGuard {
                    fn drop(&mut self) {
                        if !self.done {
                            let mut state = self.shared.lock();
                            if state.generation == self.generation {
                                state.refreshing = false;
                            }
                        }
                    }
                }
                let mut guard = RefreshGuard {
                    shared: Arc::clone(&shared),
                    generation,
                    done: false,
                };
                let pids = listener_owners(&endpoints);
                let mut state = shared.lock();
                if state.generation == generation {
                    state.pids = pids;
                    state.loaded_at = Some(Instant::now());
                    state.refreshing = false;
                }
                guard.done = true;
            });
            if spawn.is_err() {
                state.refreshing = false;
            }
        }
        state.pids.contains(&pid)
    }

    #[cfg(test)]
    pub fn set_for_test(&self, snapshot: &CompiledRuleSnapshot, ports: &[u16], pids: &[u32]) {
        let mut state = self.state.lock();
        state.version = Some((std::ptr::from_ref(snapshot) as usize, snapshot.version));
        state.generation = state.generation.wrapping_add(1);
        state.endpoints = ports.iter().map(|&p| (None, p)).collect();
        state.pids = pids.iter().copied().collect();
        state.loaded_at = Some(Instant::now());
        state.refreshing = false;
    }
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

/// Owners of TCP listeners matching `endpoints`. Unknown owners and our own
/// process are left out; the latter is our Mixed port, never a separate core.
fn listener_owners(endpoints: &[(Option<IpAddr>, u16)]) -> HashSet<u32> {
    crate::connections::list_tcp_listener_owners(endpoints, std::process::id())
}

/// How a flow matched loop-prevention auto-bypass rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AutoBypassKind {
    /// Windows Dnscache (`svchost.exe` -> port 53): always direct.
    DnsCacheLoop,
    /// Process PID currently owns a configured local upstream listener: never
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
        if dns.auto_exempt_proxy_cores && self.cores.contains(self, snapshot, pid) {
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
        assert!(!guard.cores.contains(&guard, &snap, 4242));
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
}
