//! Last successful server addresses. No lookup is triggered by a cache read.
use super::LoopGuard;
use proxyfilter_core::{ProxyNode, ProxyProtocol};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub(super) type Servers = HashMap<String, Server>;

pub(super) struct Server {
    host: String,
    protocol: ProxyProtocol,
    port: u16,
    nic: Option<String>,
    ipv4: Option<Ipv4Addr>,
    ipv6: Option<Ipv6Addr>,
}

impl Server {
    fn matches(&self, node: &ProxyNode) -> bool {
        self.host == node.host
            && self.port == node.port
            && self.protocol == node.protocol
            && self.nic == node.bind_nic_id
    }
}

impl LoopGuard {
    /// Retire observations of removed or edited endpoints. The table cannot
    /// grow beyond the configured nodes, even under repeated reconfiguration.
    pub fn sync_servers(&self, nodes: &[ProxyNode]) {
        let mut table = self.servers.write();
        *table = nodes
            .iter()
            .map(|node| {
                let saved = table
                    .remove(&node.id)
                    .filter(|entry| entry.matches(node))
                    .unwrap_or_else(|| Server {
                        host: node.host.clone(),
                        protocol: node.protocol,
                        port: node.port,
                        nic: node.bind_nic_id.clone(),
                        ipv4: None,
                        ipv6: None,
                    });
                (node.id.clone(), saved)
            })
            .collect();
    }

    /// Called after a successful direct TCP probe or an upstream handshake.
    pub fn record_server(&self, node: &ProxyNode, ip: IpAddr) {
        let mut table = self.servers.write();
        let Some(entry) = table.get_mut(&node.id).filter(|s| s.matches(node)) else {
            return;
        };
        match ip.to_canonical() {
            IpAddr::V4(ip) => entry.ipv4 = Some(ip),
            IpAddr::V6(ip) => entry.ipv6 = Some(ip),
        }
    }

    /// Addresses contacted on the first hop, never remote exit addresses.
    pub fn server_ips(&self, id: &str) -> (Option<Ipv4Addr>, Option<Ipv6Addr>) {
        self.servers
            .read()
            .get(id)
            .map(|s| (s.ipv4, s.ipv6))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dual_stack_cache_follows_endpoints_and_ignores_retired_connections() {
        let guard = LoopGuard::new();
        let mut node = ProxyNode {
            ipsec_psk: None,
            id: "one".into(),
            name: "test".into(),
            protocol: ProxyProtocol::Socks5,
            host: "example.invalid".into(),
            port: 1234,
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            tls_fragment: false,
            supports_udp: true,
            bind_nic_id: None,
            dns: Vec::new(),
            tags: vec![],
            healthy: false,
            latency_ms: None,
        };
        let retired = node.clone();
        guard.sync_servers(std::slice::from_ref(&node));
        guard.record_server(&node, "::ffff:127.0.0.1".parse().unwrap());
        guard.record_server(&node, "::1".parse().unwrap());
        node.name = "changed".into();
        guard.sync_servers(std::slice::from_ref(&node));
        assert_eq!(
            guard.server_ips("one"),
            (Some(Ipv4Addr::LOCALHOST), Some(Ipv6Addr::LOCALHOST))
        );
        node.port += 1;
        guard.sync_servers(std::slice::from_ref(&node));
        guard.record_server(&retired, "::1".parse().unwrap());
        assert_eq!(guard.server_ips("one"), (None, None));
        guard.sync_servers(&[]);
        guard.record_server(&node, "::1".parse().unwrap());
        assert_eq!(guard.server_ips("one"), (None, None));
    }
}
