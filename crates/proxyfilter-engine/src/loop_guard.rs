//! Bounded loop checks for explicit Mixed requests. This module does not install
//! interception hooks, resolve hostnames or grant process-based routing exceptions.

pub(crate) mod capture;
mod chain;
mod cores;
mod dns_frames;
mod endpoints;
mod question;
mod servers;
mod this_host;
mod window;

use parking_lot::Mutex;
use proxyfilter_core::{
    is_allowed_dns_qtype_over_proxy, AdvancedProtectionConfig, LoopDetectionConfig,
    TransportProtocol,
};
use question::Question;
use std::hash::{BuildHasher, RandomState};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use window::Window;

pub(crate) use cores::AutoBypassKind;
pub(crate) use dns_frames::DnsFrames;

/// Directional tuple for sockets opened by the engine. Register concrete
/// endpoints only, after obtaining the OS-assigned local port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OutboundFiveTuple {
    pub proto: TransportProtocol,
    pub local: SocketAddr,
    pub remote: SocketAddr,
}

/// Process-local rejection counts. Type filtering and malformed messages are
/// reported separately because they are not evidence of a loop.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LoopDiagnostics {
    pub self_loops: u64,
    pub connection_bursts: u64,
    pub dns_loops: u64,
    pub dns_type_blocks: u64,
    pub malformed_dns: u64,
    /// New flows refused because an engine reached its concurrency limit.
    pub flow_limit_hits: u64,
}

/// Independent, bounded TCP destination and DNS question windows shared by the
/// Mixed listener. Only keyed hashes are retained for names and questions.
pub struct LoopGuard {
    hashes: RandomState,
    capture: parking_lot::RwLock<capture::Current>,
    servers: parking_lot::RwLock<servers::Servers>,
    listeners: parking_lot::RwLock<std::collections::HashSet<SocketAddr>>,
    connections: Mutex<Window<u64>>,
    questions: Mutex<Window<u64>>,
    outbound: Mutex<Window<OutboundFiveTuple>>,
    this_host: this_host::ThisHost,
    cores: cores::LocalCores,
    self_loops: AtomicU64,
    connection_bursts: AtomicU64,
    dns_loops: AtomicU64,
    dns_type_blocks: AtomicU64,
    malformed_dns: AtomicU64,
    flow_limit_hits: AtomicU64,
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
            hashes: RandomState::new(),
            capture: Default::default(),
            servers: Default::default(),
            listeners: Default::default(),
            connections: Mutex::new(Window::new()),
            questions: Mutex::new(Window::new()),
            outbound: Mutex::new(Window::new()),
            this_host: Default::default(),
            cores: Default::default(),
            self_loops: AtomicU64::default(),
            connection_bursts: AtomicU64::default(),
            dns_loops: AtomicU64::default(),
            dns_type_blocks: AtomicU64::default(),
            malformed_dns: AtomicU64::default(),
            flow_limit_hits: AtomicU64::default(),
        }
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

    /// Snapshot of rejection counts without names, packets or address history.
    pub fn diagnostics(&self) -> LoopDiagnostics {
        LoopDiagnostics {
            self_loops: self.self_loops.load(Ordering::Relaxed),
            connection_bursts: self.connection_bursts.load(Ordering::Relaxed),
            dns_loops: self.dns_loops.load(Ordering::Relaxed),
            dns_type_blocks: self.dns_type_blocks.load(Ordering::Relaxed),
            malformed_dns: self.malformed_dns.load(Ordering::Relaxed),
            flow_limit_hits: self.flow_limit_hits.load(Ordering::Relaxed),
        }
    }

    /// Store counters mirrored from a separate host process over the local UI bridge.
    pub fn mirror(&self, seen: LoopDiagnostics) {
        self.self_loops.store(seen.self_loops, Ordering::Relaxed);
        self.connection_bursts
            .store(seen.connection_bursts, Ordering::Relaxed);
        self.dns_loops.store(seen.dns_loops, Ordering::Relaxed);
        self.dns_type_blocks
            .store(seen.dns_type_blocks, Ordering::Relaxed);
        self.malformed_dns
            .store(seen.malformed_dns, Ordering::Relaxed);
        self.flow_limit_hits
            .store(seen.flow_limit_hits, Ordering::Relaxed);
    }

    pub(crate) fn count_flow_limit_hit(&self) {
        self.flow_limit_hits.fetch_add(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests;
