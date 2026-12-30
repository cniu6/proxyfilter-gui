//! Machine-local inbound policy. A non-loopback address requires both a specific
//! interface and an explicit client allowlist. No wildcard bind or implicit LAN.
use super::{PortAuth, PortProtocol};
use crate::{issue::Issue, AppConfig};
use anyhow::{ensure, Context, Result};
use ipnet::IpNet;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    net::{IpAddr, SocketAddr},
};

/// Bound the number of independent listener workers in one process.
pub const MAX_PROXY_PORTS: usize = 32;

/// The most addresses one port listens on.
pub const MAX_PORT_LISTENS: usize = 8;

/// A further address a port listens on, with the port number of the first one.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortListen {
    pub addr: IpAddr,
    /// Required for a non-loopback address, like the first one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nic_id: Option<String>,
}

/// One Mixed listener. The listening interface and outbound socket policy are independent.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProxyPort {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub enabled: bool,
    pub listen_addr: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listen_nic_id: Option<String>,
    /// Other adapters' addresses the same port also listens on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more_listen: Vec<PortListen>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_clients: Vec<String>,
    /// When false, a missing proxy_id is an explicit direct route.
    pub follow_rules: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outbound_nic_id: Option<String>,
    /// Password clients of this port have to send; none by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<PortAuth>,
    /// Client protocols this port accepts.
    #[serde(default, skip_serializing_if = "PortProtocol::is_mixed")]
    pub protocol: PortProtocol,
}

impl Default for ProxyPort {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            enabled: false,
            listen_addr: format!("127.0.0.1:{}", super::DEFAULT_PORT),
            listen_nic_id: None,
            more_listen: Vec::new(),
            allowed_clients: Vec::new(),
            follow_rules: true,
            proxy_id: None,
            outbound_nic_id: None,
            auth: None,
            protocol: PortProtocol::Mixed,
        }
    }
}

impl std::fmt::Debug for ProxyPort {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProxyPort")
            .field("enabled", &self.enabled)
            .field("follow_rules", &self.follow_rules)
            .finish_non_exhaustive()
    }
}

pub(super) fn unicast(ip: IpAddr) -> bool {
    !ip.is_multicast()
        && !ip.is_unspecified()
        && ip.to_canonical() == ip
        && match ip {
            IpAddr::V4(v4) => !v4.is_broadcast() && !v4.is_link_local(),
            IpAddr::V6(v6) => !v6.is_unicast_link_local(),
        }
}

fn valid_id(text: &str) -> bool {
    !text.trim().is_empty()
        && text.trim() == text
        && text.len() <= 256
        && !text.chars().any(char::is_control)
}

/// Validates an optional client allowlist paired with a concrete listen address.
pub(super) fn validate_binding(
    listen_raw: &str,
    listen_nic_id: Option<&str>,
    allowed_clients: &[String],
) -> Result<(SocketAddr, Vec<IpNet>)> {
    let addr: SocketAddr = listen_raw.parse().context(Issue::PortBind)?;
    ensure!(
        addr.port() > 0 && unicast(addr.ip()) && !listen_raw.contains('%'),
        Issue::PortBind
    );
    if addr.ip().is_loopback() {
        ensure!(
            listen_nic_id.is_none() && allowed_clients.is_empty(),
            Issue::PortClients
        );
        return Ok((addr, Vec::new()));
    }
    ensure!(
        listen_nic_id.is_some_and(crate::nic_set::valid_nic_id)
            && (1..=32).contains(&allowed_clients.len()),
        Issue::PortClients
    );
    let mut clients = Vec::with_capacity(allowed_clients.len());
    for raw in allowed_clients {
        let net = client_net(raw)?;
        let ip = net.addr();
        ensure!(
            unicast(ip)
                && !ip.is_loopback()
                && ip.is_ipv4() == addr.is_ipv4()
                && net.network() == ip
                && net.prefix_len() >= if addr.is_ipv4() { 16 } else { 48 },
            Issue::PortClients
        );
        clients.push(net);
    }
    Ok((addr, clients))
}

impl ProxyPort {
    /// Compile the source filter once per publication. Reject host bits rather than
    /// silently rounding a user-supplied CIDR down to a wider range.
    pub fn binding(&self) -> Result<(SocketAddr, Vec<IpNet>)> {
        validate_binding(
            &self.listen_addr,
            self.listen_nic_id.as_deref(),
            &self.allowed_clients,
        )
    }
}

pub(super) fn client_net(raw: &str) -> Result<IpNet> {
    raw.parse::<IpNet>()
        .or_else(|_| raw.parse::<IpAddr>().map(IpNet::from))
        .context(Issue::PortClients)
}

impl ProxyPort {
    /// Every address this port listens on, the first one first. Entries that
    /// do not parse are left out; [`Self::endpoints`] rejects them.
    pub fn addresses(&self) -> Vec<SocketAddr> {
        let Ok(first) = self.listen_addr.parse::<SocketAddr>() else {
            return Vec::new();
        };
        std::iter::once(first)
            .chain(
                self.more_listen
                    .iter()
                    .map(|more| SocketAddr::new(more.addr, first.port())),
            )
            .collect()
    }

    /// The address programs on this computer can use.
    pub fn loopback_addr(&self) -> Option<SocketAddr> {
        self.addresses().into_iter().find(|a| a.ip().is_loopback())
    }

    /// One single-address port per address listened on, each validated. A
    /// loopback address takes no client list; the others each take the clients
    /// of their own address family.
    pub fn endpoints(&self) -> Result<Vec<ProxyPort>> {
        if self.more_listen.is_empty() {
            self.binding()?;
            return Ok(vec![self.clone()]);
        }
        ensure!(self.more_listen.len() < MAX_PORT_LISTENS, Issue::PortBind);
        let first: SocketAddr = self.listen_addr.parse().context(Issue::PortBind)?;
        let listens = std::iter::once((first, self.listen_nic_id.clone())).chain(
            self.more_listen
                .iter()
                .map(|m| (SocketAddr::new(m.addr, first.port()), m.nic_id.clone())),
        );
        let clients = self
            .allowed_clients
            .iter()
            .map(|raw| Ok((raw, client_net(raw)?.addr().is_ipv4())))
            .collect::<Result<Vec<_>>>()?;
        let mut used = vec![false; clients.len()];
        let mut seen = HashSet::new();
        let mut views = Vec::new();
        for (addr, nic_id) in listens {
            ensure!(seen.insert(addr), Issue::PortDuplicate);
            let mut view = self.clone();
            view.more_listen = Vec::new();
            view.listen_addr = if view.listen_addr.parse() == Ok(addr) {
                view.listen_addr
            } else {
                addr.to_string()
            };
            view.listen_nic_id = nic_id;
            view.allowed_clients = Vec::new();
            if !addr.ip().is_loopback() {
                for (used, (raw, is_v4)) in used.iter_mut().zip(&clients) {
                    if *is_v4 == addr.is_ipv4() {
                        view.allowed_clients.push((*raw).clone());
                        *used = true;
                    }
                }
            }
            view.binding()?;
            views.push(view);
        }
        // A client no address can serve is a mistake, not something to drop.
        ensure!(used.into_iter().all(|u| u), Issue::PortClients);
        Ok(views)
    }
}

impl AppConfig {
    pub(super) fn validate_ports(&self, primary: SocketAddr) -> Result<()> {
        ensure!(
            self.proxy_ports.len() <= MAX_PROXY_PORTS,
            Issue::PortIdentity
        );
        let mut ids = HashSet::new();
        let mut addrs = HashSet::new();
        if self.active_engine == crate::EngineMode::MixedInbound {
            addrs.insert(primary);
        }
        for port in &self.proxy_ports {
            ensure!(
                valid_id(&port.id) && valid_id(&port.name) && ids.insert(&port.id),
                Issue::PortIdentity
            );
            if let Some(auth) = &port.auth {
                auth.validate()?;
            }
            for view in port.endpoints()? {
                let (addr, _) = view.binding()?;
                // Old headless profiles kept the Mixed engine on the address an
                // independent port now uses; name that clash, not a generic one.
                let mixed =
                    self.active_engine == crate::EngineMode::MixedInbound && addr == primary;
                ensure!(!mixed, Issue::PortMixed);
                ensure!(addrs.insert(addr), Issue::PortDuplicate);
                for node in self.proxies.iter().filter(|n| n.port == addr.port()) {
                    let host = crate::model::bare_ip_host(&node.host);
                    let local = host.trim_end_matches('.').eq_ignore_ascii_case("localhost")
                        && addr.ip().is_loopback();
                    ensure!(
                        !local
                            && !host
                                .parse::<IpAddr>()
                                .is_ok_and(|ip| ip.to_canonical() == addr.ip()),
                        Issue::ProxyLoop
                    );
                }
            }
            ensure!(
                port.outbound_nic_id
                    .as_deref()
                    .is_none_or(crate::nic_set::valid_nic_spec),
                Issue::InterfaceId
            );
            if let Some(id) = &port.proxy_id {
                ensure!(
                    !port.follow_rules
                        && (self.proxies.iter().any(|node| node.id == *id)
                            || self.proxy_groups.iter().any(|group| group.id == *id)
                            || self.proxy_chains.iter().any(|chain| chain.id == *id)),
                    Issue::PortProxy
                );
            }
        }
        Ok(())
    }

    /// Backups and imported profiles cannot grant permission for new listeners or IPv6 capture.
    pub fn suspend_network_additions(&mut self) {
        self.tun_ipv6 = false;
        for port in &mut self.proxy_ports {
            port.enabled = false;
        }
        for fwd in &mut self.port_forwards {
            fwd.enabled = false;
        }
        self.set_stacked(crate::EngineMode::MixedInbound, false);
    }
}

#[cfg(test)]
mod tests;
