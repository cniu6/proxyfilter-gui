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
    /// Ports of nodes whose host is this machine.
    ports: Vec<u16>,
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
            state.ports = local_node_ports(guard, snapshot);
            state.pids.clear();
            state.loaded_at = None;
            state.refreshing = false;
        }
        if state.ports.is_empty() {
            return false;
        }
        let stale = state.loaded_at.is_none_or(|at| at.elapsed() >= REFRESH);
        if stale && !state.refreshing {
            let ports = state.ports.clone();
            let generation = state.generation;
            if state.loaded_at.is_none() {
                // First look after a change: answer from fresh data.
                drop(state);
                let pids = listener_owners(&ports);
                let mut state = self.state.lock();
                let hit = pids.contains(&pid);
                if state.generation == generation {
                    state.pids = pids;
                    state.loaded_at = Some(Instant::now());
                }
                return hit;
            }
            state.refreshing = true;
            let shared = Arc::clone(&self.state);
            std::thread::spawn(move || {
                let pids = listener_owners(&ports);
                let mut state = shared.lock();
                if state.generation == generation {
                    state.pids = pids;
                    state.loaded_at = Some(Instant::now());
                    state.refreshing = false;
                }
            });
        }
        state.pids.contains(&pid)
    }

    #[cfg(test)]
    pub fn set_for_test(&self, snapshot: &CompiledRuleSnapshot, ports: &[u16], pids: &[u32]) {
        let mut state = self.state.lock();
        state.version = Some((std::ptr::from_ref(snapshot) as usize, snapshot.version));
        state.generation = state.generation.wrapping_add(1);
        state.ports = ports.to_vec();
        state.pids = pids.iter().copied().collect();
        state.loaded_at = Some(Instant::now());
        state.refreshing = false;
    }
}

fn local_node_ports(guard: &LoopGuard, snapshot: &CompiledRuleSnapshot) -> Vec<u16> {
    let mut ports: Vec<u16> = snapshot
        .proxies()
        .into_iter()
        .filter(|node| {
            let host = node.host.trim().trim_matches(['[', ']']);
            match host.parse::<IpAddr>() {
                Ok(ip) => guard.this_host.contains(ip),
                Err(_) => {
                    let name = host.trim_end_matches('.').to_ascii_lowercase();
                    name == "localhost" || name.ends_with(".localhost")
                }
            }
        })
        .map(|node| node.port)
        .collect();
    ports.sort_unstable();
    ports.dedup();
    ports
}

/// Owners of TCP listeners on `ports`. Unknown owners and our own process are
/// left out; the latter is our Mixed port, never a separate core.
fn listener_owners(ports: &[u16]) -> HashSet<u32> {
    crate::connections::list_tcp_listener_owners(ports, std::process::id())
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
        dns.check_auto_bypass(name, path, dst_port).or_else(|| {
            (dns.auto_exempt_proxy_cores && self.cores.contains(self, snapshot, pid))
                .then_some(AutoBypassReason::ProxyCore)
        })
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
}
