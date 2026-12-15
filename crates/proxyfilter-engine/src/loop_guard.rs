//! Bounded loop checks for explicit Mixed requests. This module does not install
//! interception hooks, resolve hostnames or grant process-based routing exceptions.

mod endpoints;
mod question;
mod window;

use parking_lot::Mutex;
use proxyfilter_core::{
    is_allowed_dns_qtype_over_proxy, AdvancedProtectionConfig, DnsAndLeakConfig, DnsResolutionMode,
    FakeIpPool, LoopDetectionConfig, TransportProtocol,
};
use question::Question;
use std::hash::{BuildHasher, RandomState};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use window::Window;

/// Directional tuple for sockets opened by the engine. Register concrete
/// endpoints only, after obtaining the OS-assigned local port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OutboundFiveTuple {
    pub proto: TransportProtocol,
    pub local: SocketAddr,
    pub remote: SocketAddr,
}

/// Advisory classification for future interception backends. No variant is a
/// reason to skip Mixed routing rules or silently use a direct connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoopCheckDecision {
    AllowNormalEvaluation,
    BypassSelfOrProxyCore {
        reason: &'static str,
    },
    BypassLanMulticast,
    PassThroughUpstreamFakeIp,
    /// Retained for callers of older classifiers. No automatic bootstrap fallback.
    UseBootstrapDnsDirect,
}

/// Process-local rejection counts. Type filtering and malformed messages are
/// reported separately because they are not evidence of a loop.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct LoopDiagnostics {
    pub self_loops: u64,
    pub connection_bursts: u64,
    pub dns_loops: u64,
    pub dns_type_blocks: u64,
    pub malformed_dns: u64,
}

/// Independent, bounded TCP destination and DNS question windows shared by the
/// Mixed listener. Only keyed hashes are retained for names and questions.
pub struct LoopGuard {
    self_pid: u32,
    hashes: RandomState,
    connections: Mutex<Window<u64>>,
    questions: Mutex<Window<u64>>,
    outbound: Mutex<Window<OutboundFiveTuple>>,
    self_loops: AtomicU64,
    connection_bursts: AtomicU64,
    dns_loops: AtomicU64,
    dns_type_blocks: AtomicU64,
    malformed_dns: AtomicU64,
}

impl Default for LoopGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl LoopGuard {
    /// Start with empty windows and a new in-memory hash seed.
    pub fn new() -> Self {
        Self {
            self_pid: std::process::id(),
            hashes: RandomState::new(),
            connections: Mutex::new(Window::new()),
            questions: Mutex::new(Window::new()),
            outbound: Mutex::new(Window::new()),
            self_loops: AtomicU64::default(),
            connection_bursts: AtomicU64::default(),
            dns_loops: AtomicU64::default(),
            dns_type_blocks: AtomicU64::default(),
            malformed_dns: AtomicU64::default(),
        }
    }

    /// PID of this instance, never a process name supplied by a client.
    pub fn self_pid(&self) -> u32 {
        self.self_pid
    }

    fn repeated(window: &Mutex<Window<u64>>, key: u64, cfg: &LoopDetectionConfig) -> bool {
        window.lock().over_limit(
            key,
            Instant::now(),
            Duration::from_secs(cfg.burst_window_secs.max(1)),
            cfg.burst_max_conns_per_target as usize,
        )
    }

    /// Inspect one client port-53 message, without the TCP length prefix.
    /// Call before forwarding every datagram or complete TCP frame. A reason
    /// rejects the message. No replay over another transport or route is implied.
    pub fn check_dns_query(
        &self,
        packet: &[u8],
        proxied: bool,
        protection: &AdvancedProtectionConfig,
    ) -> Option<&'static str> {
        let cfg = &protection.loop_detection;
        let filter_type = proxied && protection.block_non_a_aaaa_dns_over_proxy;
        if !cfg.infinite_dns_loop_detection && !filter_type {
            return None;
        }
        let Some(question) = Question::parse(packet) else {
            self.malformed_dns.fetch_add(1, Ordering::Relaxed);
            return Some("invalid-dns-question");
        };
        if proxied && !self.check_dns_qtype(question.qtype, protection) {
            return Some("dns-type-blocked");
        }
        // A recursing resolver may replace the ID, change case, switch from
        // UDP to TCP or use a different resolver. Track the question itself.
        if cfg.infinite_dns_loop_detection
            && Self::repeated(&self.questions, self.hashes.hash_one(question), cfg)
        {
            self.dns_loops.fetch_add(1, Ordering::Relaxed);
            return Some("dns-question-loop");
        }
        None
    }

    /// Apply the optional query-type allowlist to proxied DNS only.
    pub fn check_dns_qtype(&self, qtype: u16, protection: &AdvancedProtectionConfig) -> bool {
        let allowed =
            is_allowed_dns_qtype_over_proxy(qtype, protection.block_non_a_aaaa_dns_over_proxy);
        if !allowed {
            self.dns_type_blocks.fetch_add(1, Ordering::Relaxed);
        }
        allowed
    }

    /// Classify metadata from a trusted capture backend. A process basename
    /// (including xray, mihomo and svchost) cannot establish a socket's owner.
    pub fn inspect_flow(
        &self,
        pid: u32,
        _process_name: &str,
        dst_ip: Option<IpAddr>,
        _dst_port: u16,
        _proto: TransportProtocol,
        cfg: &DnsAndLeakConfig,
    ) -> LoopCheckDecision {
        if pid == self.self_pid {
            return LoopCheckDecision::BypassSelfOrProxyCore {
                reason: "self-pid-exempt",
            };
        }
        if let Some(ip) = dst_ip {
            if cfg.bypass_lan_multicast && FakeIpPool::is_multicast_or_link_local(ip) {
                return LoopCheckDecision::BypassLanMulticast;
            }
            if cfg.dns_mode == DnsResolutionMode::CoexistWithUpstreamCore
                && FakeIpPool::is_fake_ip(ip)
            {
                return LoopCheckDecision::PassThroughUpstreamFakeIp;
            }
        }
        LoopCheckDecision::AllowNormalEvaluation
    }

    /// Snapshot of rejection counts without names, packets or address history.
    pub fn diagnostics(&self) -> LoopDiagnostics {
        LoopDiagnostics {
            self_loops: self.self_loops.load(Ordering::Relaxed),
            connection_bursts: self.connection_bursts.load(Ordering::Relaxed),
            dns_loops: self.dns_loops.load(Ordering::Relaxed),
            dns_type_blocks: self.dns_type_blocks.load(Ordering::Relaxed),
            malformed_dns: self.malformed_dns.load(Ordering::Relaxed),
        }
    }

    /// Number of suspected loop attempts rejected by this guard.
    pub fn prevented_loops(&self) -> u64 {
        let stats = self.diagnostics();
        stats
            .self_loops
            .saturating_add(stats.connection_bursts)
            .saturating_add(stats.dns_loops)
    }

    /// Legacy sample filter text for the reserved driver backend. No install.
    pub fn windivert_safe_filter(listen_port: u16) -> String {
        format!(
            "(outbound and not loopback) and (tcp.DstPort != {listen_port} and udp.DstPort != {listen_port})"
        )
    }
}

#[cfg(test)]
mod tests;
