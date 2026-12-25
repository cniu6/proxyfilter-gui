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

pub(super) fn endpoint(ip: &str, port: u16) -> Option<String> {
    Some(std::net::SocketAddr::new(ip.parse().ok()?, port).to_string())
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

/// Validate a draft against the committed config. `skip_address` is the id
/// being edited, so its own address does not collide with itself.
pub(in crate::ui) fn validate(
    port: &ProxyPort,
    cfg: &AppConfig,
    nics: &[NetworkInterfaceInfo],
    skip_id: Option<&str>,
) -> Result<Vec<String>, Invalid> {
    if port.name.trim().is_empty()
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
    let Some((listen_ip, _)) = parse_listen(&port.listen_addr) else {
        return Err(Invalid::Addr);
    };
    if forbidden(listen_ip) {
        return Err(Invalid::Wildcard);
    }
    let loopback = is_loopback(listen_ip);
    if loopback && port.listen_nic_id.is_some() {
        return Err(Invalid::LoopbackNic);
    }
    if loopback && !port.allowed_clients.is_empty() {
        return Err(Invalid::LoopbackClients);
    }
    if !loopback {
        if port.listen_nic_id.is_none() {
            return Err(Invalid::NonLoopbackNic);
        }
        if port.allowed_clients.is_empty() || port.allowed_clients.len() > 32 {
            return Err(Invalid::NonLoopbackClients);
        }
        let nic_id = port.listen_nic_id.as_deref().unwrap_or_default();
        let has_address = nics.iter().find(|n| n.id == nic_id).is_some_and(|nic| {
            let list = if listen_ip.is_ipv4() {
                &nic.ipv4
            } else {
                &nic.ipv6
            };
            list.iter().any(|raw| {
                raw.split('/')
                    .next()
                    .and_then(|s| s.parse::<IpAddr>().ok())
                    .is_some_and(|ip| nic.is_up && ip == listen_ip)
            })
        });
        if !has_address {
            return Err(Invalid::NicNoAddress);
        }
    }
    let mut normalized = Vec::with_capacity(port.allowed_clients.len());
    let mut seen = HashSet::new();
    for token in &port.allowed_clients {
        let value = parse_client(token, listen_ip)?;
        if seen.insert(value.clone()) {
            normalized.push(value);
        }
    }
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
            && parse_listen(&p.listen_addr) == parse_listen(&port.listen_addr)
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
