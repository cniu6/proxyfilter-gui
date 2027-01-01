//! Local TCP/UDP port-forwarding rules. Each rule binds a concrete unicast
//! local address and forwards traffic to a fixed target host and port, either
//! directly, via a chosen interface, via a node/group/chain, or through the
//! active routing rules.

use crate::{issue::Issue, AppConfig};
use anyhow::{ensure, Result};
use ipnet::IpNet;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};

/// Bound the number of independent port-forward rules in one profile.
pub const MAX_PORT_FORWARDS: usize = 32;

/// Transport protocols accepted by one port-forward entry.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PortForwardProtocol {
    #[default]
    Both,
    Tcp,
    Udp,
}

impl PortForwardProtocol {
    pub fn accepts_tcp(self) -> bool {
        matches!(self, Self::Both | Self::Tcp)
    }

    pub fn accepts_udp(self) -> bool {
        matches!(self, Self::Both | Self::Udp)
    }

    pub fn is_both(&self) -> bool {
        *self == Self::Both
    }

    pub fn overlaps(self, other: Self) -> bool {
        (self.accepts_tcp() && other.accepts_tcp()) || (self.accepts_udp() && other.accepts_udp())
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Both => "TCP+UDP",
            Self::Tcp => "TCP",
            Self::Udp => "UDP",
        }
    }
}

/// One local TCP/UDP port-forwarding entry.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortForward {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub enabled: bool,
    pub listen_addr: String,
    /// Required when listening on a non-loopback address; forbidden on loopback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listen_nic_id: Option<String>,
    /// Allowed client IPs or canonical CIDRs for non-loopback listeners.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_clients: Vec<String>,
    #[serde(default, skip_serializing_if = "PortForwardProtocol::is_both")]
    pub protocol: PortForwardProtocol,
    pub target_host: String,
    pub target_port: u16,
    /// When `true`, the routing rules choose direct/proxy/block per connection.
    #[serde(default)]
    pub follow_rules: bool,
    /// Upstream node, group, or chain ID when `follow_rules` is `false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_id: Option<String>,
    /// Optional explicit egress network interface override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outbound_nic_id: Option<String>,
}

impl Default for PortForward {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            enabled: false,
            listen_addr: "127.0.0.1:9000".to_owned(),
            listen_nic_id: None,
            allowed_clients: Vec::new(),
            protocol: PortForwardProtocol::Both,
            target_host: String::new(),
            target_port: 0,
            follow_rules: false,
            proxy_id: None,
            outbound_nic_id: None,
        }
    }
}

impl std::fmt::Debug for PortForward {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PortForward")
            .field("enabled", &self.enabled)
            .field("protocol", &self.protocol)
            .field("follow_rules", &self.follow_rules)
            .finish_non_exhaustive()
    }
}

fn valid_id(text: &str) -> bool {
    !text.trim().is_empty()
        && text.trim() == text
        && text.len() <= 256
        && !text.chars().any(char::is_control)
}

impl PortForward {
    /// Parse and validate the concrete local unicast listen address plus
    /// optional NIC binding and client CIDR allowlist.
    pub fn binding(&self) -> Result<(SocketAddr, Vec<IpNet>)> {
        super::ports::validate_binding(
            &self.listen_addr,
            self.listen_nic_id.as_deref(),
            &self.allowed_clients,
        )
    }

    /// True when the listen address reaches beyond loopback.
    pub fn reaches_network(&self) -> bool {
        self.listen_nic_id.is_some()
            || self
                .listen_addr
                .parse::<SocketAddr>()
                .is_ok_and(|a| !a.ip().is_loopback())
    }

    /// True when the target points directly back at the listen address and port.
    pub fn loops_to_self(&self, listen: SocketAddr) -> bool {
        if self.target_port != listen.port() {
            return false;
        }
        let bare = crate::model::bare_ip_host(&self.target_host);
        if bare.trim_end_matches('.').eq_ignore_ascii_case("localhost") && listen.ip().is_loopback()
        {
            return true;
        }
        bare.parse::<IpAddr>().is_ok_and(|ip| {
            let ip = ip.to_canonical();
            // Connecting to 0.0.0.0 or :: reaches this computer's loopback.
            ip == listen.ip() || (ip.is_unspecified() && listen.ip().is_loopback())
        })
    }
}

impl AppConfig {
    pub(super) fn validate_forwards(&self, primary: SocketAddr) -> Result<()> {
        ensure!(
            self.port_forwards.len() <= MAX_PORT_FORWARDS,
            Issue::PortIdentity
        );
        let mut ids = HashSet::new();
        let mut claimed: Vec<(SocketAddr, PortForwardProtocol)> = Vec::new();
        let mut tcp_ports: HashSet<SocketAddr> = HashSet::new();
        if self.active_engine == crate::EngineMode::MixedInbound
            || self.companions().contains(&crate::EngineMode::MixedInbound)
        {
            tcp_ports.insert(primary);
        }
        for port in &self.proxy_ports {
            if port.enabled {
                tcp_ports.extend(port.addresses());
            }
        }
        let mut enabled: Vec<(&PortForward, SocketAddr)> = Vec::new();
        for fwd in &self.port_forwards {
            ensure!(
                valid_id(&fwd.id) && valid_id(&fwd.name) && ids.insert(&fwd.id),
                Issue::PortIdentity
            );
            let (listen, _) = fwd.binding()?;
            ensure!(
                super::valid_proxy_host(&fwd.target_host) && fwd.target_port > 0,
                Issue::PortBind
            );
            ensure!(!fwd.loops_to_self(listen), Issue::ProxyLoop);
            ensure!(
                fwd.outbound_nic_id
                    .as_deref()
                    .is_none_or(crate::nic_set::valid_nic_spec),
                Issue::InterfaceId
            );
            if let Some(id) = &fwd.proxy_id {
                ensure!(
                    !fwd.follow_rules
                        && (self.proxies.iter().any(|n| n.id == *id)
                            || self.proxy_groups.iter().any(|g| g.id == *id)
                            || self.proxy_chains.iter().any(|c| c.id == *id)),
                    Issue::PortProxy
                );
            }
            if fwd.enabled {
                if fwd.protocol.accepts_tcp() {
                    ensure!(!tcp_ports.contains(&listen), Issue::PortDuplicate);
                }
                for &(addr, proto) in &claimed {
                    ensure!(
                        addr != listen || !proto.overlaps(fwd.protocol),
                        Issue::PortDuplicate
                    );
                }
                claimed.push((listen, fwd.protocol));
                enabled.push((fwd, listen));
            }
        }
        ensure!(!has_forward_cycle(&enabled), Issue::ProxyLoop);
        Ok(())
    }
}

/// Whether direct forwards feed each other in a circle. One that goes through a
/// proxy or the rules may reach its target from another computer, so it is not
/// counted. TCP and UDP are followed apart: neither turns into the other.
fn has_forward_cycle(enabled: &[(&PortForward, SocketAddr)]) -> bool {
    type Accepts = fn(PortForwardProtocol) -> bool;
    fn visit(
        i: usize,
        enabled: &[(&PortForward, SocketAddr)],
        accepts: Accepts,
        state: &mut [u8],
    ) -> bool {
        state[i] = 1;
        let (fwd, _) = enabled[i];
        if !fwd.follow_rules && fwd.proxy_id.is_none() {
            for (j, (other, listen)) in enabled.iter().enumerate() {
                if accepts(other.protocol)
                    && fwd.loops_to_self(*listen)
                    && (state[j] == 1 || (state[j] == 0 && visit(j, enabled, accepts, state)))
                {
                    return true;
                }
            }
        }
        state[i] = 2;
        false
    }
    let transports: [Accepts; 2] = [
        PortForwardProtocol::accepts_tcp,
        PortForwardProtocol::accepts_udp,
    ];
    transports.into_iter().any(|accepts| {
        let mut state = vec![0u8; enabled.len()];
        (0..enabled.len()).any(|i| {
            accepts(enabled[i].0.protocol)
                && state[i] == 0
                && visit(i, enabled, accepts, &mut state)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(id: &str, listen: &str, target: &str, port: u16) -> PortForward {
        PortForward {
            id: id.into(),
            name: id.into(),
            enabled: true,
            listen_addr: listen.into(),
            listen_nic_id: None,
            allowed_clients: Vec::new(),
            protocol: PortForwardProtocol::Both,
            target_host: target.into(),
            target_port: port,
            follow_rules: false,
            proxy_id: None,
            outbound_nic_id: None,
        }
    }

    #[test]
    fn validates_addresses_self_loops_and_protocol_overlaps() {
        let mut cfg = AppConfig::default();
        cfg.port_forwards
            .push(sample("f1", "127.0.0.1:9100", "example.com", 443));
        assert!(cfg.validate().is_ok());

        // Same listen address with disjoint protocols (TCP vs UDP) is allowed.
        cfg.port_forwards.clear();
        let mut tcp = sample("t1", "127.0.0.1:9101", "example.com", 443);
        tcp.protocol = PortForwardProtocol::Tcp;
        let mut udp = sample("u1", "127.0.0.1:9101", "example.com", 443);
        udp.protocol = PortForwardProtocol::Udp;
        cfg.port_forwards.extend([tcp, udp]);
        assert!(cfg.validate().is_ok());

        // Wildcard bind rejected.
        cfg.port_forwards.clear();
        cfg.port_forwards
            .push(sample("w1", "0.0.0.0:9102", "example.com", 443));
        assert_eq!(
            cfg.validate().unwrap_err().downcast_ref::<Issue>(),
            Some(&Issue::PortBind)
        );

        // Self-loop rejected.
        cfg.port_forwards.clear();
        cfg.port_forwards
            .push(sample("l1", "127.0.0.1:9103", "localhost", 9103));
        assert_eq!(
            cfg.validate().unwrap_err().downcast_ref::<Issue>(),
            Some(&Issue::ProxyLoop)
        );

        // Overlapping TCP listen with an enabled proxy port rejected.
        cfg.port_forwards.clear();
        cfg.proxy_ports.push(crate::ProxyPort {
            id: "p1".into(),
            name: "p1".into(),
            enabled: true,
            listen_addr: "127.0.0.1:9104".into(),
            ..Default::default()
        });
        cfg.port_forwards
            .push(sample("f2", "127.0.0.1:9104", "example.com", 443));
        assert_eq!(
            cfg.validate().unwrap_err().downcast_ref::<Issue>(),
            Some(&Issue::PortDuplicate)
        );
    }

    #[test]
    fn suspend_network_additions_disables_port_forwards() {
        let mut cfg = AppConfig::default();
        cfg.port_forwards
            .push(sample("f1", "127.0.0.1:9105", "example.com", 443));
        cfg.suspend_network_additions();
        assert!(!cfg.port_forwards[0].enabled);
    }

    #[test]
    fn validates_loopback_and_nonloopback_client_allowlists() {
        let mut cfg = AppConfig::default();
        // Loopback must not carry NIC binding or client allowlist.
        let mut lb = sample("lb", "127.0.0.1:9110", "example.com", 443);
        lb.allowed_clients = vec!["192.168.1.0/24".into()];
        cfg.port_forwards.push(lb);
        assert_eq!(
            cfg.validate().unwrap_err().downcast_ref::<Issue>(),
            Some(&Issue::PortClients)
        );

        // Non-loopback without NIC or clients is rejected.
        cfg.port_forwards.clear();
        cfg.port_forwards
            .push(sample("lan1", "192.168.1.10:9111", "example.com", 443));
        assert_eq!(
            cfg.validate().unwrap_err().downcast_ref::<Issue>(),
            Some(&Issue::PortClients)
        );

        // Non-loopback with matching NIC and canonical /24 passes.
        cfg.port_forwards.clear();
        let mut lan = sample("lan2", "192.168.1.10:9112", "example.com", 443);
        lan.listen_nic_id = Some("eth0".into());
        lan.allowed_clients = vec!["192.168.1.0/24".into(), "192.168.2.5".into()];
        cfg.port_forwards.push(lan);
        assert!(cfg.validate().is_ok());

        // Host bits, overly wide /8 prefix, and mismatched IP family fail.
        for bad in ["192.168.1.5/24", "10.0.0.0/8", "2001:db8::/64"] {
            cfg.port_forwards[0].allowed_clients = vec![bad.into()];
            assert_eq!(
                cfg.validate().unwrap_err().downcast_ref::<Issue>(),
                Some(&Issue::PortClients),
                "expected rejection for {bad}"
            );
        }
    }

    #[test]
    fn an_unspecified_target_on_the_listening_port_loops_back() {
        let listen = "127.0.0.1:9000".parse().unwrap();
        for host in ["127.0.0.1", "localhost", "0.0.0.0", "::"] {
            assert!(
                sample("a", "127.0.0.1:9000", host, 9000).loops_to_self(listen),
                "{host}"
            );
            assert!(!sample("a", "127.0.0.1:9000", host, 9001).loops_to_self(listen));
        }
        assert!(!sample("a", "127.0.0.1:9000", "192.0.2.1", 9000).loops_to_self(listen));
    }

    #[test]
    fn rejects_only_circles_that_direct_forwards_really_close() {
        let mut cfg = AppConfig {
            port_forwards: vec![
                sample("a", "127.0.0.1:9201", "127.0.0.1", 9202),
                sample("b", "127.0.0.1:9202", "localhost", 9201),
            ],
            ..AppConfig::default()
        };
        assert_eq!(
            cfg.validate().unwrap_err().downcast_ref::<Issue>(),
            Some(&Issue::ProxyLoop)
        );

        // No transport goes all the way round.
        cfg.port_forwards[0].protocol = PortForwardProtocol::Tcp;
        cfg.port_forwards[1].protocol = PortForwardProtocol::Udp;
        assert!(cfg.validate().is_ok());
        cfg.port_forwards = vec![
            sample("a", "127.0.0.1:9201", "127.0.0.1", 9202),
            sample("b", "127.0.0.1:9202", "127.0.0.1", 9203),
            sample("c", "127.0.0.1:9203", "127.0.0.1", 9201),
        ];
        cfg.port_forwards[0].protocol = PortForwardProtocol::Tcp;
        cfg.port_forwards[2].protocol = PortForwardProtocol::Udp;
        assert!(cfg.validate().is_ok());

        // Through the rules or a proxy, 127.0.0.1 may be another computer's.
        cfg.port_forwards[0].protocol = PortForwardProtocol::Both;
        cfg.port_forwards[2].protocol = PortForwardProtocol::Both;
        assert!(cfg.validate().is_err());
        cfg.port_forwards[1].follow_rules = true;
        assert!(cfg.validate().is_ok());
    }
}
