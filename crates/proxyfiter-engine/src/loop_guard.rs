use dashmap::DashMap;
use proxyfiter_core::{
    AdvancedProtectionConfig, DnsAndLeakConfig, DnsResolutionMode, FakeIpPool,
    LoopDetectionConfig, TransportProtocol, is_allowed_dns_qtype_over_proxy,
};
use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OutboundFiveTuple {
    pub proto: TransportProtocol,
    pub local: SocketAddr,
    pub remote: SocketAddr,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoopCheckDecision {
    AllowNormalEvaluation,
    BypassSelfOrProxyCore { reason: &'static str },
    BypassLanMulticast,
    PassThroughUpstreamFakeIp,
    UseBootstrapDnsDirect,
}

/// Real-time anti-loop & anti-leak guard shared across MixedInbound and future WinDivert/TUN/WFP engines.
/// Directly solves both self-listen-port infinite loops and Proxifier + Xray/Clash infinite DNS loops.
pub struct LoopGuard {
    self_pid: u32,
    outbound_sockets: DashMap<OutboundFiveTuple, Instant>,
    conn_burst_tracker: DashMap<(String, u16), VecDeque<Instant>>,
    prevented_loops: AtomicU64,
}

impl Default for LoopGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl LoopGuard {
    pub fn new() -> Self {
        Self {
            self_pid: std::process::id(),
            outbound_sockets: DashMap::new(),
            conn_burst_tracker: DashMap::new(),
            prevented_loops: AtomicU64::new(0),
        }
    }

    pub fn self_pid(&self) -> u32 {
        self.self_pid
    }

    pub fn register_outbound_socket(&self, tuple: OutboundFiveTuple) {
        self.outbound_sockets.insert(tuple, Instant::now());
        if self.outbound_sockets.len() > 8192 {
            let cutoff = Instant::now() - Duration::from_secs(120);
            self.outbound_sockets.retain(|_, ts| *ts > cutoff);
        }
    }

    /// Detects infinite connection loops:
    /// 1) Connecting back into our own `listen_addr` (`127.0.0.1` / `localhost` / `::1`)
    /// 2) Burst connection storms to the same `(host, port)` inside `burst_window_secs`
    pub fn check_connection_loop(
        &self,
        target_host: &str,
        target_port: u16,
        listen_addr: &str,
        cfg: &LoopDetectionConfig,
    ) -> Option<&'static str> {
        if !cfg.infinite_connection_loop_detection {
            return None;
        }

        if let Ok(listen_sock) = listen_addr.parse::<SocketAddr>() {
            let is_local_host = target_host == "127.0.0.1"
                || target_host.eq_ignore_ascii_case("localhost")
                || target_host == "::1";
            if target_port == listen_sock.port()
                && (is_local_host || target_host == listen_sock.ip().to_string())
            {
                self.prevented_loops.fetch_add(1, Ordering::Relaxed);
                return Some("self-listen-port-loop");
            }
        }

        let now = Instant::now();
        let window = Duration::from_secs(cfg.burst_window_secs.max(1));
        let key = (target_host.to_ascii_lowercase(), target_port);
        let over_limit = {
            let mut entry = self.conn_burst_tracker.entry(key).or_default();
            while let Some(&front) = entry.front() {
                if now.duration_since(front) > window {
                    entry.pop_front();
                } else {
                    break;
                }
            }
            entry.push_back(now);
            entry.len() > cfg.burst_max_conns_per_target as usize
        };
        if over_limit {
            self.prevented_loops.fetch_add(1, Ordering::Relaxed);
            return Some("connection-burst-loop");
        }
        if self.conn_burst_tracker.len() > 4096 {
            self.conn_burst_tracker.retain(|_, q| !q.is_empty());
        }
        None
    }

    pub fn check_dns_qtype(&self, qtype: u16, protection: &AdvancedProtectionConfig) -> bool {
        let allowed = is_allowed_dns_qtype_over_proxy(
            qtype,
            protection.block_non_a_aaaa_dns_over_proxy,
        );
        if !allowed {
            self.prevented_loops.fetch_add(1, Ordering::Relaxed);
        }
        allowed
    }

    pub fn inspect_flow(
        &self,
        pid: u32,
        process_name: &str,
        dst_ip: Option<IpAddr>,
        dst_port: u16,
        proto: TransportProtocol,
        cfg: &DnsAndLeakConfig,
    ) -> LoopCheckDecision {
        // 1. Never intercept our own process (prevents immediate proxy loopback)
        if pid == self.self_pid {
            self.prevented_loops.fetch_add(1, Ordering::Relaxed);
            return LoopCheckDecision::BypassSelfOrProxyCore {
                reason: "self-pid-exempt",
            };
        }

        let proc_lower = process_name.to_ascii_lowercase();

        // 2. Auto-exempt upstream proxy cores (xray.exe, mihomo.exe, sing-box.exe, etc.)
        if cfg.auto_exempt_proxy_cores
            && cfg
                .exempt_process_names
                .iter()
                .any(|p| p.eq_ignore_ascii_case(&proc_lower))
        {
            self.prevented_loops.fetch_add(1, Ordering::Relaxed);
            return LoopCheckDecision::BypassSelfOrProxyCore {
                reason: "upstream-proxy-core-exempt",
            };
        }

        // 3. Windows DNS Client service (svchost.exe) UDP:53 guard when coexisting with upstream cores
        if cfg.prevent_dnscache_loop
            && dst_port == 53
            && proc_lower == "svchost.exe"
            && cfg.dns_mode == DnsResolutionMode::CoexistWithUpstreamCore
        {
            self.prevented_loops.fetch_add(1, Ordering::Relaxed);
            return LoopCheckDecision::UseBootstrapDnsDirect;
        }

        if let Some(ip) = dst_ip {
            // 4. Multicast / Broadcast / Link-local noise skip (mDNS 5353, SSDP 1900, 224.0.0.0/4)
            if cfg.bypass_lan_multicast && FakeIpPool::is_multicast_or_link_local(ip) {
                return LoopCheckDecision::BypassLanMulticast;
            }

            // 5. Upstream FakeIP (198.18.0.0/15) pass-through in Coexist mode
            if cfg.dns_mode == DnsResolutionMode::CoexistWithUpstreamCore
                && FakeIpPool::is_fake_ip(ip)
            {
                return LoopCheckDecision::PassThroughUpstreamFakeIp;
            }
        }

        let _ = proto;
        LoopCheckDecision::AllowNormalEvaluation
    }

    pub fn prevented_loops(&self) -> u64 {
        self.prevented_loops.load(Ordering::Relaxed)
    }

    /// Generate a WinDivert filter prefix that excludes self-loopback traffic at kernel level
    pub fn windivert_safe_filter(listen_port: u16) -> String {
        format!(
            "(outbound and not loopback) and (tcp.DstPort != {listen_port} and udp.DstPort != {listen_port})"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_xray_dns_loop_prevented() {
        let guard = LoopGuard::new();
        let cfg = DnsAndLeakConfig::default();

        let dec_xray = guard.inspect_flow(
            4412,
            "xray.exe",
            Some("8.8.8.8".parse().unwrap()),
            53,
            TransportProtocol::Udp,
            &cfg,
        );
        assert!(matches!(
            dec_xray,
            LoopCheckDecision::BypassSelfOrProxyCore { .. }
        ));

        let dec_fake = guard.inspect_flow(
            9910,
            "chrome.exe",
            Some("198.18.0.12".parse().unwrap()),
            443,
            TransportProtocol::Tcp,
            &cfg,
        );
        assert_eq!(dec_fake, LoopCheckDecision::PassThroughUpstreamFakeIp);
    }

    #[test]
    fn test_self_listen_port_and_burst_loop_detection() {
        let guard = LoopGuard::new();
        let cfg = LoopDetectionConfig {
            infinite_connection_loop_detection: true,
            infinite_dns_loop_detection: true,
            burst_window_secs: 5,
            burst_max_conns_per_target: 3,
            auto_exempt_core_instead_of_disable: true,
        };

        assert_eq!(
            guard.check_connection_loop("127.0.0.1", 17890, "127.0.0.1:17890", &cfg),
            Some("self-listen-port-loop")
        );

        assert_eq!(
            guard.check_connection_loop("example.com", 443, "127.0.0.1:17890", &cfg),
            None
        );
        assert_eq!(
            guard.check_connection_loop("example.com", 443, "127.0.0.1:17890", &cfg),
            None
        );
        assert_eq!(
            guard.check_connection_loop("example.com", 443, "127.0.0.1:17890", &cfg),
            None
        );
        assert_eq!(
            guard.check_connection_loop("example.com", 443, "127.0.0.1:17890", &cfg),
            Some("connection-burst-loop")
        );
        assert!(guard.prevented_loops() >= 2);
    }
}
