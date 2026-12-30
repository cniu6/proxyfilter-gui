//! Pure validation and parsing for standalone proxy port drafts.
//!
//! The UI never reads files or system state here. Every rejection maps to a
//! stable i18n key rendered by the caller, so no English sentence is stored.
use crate::i18n::ports as tr;
use ipnet::{IpNet, Ipv4Net, Ipv6Net};
use proxyfilter_core::{AppConfig, NetworkInterfaceInfo, ProxyPort, MAX_PROXY_PORTS};
use std::collections::HashSet;
use std::net::IpAddr;

/// Stable validation failure; the caller renders `message()` in the active language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum Invalid {
    Addr,
    Stale,
    Name,
    LoopbackNic,
    LoopbackClients,
    NonLoopbackNic,
    NonLoopbackClients,
    ClientsFamily,
    ClientsPrefix,
    Wildcard,
    ProxyConflict,
    ProxyMissing,
    DupAddr,
    PortMixed,
    MaxPorts,
    NicNoAddress,
    Auth,
}

impl Invalid {
    pub(in crate::ui) fn message(self) -> &'static str {
        match self {
            Self::Addr => tr::err_invalid_addr(),
            Self::Stale => crate::i18n::runtime::stale(),
            Self::Name => tr::err_name(),
            Self::LoopbackNic => tr::err_loopback_nic(),
            Self::LoopbackClients => tr::err_loopback_clients(),
            Self::NonLoopbackNic => tr::err_nonloopback_nic(),
            Self::NonLoopbackClients => tr::err_nonloopback_clients(),
            Self::ClientsFamily => tr::err_clients_family(),
            Self::ClientsPrefix => tr::err_clients_prefix(),
            Self::Wildcard => tr::err_wildcard(),
            Self::ProxyConflict => tr::err_proxy_conflict(),
            Self::ProxyMissing => tr::err_proxy_missing(),
            Self::DupAddr => tr::err_dup_addr(),
            Self::PortMixed => crate::i18n::problem::port_mixed(),
            Self::MaxPorts => tr::err_max_ports(),
            Self::NicNoAddress => tr::err_nic_no_address(),
            Self::Auth => crate::i18n::problem::port_auth(),
        }
    }
}

fn is_loopback(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => v6.is_loopback(),
    }
}

/// Listen IP and port from `IP:port` or `[IPv6]:port`; no hostnames or wildcards.
pub(in crate::ui) fn parse_listen(raw: &str) -> Option<(IpAddr, u16)> {
    let addr = raw.trim().parse::<std::net::SocketAddr>().ok()?;
    (addr.port() > 0 && !raw.contains('%')).then_some((addr.ip(), addr.port()))
}

pub(super) fn forbidden(ip: IpAddr) -> bool {
    if ip.to_canonical() != ip {
        return true;
    }
    match ip {
        IpAddr::V4(v4) => {
            v4.is_unspecified() || v4.is_broadcast() || v4.is_multicast() || v4.is_link_local()
        }
        IpAddr::V6(v6) => {
            v6.is_unspecified() || v6.is_multicast() || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

/// Parse one client token as a host IP or CIDR, retaining the normalized string.
fn parse_client(token: &str, listen: IpAddr) -> Result<String, Invalid> {
    let token = token.trim();
    if token.is_empty() {
        return Err(Invalid::NonLoopbackClients);
    }
    let (base, prefix) = match token.split_once('/') {
        Some((base, prefix)) => {
            let prefix: u8 = prefix.parse().map_err(|_| Invalid::ClientsPrefix)?;
            (base, Some(prefix))
        }
        None => (token, None),
    };
    let ip: IpAddr = base.parse().map_err(|_| Invalid::Wildcard)?;
    if forbidden(ip) {
        return Err(Invalid::Wildcard);
    }
    let same_family = matches!(
        (listen, ip),
        (IpAddr::V4(_), IpAddr::V4(_)) | (IpAddr::V6(_), IpAddr::V6(_))
    );
    if !same_family {
        return Err(Invalid::ClientsFamily);
    }
    let normalized = if let Some(prefix) = prefix {
        // The widest allowed source range is /16 (IPv4) or /48 (IPv6).
        // A shorter prefix such as /8 is broader and must be rejected.
        let min = if listen.is_ipv4() { 16 } else { 48 };
        if prefix < min {
            return Err(Invalid::ClientsPrefix);
        }
        // Reject host bits: the core binding does the same and we must not
        // silently widen a user-supplied range.
        let net: IpNet = match ip {
            IpAddr::V4(v4) => {
                let net = Ipv4Net::new(v4, prefix).map_err(|_| Invalid::ClientsPrefix)?;
                if net.network() != v4 {
                    return Err(Invalid::ClientsPrefix);
                }
                IpNet::V4(net)
            }
            IpAddr::V6(v6) => {
                let net = Ipv6Net::new(v6, prefix).map_err(|_| Invalid::ClientsPrefix)?;
                if net.network() != v6 {
                    return Err(Invalid::ClientsPrefix);
                }
                IpNet::V6(net)
            }
        };
        net.to_string()
    } else {
        ip.to_string()
    };
    Ok(normalized)
}

/// Split comma- or semicolon-separated client IPs/CIDRs from an input field.
pub(super) fn split_clients(raw: &str) -> Vec<String> {
    raw.split([',', ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

/// One listen address: loopback stands alone, any other belongs to an adapter
/// that currently has it.
pub(super) fn check_listen(
    ip: IpAddr,
    nic_id: Option<&str>,
    nics: &[NetworkInterfaceInfo],
) -> Result<(), Invalid> {
    if forbidden(ip) {
        return Err(Invalid::Wildcard);
    }
    if is_loopback(ip) {
        return match nic_id {
            Some(_) => Err(Invalid::LoopbackNic),
            None => Ok(()),
        };
    }
    let Some(nic_id) = nic_id else {
        return Err(Invalid::NonLoopbackNic);
    };
    let has_address = nics.iter().find(|n| n.id == nic_id).is_some_and(|nic| {
        let list = if ip.is_ipv4() { &nic.ipv4 } else { &nic.ipv6 };
        list.iter().any(|raw| {
            raw.split('/')
                .next()
                .and_then(|s| s.parse::<IpAddr>().ok())
                .is_some_and(|found| nic.is_up && found == ip)
        })
    });
    if has_address {
        Ok(())
    } else {
        Err(Invalid::NicNoAddress)
    }
}

/// The client list serves the non-loopback addresses: each needs a client of
/// its own family, and each client an address.
pub(super) fn check_clients(
    clients: &[String],
    listens: &[(IpAddr, Option<&str>)],
) -> Result<Vec<String>, Invalid> {
    let remote: Vec<IpAddr> = listens
        .iter()
        .map(|(ip, _)| *ip)
        .filter(|ip| !is_loopback(*ip))
        .collect();
    if remote.is_empty() {
        return match clients {
            [] => Ok(Vec::new()),
            _ => Err(Invalid::LoopbackClients),
        };
    }
    if clients.is_empty() || clients.len() > 32 {
        return Err(Invalid::NonLoopbackClients);
    }
    let mut normalized = Vec::with_capacity(clients.len());
    let mut seen = HashSet::new();
    let mut families = HashSet::new();
    for token in clients {
        let host = token.trim().split('/').next().unwrap_or_default();
        let v6 = host.parse::<IpAddr>().is_ok_and(|ip| ip.is_ipv6());
        // Parse against an address of the client's family when there is one.
        let listen = remote.iter().find(|ip| ip.is_ipv6() == v6);
        let value = parse_client(token, *listen.unwrap_or(&remote[0]))?;
        families.insert(v6);
        if seen.insert(value.clone()) {
            normalized.push(value);
        }
    }
    if remote.iter().any(|ip| !families.contains(&ip.is_ipv6())) {
        return Err(Invalid::NonLoopbackClients);
    }
    Ok(normalized)
}

pub(super) fn primary_mixed_addr(cfg: &AppConfig) -> Option<std::net::SocketAddr> {
    if cfg.active_engine != proxyfilter_core::EngineMode::MixedInbound {
        return None;
    }
    let raw = cfg.mixed_listen_addr.trim();
    if let Some(port) = raw.strip_prefix("localhost:") {
        let port: u16 = port.parse().ok()?;
        return (port > 0)
            .then(|| std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, port)));
    }
    let addr = raw.parse::<std::net::SocketAddr>().ok()?;
    (addr.port() > 0).then(|| std::net::SocketAddr::new(addr.ip().to_canonical(), addr.port()))
}

/// Validate a draft against the committed config. `skip_address` is the id
/// being edited, so its own address does not collide with itself.
pub(in crate::ui) fn validate(
    port: &ProxyPort,
    cfg: &AppConfig,
    nics: &[NetworkInterfaceInfo],
    skip_id: Option<&str>,
) -> Result<Vec<String>, Invalid> {
    if port.name.trim().is_empty()
        || port.name.trim() != port.name
        || port.name.len() > 256
        || port.name.chars().any(char::is_control)
    {
        return Err(Invalid::Name);
    }
    if port
        .auth
        .as_ref()
        .is_some_and(|auth| auth.validate().is_err())
    {
        return Err(Invalid::Auth);
    }
    let Some((listen_ip, number)) = parse_listen(&port.listen_addr) else {
        return Err(Invalid::Addr);
    };
    let listens: Vec<(IpAddr, Option<&str>)> =
        std::iter::once((listen_ip, port.listen_nic_id.as_deref()))
            .chain(
                port.more_listen
                    .iter()
                    .map(|m| (m.addr, m.nic_id.as_deref())),
            )
            .collect();
    let mut own = HashSet::new();
    for (ip, nic_id) in &listens {
        check_listen(*ip, *nic_id, nics)?;
        if !own.insert(*ip) {
            return Err(Invalid::DupAddr);
        }
    }
    if let Some(primary) = primary_mixed_addr(cfg) {
        if primary.port() == number && own.contains(&primary.ip()) {
            return Err(Invalid::PortMixed);
        }
    }
    let normalized = check_clients(&port.allowed_clients, &listens)?;
    if port.follow_rules && port.proxy_id.is_some() {
        return Err(Invalid::ProxyConflict);
    }
    if let Some(id) = port.proxy_id.as_deref() {
        let known = cfg.proxies.iter().any(|p| p.id == id)
            || cfg.proxy_groups.iter().any(|g| g.id == id)
            || cfg.proxy_chains.iter().any(|c| c.id == id);
        if !known {
            return Err(Invalid::ProxyMissing);
        }
    }
    if cfg.proxy_ports.iter().any(|p| {
        p.id != skip_id.unwrap_or_default()
            && p.addresses()
                .iter()
                .any(|a| a.port() == number && own.contains(&a.ip()))
    }) {
        return Err(Invalid::DupAddr);
    }
    if cfg.proxy_ports.len() >= MAX_PROXY_PORTS && skip_id.is_none() {
        return Err(Invalid::MaxPorts);
    }
    Ok(normalized)
}

#[cfg(test)]
mod tests;
