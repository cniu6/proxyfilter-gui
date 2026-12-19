use super::{FlowQuery, RoutingRule, TransportProtocol};
use crate::issue::Issue;
use anyhow::{ensure, Context, Result};
use ipnet::{IpNet, Ipv4Subnets, Ipv6Subnets};
use std::net::{IpAddr, Ipv4Addr};
use std::ops::RangeInclusive;

fn port(text: &str) -> Result<u16> {
    let text = text.trim();
    ensure!(text.bytes().all(|b| b.is_ascii_digit()), Issue::PortDigits);
    let value: u16 = text.parse().context(Issue::PortRange)?;
    ensure!(value > 0, Issue::ZeroPort);
    Ok(value)
}

fn port_range(spec: &str) -> Result<RangeInclusive<u16>> {
    if let Some((a, b)) = spec.split_once('-') {
        let (start, end) = (port(a)?, port(b)?);
        ensure!(start <= end, Issue::ReversedPorts);
        Ok(start..=end)
    } else {
        let value = port(spec)?;
        Ok(value..=value)
    }
}

#[derive(Debug)]
pub(super) enum Domain {
    Exact(String),
    Suffix(String),
    Keyword(String),
}

fn rootless(value: &str) -> &str {
    value.strip_suffix('.').unwrap_or(value)
}

fn valid_domain(value: &str) -> bool {
    value.len() <= 253
        && value.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .chars()
                    .all(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '_'))
        })
}

impl Domain {
    fn parse(pattern: &str) -> Result<Self> {
        let text = rootless(pattern.trim());
        if let Some(value) = text.strip_prefix("*.").or_else(|| text.strip_prefix('.')) {
            ensure!(valid_domain(value), Issue::DomainSuffix);
            Ok(Self::Suffix(value.to_lowercase()))
        } else if let Some(value) = text.strip_prefix('*').and_then(|s| s.strip_suffix('*')) {
            ensure!(
                !value.is_empty()
                    && value
                        .chars()
                        .all(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '_' | '.'))
                    && value.chars().any(char::is_alphanumeric),
                Issue::DomainKeyword
            );
            Ok(Self::Keyword(value.to_lowercase()))
        } else {
            ensure!(valid_domain(text), Issue::Domain);
            Ok(Self::Exact(text.to_lowercase()))
        }
    }

    fn matches(&self, host: &str) -> bool {
        match self {
            Self::Exact(value) => host == value,
            Self::Suffix(value) => host
                .strip_suffix(value)
                .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with('.')),
            Self::Keyword(value) => host.contains(value),
        }
    }
}

fn normalized_path(value: &str) -> String {
    let mut path = value.to_lowercase();
    if path.contains('\\') {
        path = path.replace('\\', "/");
    }
    path
}

/// Match an entire name or path. A star may span directories and `?` consumes one character.
/// Only the most recent star needs a retry position, avoiding recursive glob expansion.
fn glob(mut pattern: &str, mut value: &str) -> bool {
    let mut retry = None;
    while let Some(ch) = value.chars().next() {
        match pattern.chars().next() {
            Some('*') => {
                pattern = &pattern[1..];
                retry = Some((pattern, value));
            }
            Some(p) if p == '?' || p == ch => {
                pattern = &pattern[p.len_utf8()..];
                value = &value[ch.len_utf8()..];
            }
            _ => {
                let Some((suffix, remainder)) = retry else {
                    return false;
                };
                let Some(first) = remainder.chars().next() else {
                    return false;
                };
                pattern = suffix;
                value = &remainder[first.len_utf8()..];
                retry = Some((pattern, value));
            }
        }
    }
    pattern.trim_start_matches('*').is_empty()
}

/// One address selector may expand to at most this many prefixes.
const MAX_ENTRY_NETS: usize = 512;
/// All address selectors of one rule share this prefix budget.
const MAX_RULE_NETS: usize = 4096;

fn invalid_address() -> anyhow::Error {
    Issue::Network.into()
}

fn single_net(ip: IpAddr) -> Result<Vec<IpNet>> {
    let prefix = if ip.is_ipv4() { 32 } else { 128 };
    IpNet::new(ip, prefix)
        .map(|net| vec![net])
        .map_err(|_| invalid_address())
}

/// Expand `start..=end` into the fewest covering prefixes, bounded per entry.
fn address_range(start: IpAddr, end: IpAddr) -> Result<Vec<IpNet>> {
    match (start, end) {
        (IpAddr::V4(a), IpAddr::V4(b)) => {
            ensure!(a <= b, Issue::NetworkRange);
            if a == b {
                return single_net(IpAddr::V4(a));
            }
            let nets: Vec<IpNet> = Ipv4Subnets::new(a, b, 0)
                .map(IpNet::V4)
                .take(MAX_ENTRY_NETS + 1)
                .collect();
            ensure!(nets.len() <= MAX_ENTRY_NETS, Issue::NetworkRange);
            Ok(nets)
        }
        (IpAddr::V6(a), IpAddr::V6(b)) => {
            ensure!(a <= b, Issue::NetworkRange);
            if a == b {
                return single_net(IpAddr::V6(a));
            }
            let nets: Vec<IpNet> = Ipv6Subnets::new(a, b, 0)
                .map(IpNet::V6)
                .take(MAX_ENTRY_NETS + 1)
                .collect();
            ensure!(nets.len() <= MAX_ENTRY_NETS, Issue::NetworkRange);
            Ok(nets)
        }
        _ => Err(invalid_address()),
    }
}

/// `192.168.*.*` style IPv4 selectors: exactly four octets where `*` only
/// appears as a trailing run of whole octets, with at least one wildcard.
fn wildcard_nets(text: &str) -> Result<Vec<IpNet>> {
    let parts: Vec<&str> = text.split('.').collect();
    if parts.len() != 4 || !parts.contains(&"*") {
        return Err(invalid_address());
    }
    let mut lo = String::with_capacity(15);
    let mut hi = String::with_capacity(15);
    let mut wildcard = false;
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            lo.push('.');
            hi.push('.');
        }
        if *part == "*" {
            wildcard = true;
            lo.push('0');
            hi.push_str("255");
        } else {
            if wildcard {
                return Err(invalid_address());
            }
            lo.push_str(part);
            hi.push_str(part);
        }
    }
    // Parsing the assembled addresses rejects malformed octets for free.
    let start = lo.parse::<Ipv4Addr>().map_err(|_| invalid_address())?;
    let end = hi.parse::<Ipv4Addr>().map_err(|_| invalid_address())?;
    address_range(IpAddr::V4(start), IpAddr::V4(end))
}

/// Expand one `cidrs` entry: strict CIDR, single IP, `a-b` range or trailing
/// IPv4 `*` octets. The stored text stays verbatim; expansion happens here only.
fn address_nets(entry: &str) -> Result<Vec<IpNet>> {
    let text = entry.trim();
    if text.is_empty() {
        return Err(invalid_address());
    }
    if text.contains('/') {
        return text
            .parse::<IpNet>()
            .map(|net| vec![net])
            .map_err(|_| invalid_address());
    }
    if let Some((start, end)) = text.split_once('-') {
        let start = start
            .trim()
            .parse::<IpAddr>()
            .map_err(|_| invalid_address())?;
        let end = end
            .trim()
            .parse::<IpAddr>()
            .map_err(|_| invalid_address())?;
        return address_range(start, end);
    }
    if let Ok(ip) = text.parse::<IpAddr>() {
        return single_net(ip);
    }
    if text.contains('*') {
        return wildcard_nets(text);
    }
    Err(invalid_address())
}

pub(super) struct Normalized {
    pub name: String,
    pub path: String,
    pub domain: Option<String>,
}

impl Normalized {
    pub fn new(query: &FlowQuery<'_>) -> Self {
        let path = normalized_path(
            if query.process_path.is_empty() && query.process_name.contains(['/', '\\']) {
                query.process_name
            } else {
                query.process_path
            },
        );
        let name = if query.process_name.is_empty() {
            &path
        } else {
            query.process_name
        };
        let name = name
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .to_lowercase();
        let domain = query
            .dst_domain
            .map(rootless)
            .filter(|d| valid_domain(d))
            .map(str::to_lowercase);
        Self { name, path, domain }
    }
}

#[derive(Debug)]
pub(super) struct Filters {
    pub processes: Vec<String>,
    pub has_glob: bool,
    domains: Vec<Domain>,
    networks: Vec<IpNet>,
    ports: Vec<RangeInclusive<u16>>,
    any_host: bool,
}

impl Filters {
    pub fn compile(rule: &RoutingRule) -> Result<Self> {
        let mut processes = Vec::with_capacity(rule.processes.len());
        let mut has_glob = false;
        for spec in &rule.processes {
            let pattern = normalized_path(spec.trim());
            ensure!(
                !pattern.is_empty()
                    && !pattern.ends_with('/')
                    && !pattern.chars().any(char::is_control),
                Issue::ProcessPattern
            );
            has_glob |= pattern.contains(['*', '?']);
            processes.push(pattern);
        }
        let ports = rule
            .ports
            .iter()
            .map(|p| port_range(p))
            .collect::<Result<_>>()?;
        let domains = rule
            .domains
            .iter()
            .map(|d| Domain::parse(d))
            .collect::<Result<_>>()?;
        let mut networks = Vec::new();
        for entry in &rule.cidrs {
            let expanded = address_nets(entry)?;
            ensure!(
                networks.len() + expanded.len() <= MAX_RULE_NETS,
                Issue::NetworkRange
            );
            networks.extend(expanded);
        }
        Ok(Self {
            processes,
            has_glob,
            domains,
            networks,
            ports,
            any_host: rule.match_any_host,
        })
    }

    /// Domain patterns, for the host index.
    pub fn domain_patterns(&self) -> &[Domain] {
        &self.domains
    }

    /// Expanded address prefixes, for the host index.
    pub fn networks(&self) -> &[IpNet] {
        &self.networks
    }

    /// Whether a domain *or* an address match is enough.
    pub fn either_host(&self) -> bool {
        self.any_host && !self.domains.is_empty() && !self.networks.is_empty()
    }

    pub fn matches(
        &self,
        proto: TransportProtocol,
        query: &FlowQuery<'_>,
        norm: &Normalized,
    ) -> bool {
        use TransportProtocol::{Any, Quic, Udp};
        if proto != Any && proto != query.protocol && !(proto == Udp && query.protocol == Quic) {
            return false;
        }
        if !self.ports.is_empty() && !self.ports.iter().any(|p| p.contains(&query.dst_port)) {
            return false;
        }
        // Rules without globs have either no process filter or an exact index match.
        if self.has_glob
            && !self.processes.iter().any(|pattern| {
                let value = if pattern.contains('/') {
                    &norm.path
                } else {
                    &norm.name
                };
                !value.is_empty() && glob(pattern, value)
            })
        {
            return false;
        }
        let domain_match = || {
            norm.domain
                .as_deref()
                .is_some_and(|host| self.domains.iter().any(|m| m.matches(host)))
        };
        let ip_match = || {
            query.dst_ip.is_some_and(|ip| {
                self.networks
                    .iter()
                    .any(|net| net.contains(&ip) || net.contains(&ip.to_canonical()))
            })
        };
        if self.any_host && !self.domains.is_empty() && !self.networks.is_empty() {
            return domain_match() || ip_match();
        }
        if !self.domains.is_empty() && !domain_match() {
            return false;
        }
        self.networks.is_empty() || ip_match()
    }
}
