use super::{LoopGuard, OutboundFiveTuple};
use proxyfilter_core::LoopDetectionConfig;
use std::hash::BuildHasher;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

#[derive(Eq, PartialEq, Hash)]
enum Host {
    Local,
    Ip(IpAddr),
    Domain(String),
}

impl Host {
    fn from_ip(ip: IpAddr) -> Self {
        let ip = ip.to_canonical();
        if ip.is_loopback() || ip.is_unspecified() {
            Self::Local
        } else {
            Self::Ip(ip)
        }
    }

    fn parse(host: &str) -> Self {
        let host = host.trim().trim_end_matches('.');
        let host = host
            .strip_prefix('[')
            .and_then(|h| h.strip_suffix(']'))
            .unwrap_or(host);
        if let Ok(ip) = host.parse::<IpAddr>() {
            return Self::from_ip(ip);
        }
        let name = host.to_ascii_lowercase();
        if name == "localhost" || name.ends_with(".localhost") {
            Self::Local
        } else {
            Self::Domain(name)
        }
    }
}

impl OutboundFiveTuple {
    fn canonical(mut self) -> Self {
        for addr in [&mut self.local, &mut self.remote] {
            if let IpAddr::V4(ip) = addr.ip().to_canonical() {
                *addr = SocketAddr::new(IpAddr::V4(ip), addr.port());
            }
        }
        self
    }
}

const SOCKET_TTL: Duration = Duration::from_secs(120);

impl LoopGuard {
    pub(crate) fn register_listener(&self, addr: SocketAddr) {
        self.listeners.write().insert(addr);
    }
    pub(crate) fn unregister_listener(&self, addr: SocketAddr) {
        self.listeners.write().remove(&addr);
    }

    fn matches_listener(&self, listener: SocketAddr, target: &Host, port: u16) -> bool {
        if listener.port() != port {
            return false;
        }
        let listener_ip = listener.ip().to_canonical();
        if Host::from_ip(listener_ip) == *target {
            return true;
        }
        listener_ip.is_unspecified() && self.is_this_host(target)
    }

    pub(crate) fn targets_listener(&self, host: &str, port: u16) -> bool {
        let listeners = self.listeners.read();
        if !listeners.iter().any(|addr| addr.port() == port) {
            return false;
        }
        let target = Host::parse(host);
        listeners
            .iter()
            .any(|addr| self.matches_listener(*addr, &target, port))
    }

    /// Retain a bounded, short-lived observation of a concrete outbound tuple.
    pub fn register_outbound_socket(&self, tuple: OutboundFiveTuple) {
        self.outbound
            .lock()
            .over_limit(tuple.canonical(), Instant::now(), SOCKET_TTL, usize::MAX);
    }

    /// Check a recent outbound tuple in the original direction. Never authorizes
    /// bypassing routing rules. The process may have closed the socket since.
    #[cfg(test)]
    pub(super) fn is_outbound_socket(&self, tuple: OutboundFiveTuple) -> bool {
        self.outbound
            .lock()
            .contains(tuple.canonical(), Instant::now(), SOCKET_TTL)
    }

    fn reject_endpoint(&self, reason: &'static str) -> Option<&'static str> {
        self.self_loops.fetch_add(1, Ordering::Relaxed);
        Some(reason)
    }

    /// Compare a candidate dial with the actual local listener. Check *each*
    /// resolved dial address too, since domain aliases cannot be inferred here.
    pub fn check_listener_loop(
        &self,
        host: &str,
        port: u16,
        listener: SocketAddr,
    ) -> Option<&'static str> {
        if (port == listener.port() && Host::parse(host) == Host::from_ip(listener.ip()))
            || self.targets_listener(host, port)
        {
            return self.reject_endpoint("self-listen-port-loop");
        }
        None
    }

    /// Prevent asking a selected proxy to dial itself, including local aliases
    /// and IPv4-mapped IPv6 addresses. Never resolve a proxied target locally.
    pub fn check_upstream_loop(
        &self,
        host: &str,
        port: u16,
        upstream_host: &str,
        upstream_port: u16,
    ) -> Option<&'static str> {
        if port == upstream_port && Host::parse(host) == Host::parse(upstream_host) {
            return self.reject_endpoint("upstream-socket-loop");
        }
        None
    }

    /// Inspect a TCP destination once per connection. The optional burst
    /// detector is independent of the always-on self-listener check.
    pub fn check_connection_loop(
        &self,
        target_host: &str,
        target_port: u16,
        listen_addr: &str,
        cfg: &LoopDetectionConfig,
    ) -> Option<&'static str> {
        if self.targets_listener(target_host, target_port) {
            return self.reject_endpoint("self-listen-port-loop");
        }
        if let Some((host, port)) = listen_addr.rsplit_once(':') {
            if port.parse::<u16>() == Ok(target_port)
                && Host::parse(host) == Host::parse(target_host)
            {
                return self.reject_endpoint("self-listen-port-loop");
            }
        }
        let host = Host::parse(target_host);
        if cfg.infinite_connection_loop_detection && self.is_this_host(&host) {
            return self.count_burst(host, target_port, cfg);
        }
        None
    }

    /// Count one resolved dial address of a name-only target. Names that
    /// resolve to this host can loop just like a literal local address.
    pub fn check_resolved_burst(
        &self,
        ip: IpAddr,
        port: u16,
        cfg: &LoopDetectionConfig,
    ) -> Option<&'static str> {
        let host = Host::from_ip(ip);
        if cfg.infinite_connection_loop_detection && self.is_this_host(&host) {
            return self.count_burst(host, port, cfg);
        }
        None
    }

    /// A loop must come back to this machine. Remote destinations are never
    /// counted, so many parallel connections to one site are not refused.
    fn is_this_host(&self, host: &Host) -> bool {
        match host {
            Host::Local => true,
            Host::Ip(ip) => self.this_host.contains(*ip),
            Host::Domain(_) => false,
        }
    }

    fn count_burst(
        &self,
        host: Host,
        port: u16,
        cfg: &LoopDetectionConfig,
    ) -> Option<&'static str> {
        let key = self.hashes.hash_one((host, port));
        if Self::repeated(&self.connections, key, cfg) {
            self.connection_bursts.fetch_add(1, Ordering::Relaxed);
            return Some("connection-burst-loop");
        }
        None
    }

    #[cfg(test)]
    pub(super) fn set_this_host_for_test(&self, ips: &[IpAddr]) {
        self.this_host.set_for_test(ips);
    }
}
