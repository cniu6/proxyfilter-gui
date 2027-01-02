use super::{FlowQuery, RoutingRule, TransportProtocol};
use crate::issue::Issue;
use crate::rulesets::{self, DestSet, SetTerm};
use anyhow::{ensure, Context, Result};
use ipnet::{IpNet, Ipv4Subnets, Ipv6Subnets};
use std::borrow::Cow;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;

#[derive(Debug, Clone, Copy)]
pub(super) struct PortRange {
    start: u16,
    end: u16,
}

impl PortRange {
    #[inline]
    fn contains(self, port: u16) -> bool {
        port >= self.start && port <= self.end
    }
}

fn port(text: &str) -> Result<u16> {
    let text = text.trim();
    ensure!(text.bytes().all(|b| b.is_ascii_digit()), Issue::PortDigits);
    let value: u16 = text.parse().context(Issue::PortRange)?;
    ensure!(value > 0, Issue::ZeroPort);
    Ok(value)
}

fn port_range(spec: &str) -> Result<PortRange> {
    if let Some((a, b)) = spec.split_once('-') {
        let (start, end) = (port(a)?, port(b)?);
        ensure!(start <= end, Issue::ReversedPorts);
        Ok(PortRange { start, end })
    } else {
        let value = port(spec)?;
        Ok(PortRange {
            start: value,
            end: value,
        })
    }
}

#[derive(Debug)]
pub(super) enum Domain {
    Exact(Box<str>),
    Suffix(Box<str>),
    Keyword(Box<str>),
    /// `name.*`: the name followed by one regional ending, such as `.hk` or
    /// `.co.jp`; with `*.` in front, its subdomains too.
    Regional {
        name: Box<str>,
        subdomains: bool,
    },
}

/// Second levels that countries register names under, as in `.co.uk`.
const SECOND_LEVELS: [&str; 9] = ["ac", "co", "com", "edu", "gov", "ne", "net", "or", "org"];

/// What `host` is without its regional ending, in every reading it has: a
/// two-letter country code (`name.hk`), or a second level and a country code
/// (`name.co.jp`). Nothing else counts as an ending, so `name.evil.example`
/// has no reading at all.
pub(super) fn regional_names(host: &str) -> impl Iterator<Item = &str> {
    let one = host.rsplit_once('.').and_then(|(name, country)| {
        (country.len() == 2 && country.bytes().all(|b| b.is_ascii_alphabetic())).then_some(name)
    });
    // One ending only: after `com.*` the second level is already written out.
    let two = one.and_then(|name| {
        let (name, second) = name.rsplit_once('.')?;
        let written = name.rsplit('.').next().unwrap_or(name);
        (SECOND_LEVELS.contains(&second) && !SECOND_LEVELS.contains(&written)).then_some(name)
    });
    one.into_iter().chain(two)
}

/// The name and whether subdomains count, when `text` is a `name.*` pattern.
/// A name ending in a number is the start of an address, not of a domain.
fn regional(text: &str) -> Option<(&str, bool)> {
    let name = text.strip_suffix(".*")?;
    let (name, subdomains) = match name.strip_prefix("*.").or_else(|| name.strip_prefix('.')) {
        Some(name) => (name, true),
        None => (name, false),
    };
    let numbered = name
        .rsplit('.')
        .next()
        .is_some_and(|label| label.bytes().all(|b| b.is_ascii_digit()));
    (valid_domain(name) && !numbered).then_some((name, subdomains))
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
        if let Some((name, subdomains)) = regional(text) {
            Ok(Self::Regional {
                name: name.to_lowercase().into_boxed_str(),
                subdomains,
            })
        } else if let Some(value) = text.strip_prefix("*.").or_else(|| text.strip_prefix('.')) {
            ensure!(valid_domain(value), Issue::DomainSuffix);
            Ok(Self::Suffix(value.to_lowercase().into_boxed_str()))
        } else if let Some(value) = text.strip_prefix('*').and_then(|s| s.strip_suffix('*')) {
            ensure!(
                !value.is_empty()
                    && value
                        .chars()
                        .all(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '_' | '.'))
                    && value.chars().any(char::is_alphanumeric),
                Issue::DomainKeyword
            );
            Ok(Self::Keyword(value.to_lowercase().into_boxed_str()))
        } else {
            ensure!(valid_domain(text), Issue::Domain);
            Ok(Self::Exact(text.to_lowercase().into_boxed_str()))
        }
    }

    #[inline]
    fn matches(&self, host: &str) -> bool {
        match self {
            Self::Exact(value) => host == &**value,
            Self::Suffix(value) => host
                .strip_suffix(&**value)
                .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with('.')),
            Self::Keyword(value) => host.contains(&**value),
            Self::Regional { name, subdomains } => regional_names(host).any(|base| {
                base == &**name
                    || (*subdomains
                        && base
                            .strip_suffix(&**name)
                            .is_some_and(|prefix| prefix.ends_with('.')))
            }),
        }
    }
}

/// The address a set is asked about: the connection's own, or else the one
/// looked up for its name. Written `cidrs` only ever see the connection's.
fn set_address(query: &FlowQuery<'_>, norm: &Normalized<'_>) -> Option<IpAddr> {
    query
        .dst_ip
        .or_else(|| norm.domain.as_deref().and_then(rulesets::resolved::address))
}

pub(super) fn normalized_path(value: &str) -> String {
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
pub(crate) const MAX_RULE_NETS: usize = 4096;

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

/// A set term written among the domains: `geosite:` or `list:`.
fn domain_set(text: &str) -> Option<Option<SetTerm<'_>>> {
    SetTerm::parse(text).map(|term| term.filter(|t| !matches!(t, SetTerm::GeoIp(_))))
}

/// A set term written among the addresses: `geoip:`.
fn address_set(text: &str) -> Option<Option<SetTerm<'_>>> {
    SetTerm::parse(text).map(|term| term.filter(|t| matches!(t, SetTerm::GeoIp(_))))
}

/// A set without data stays a condition, one that nothing meets.
fn read_set(term: Option<SetTerm<'_>>, issue: Issue) -> Result<Arc<DestSet>> {
    Ok(rulesets::lookup(term.context(issue)?).unwrap_or_default())
}

/// Whether one target entry is a valid domain pattern or set on its own.
pub(crate) fn valid_domain_term(text: &str) -> bool {
    match domain_set(text) {
        Some(term) => term.is_some(),
        None => Domain::parse(text).is_ok(),
    }
}

/// Whether one target entry is a valid address, prefix, range or wildcard,
/// returning how many CIDR prefixes it expands into.
pub(crate) fn address_net_count(text: &str) -> Option<usize> {
    match address_set(text) {
        // A set is looked up, not expanded into the rule's prefixes.
        Some(term) => term.map(|_| 0),
        None => address_nets(text).ok().map(|v| v.len()),
    }
}

/// The prefixes a rule's address conditions cover, with ranges and wildcards
/// expanded the way matching does, for engines that hand them to the system.
pub fn rule_networks(rule: &RoutingRule) -> Vec<IpNet> {
    rule.cidrs
        .iter()
        .filter_map(|entry| address_nets(entry).ok())
        .flatten()
        .map(|net| net.trunc())
        .collect()
}

/// Whether one port entry (single or `a-b`) is valid.
pub(crate) fn valid_port_term(text: &str) -> bool {
    port_range(text).is_ok()
}

/// Pick the highest-selectivity 3-byte literal window from an ASCII glob or keyword.
/// Every string matching `pattern` is guaranteed to contain these 3 contiguous bytes.
pub(super) fn best_trigram(pattern: &str) -> Option<[u8; 3]> {
    if !pattern.is_ascii() {
        return None;
    }
    let mut best: Option<(u32, [u8; 3])> = None;
    for seg in pattern.split(['*', '?']) {
        if seg.len() < 3 {
            continue;
        }
        for win in seg.as_bytes().windows(3) {
            let tri = [win[0], win[1], win[2]];
            let score = tri.iter().fold(0u32, |acc, &b| {
                acc + match b {
                    b'0'..=b'9' => 16,
                    b'q' | b'x' | b'z' | b'j' | b'k' | b'v' => 8,
                    b'-' | b'_' => 6,
                    b'.' => 1,
                    _ => 3,
                }
            });
            if best.is_none_or(|(prev, _)| score >= prev) {
                best = Some((score, tri));
            }
        }
    }
    best.map(|(_, tri)| tri)
}

#[inline]
fn cow_lowercase(value: &str) -> Cow<'_, str> {
    let already_lower = if value.is_ascii() {
        !value.bytes().any(|b| b.is_ascii_uppercase())
    } else {
        !value.chars().any(char::is_uppercase)
    };
    if already_lower {
        Cow::Borrowed(value)
    } else {
        Cow::Owned(value.to_lowercase())
    }
}

#[inline]
fn cow_normalized_path(value: &str) -> Cow<'_, str> {
    let already_clean = if value.is_ascii() {
        !value.bytes().any(|b| b.is_ascii_uppercase() || b == b'\\')
    } else {
        !value.contains('\\') && !value.chars().any(char::is_uppercase)
    };
    if already_clean {
        Cow::Borrowed(value)
    } else {
        Cow::Owned(normalized_path(value))
    }
}

pub(super) struct Normalized<'a> {
    pub name: Cow<'a, str>,
    pub path: Cow<'a, str>,
    pub domain: Option<Cow<'a, str>>,
}

impl<'a> Normalized<'a> {
    pub fn new(query: &FlowQuery<'a>) -> Self {
        let raw_path = if query.process_path.is_empty() && query.process_name.contains(['/', '\\'])
        {
            query.process_name
        } else {
            query.process_path
        };
        let path = cow_normalized_path(raw_path);
        let name_source = if query.process_name.is_empty() {
            raw_path
        } else {
            query.process_name
        };
        let raw_name = name_source.rsplit(['/', '\\']).next().unwrap_or_default();
        let name = cow_lowercase(raw_name);
        let domain = query
            .dst_domain
            .map(rootless)
            .filter(|d| valid_domain(d))
            .map(cow_lowercase);
        Self { name, path, domain }
    }
}

#[derive(Debug)]
pub(super) struct Filters {
    pub processes: Box<[Box<str>]>,
    domains: Box<[Domain]>,
    networks: Box<[IpNet]>,
    ports: Box<[PortRange]>,
    /// `geosite:` and `list:` terms; a list may also hold addresses.
    domain_sets: Box<[Arc<DestSet>]>,
    /// `geoip:` terms.
    address_sets: Box<[Arc<DestSet>]>,
    pub has_glob: bool,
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
            processes.push(pattern.into_boxed_str());
        }
        let ports: Vec<PortRange> = rule
            .ports
            .iter()
            .map(|p| port_range(p))
            .collect::<Result<_>>()?;
        let mut domains = Vec::with_capacity(rule.domains.len());
        let mut domain_sets = Vec::new();
        for entry in &rule.domains {
            match domain_set(entry) {
                Some(term) => domain_sets.push(read_set(term, Issue::Domain)?),
                None => domains.push(Domain::parse(entry)?),
            }
        }
        let mut networks = Vec::new();
        let mut address_sets = Vec::new();
        for entry in &rule.cidrs {
            if let Some(term) = address_set(entry) {
                address_sets.push(read_set(term, Issue::Network)?);
                continue;
            }
            let expanded = address_nets(entry)?;
            ensure!(
                networks.len() + expanded.len() <= MAX_RULE_NETS,
                Issue::NetworkRange
            );
            networks.extend(expanded);
        }
        Ok(Self {
            processes: processes.into_boxed_slice(),
            domains: domains.into_boxed_slice(),
            networks: networks.into_boxed_slice(),
            ports: ports.into_boxed_slice(),
            domain_sets: domain_sets.into_boxed_slice(),
            address_sets: address_sets.into_boxed_slice(),
            has_glob,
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

    /// Whether the rule names destinations by domain.
    pub fn has_domains(&self) -> bool {
        !self.domains.is_empty() || !self.domain_sets.is_empty()
    }

    /// Whether the rule names destinations by address.
    fn has_addresses(&self) -> bool {
        !self.networks.is_empty() || !self.address_sets.is_empty()
    }

    /// Whether the destination is looked up in sets, which no index covers.
    pub fn has_sets(&self) -> bool {
        !self.domain_sets.is_empty() || !self.address_sets.is_empty()
    }

    /// Whether a domain *or* an address match is enough.
    pub fn either_host(&self) -> bool {
        self.any_host && self.has_domains() && self.has_addresses()
    }

    fn domain_matches(&self, query: &FlowQuery<'_>, norm: &Normalized<'_>) -> bool {
        let by_name = norm.domain.as_deref().is_some_and(|host| {
            self.domains.iter().any(|m| m.matches(host))
                || self.domain_sets.iter().any(|s| s.matches_host(host))
        });
        // The addresses a subscribed list holds count like its names.
        by_name
            || (self.domain_sets.iter().any(|s| s.has_addresses())
                && set_address(query, norm)
                    .is_some_and(|ip| self.domain_sets.iter().any(|s| s.matches_ip(ip))))
    }

    fn address_matches(&self, query: &FlowQuery<'_>, norm: &Normalized<'_>) -> bool {
        query
            .dst_ip
            .is_some_and(|ip| net_matches_ip(&self.networks, ip))
            || (!self.address_sets.is_empty()
                && set_address(query, norm)
                    .is_some_and(|ip| self.address_sets.iter().any(|s| s.matches_ip(ip))))
    }

    /// Whether a set holds addresses, which a connection by name only meets
    /// once the name has been looked up.
    pub fn looks_up_names(&self) -> bool {
        !self.address_sets.is_empty() || self.domain_sets.iter().any(|s| s.has_addresses())
    }

    /// Everything but the destination address holds, so the address decides.
    pub fn matches_but_address(
        &self,
        rule: &RoutingRule,
        query: &FlowQuery<'_>,
        norm: &Normalized<'_>,
    ) -> bool {
        if !self.meets_transport(rule.protocol, query) {
            return false;
        }
        if !self.any_host
            && self.has_addresses()
            && self.address_sets.is_empty()
            && query.dst_ip.is_none()
        {
            return false;
        }
        if !rule.processes.is_empty() {
            let known: Vec<String> = rule
                .processes
                .iter()
                .map(|p| normalized_path(p.trim()))
                .collect();
            if !process_match(known.iter().map(String::as_str), norm) {
                return false;
            }
        }
        // With both kinds of host condition required, the name must match too,
        // unless the address is what a list among the domains is waiting for.
        self.any_host
            || !self.has_domains()
            || self.domain_sets.iter().any(|s| s.has_addresses())
            || self.domain_matches(query, norm)
    }

    pub fn matches(
        &self,
        proto: TransportProtocol,
        query: &FlowQuery<'_>,
        norm: &Normalized<'_>,
    ) -> bool {
        if !self.meets_transport(proto, query) {
            return false;
        }
        // Rules without globs have either no process filter or an exact index match.
        if self.has_glob && !process_match(self.processes.iter().map(|p| &**p), norm) {
            return false;
        }
        let domain_match = || self.domain_matches(query, norm);
        let ip_match = || self.address_matches(query, norm);
        if self.either_host() {
            return domain_match() || ip_match();
        }
        if self.has_domains() && !domain_match() {
            return false;
        }
        !self.has_addresses() || ip_match()
    }

    /// Whether every condition except the domain holds. `rule` supplies the
    /// exact process names the index took out of `self`.
    pub fn matches_but_domain(
        &self,
        rule: &RoutingRule,
        query: &FlowQuery<'_>,
        norm: &Normalized<'_>,
    ) -> bool {
        if !self.meets_transport(rule.protocol, query) {
            return false;
        }
        if !rule.processes.is_empty() {
            let known: Vec<String> = rule
                .processes
                .iter()
                .map(|p| normalized_path(p.trim()))
                .collect();
            if !process_match(known.iter().map(String::as_str), norm) {
                return false;
            }
        }
        // With both kinds of host condition required, the address must match too.
        self.any_host || !self.has_addresses() || self.address_matches(query, norm)
    }

    fn meets_transport(&self, proto: TransportProtocol, query: &FlowQuery<'_>) -> bool {
        use TransportProtocol::{Any, Quic, Udp};
        (proto == Any || proto == query.protocol || (proto == Udp && query.protocol == Quic))
            && (self.ports.is_empty() || self.ports.iter().any(|p| p.contains(query.dst_port)))
    }
}

#[inline]
fn net_matches_ip(networks: &[IpNet], ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => {
            let plain = IpAddr::V4(v4);
            let mapped = IpAddr::V6(v4.to_ipv6_mapped());
            networks
                .iter()
                .any(|net| net.contains(&plain) || net.contains(&mapped))
        }
        IpAddr::V6(v6) => {
            let plain = IpAddr::V6(v6);
            networks.iter().any(|net| net.contains(&plain))
        }
    }
}

/// Whether a program fits one of a rule's process patterns, as the matcher
/// decides it, for engines that turn rules into filters of the system.
pub fn program_matches(patterns: &[String], name: &str, path: &str) -> bool {
    let norm = Normalized::new(&FlowQuery {
        process_name: name,
        process_path: path,
        dst_domain: None,
        dst_ip: None,
        dst_port: 0,
        protocol: TransportProtocol::Any,
    });
    let patterns: Vec<String> = patterns.iter().map(|p| normalized_path(p.trim())).collect();
    process_match(patterns.iter().map(String::as_str), &norm)
}

/// The process patterns of several rules, made ready once so that many
/// programs can be compared with them.
pub struct ProgramPatterns(Vec<Vec<String>>);

impl ProgramPatterns {
    pub fn new<'a>(rules: impl IntoIterator<Item = &'a [String]>) -> Self {
        let ready = |set: &[String]| set.iter().map(|p| normalized_path(p.trim())).collect();
        Self(rules.into_iter().map(ready).collect())
    }

    /// Which of the sets, by position, name the program.
    pub fn naming<'a>(&'a self, name: &str, path: &str) -> impl Iterator<Item = usize> + 'a {
        let norm = Normalized::new(&FlowQuery {
            process_name: name,
            process_path: path,
            dst_domain: None,
            dst_ip: None,
            dst_port: 0,
            protocol: TransportProtocol::Any,
        });
        let name = norm.name.into_owned();
        let path = norm.path.into_owned();
        self.0.iter().enumerate().filter_map(move |(at, set)| {
            let norm = Normalized {
                name: Cow::Borrowed(&name),
                path: Cow::Borrowed(&path),
                domain: None,
            };
            process_match(set.iter().map(String::as_str), &norm).then_some(at)
        })
    }
}

/// Whether any process pattern fits: patterns with a `/` compare the full
/// path, others the file name.
pub(super) fn process_match<'a>(
    mut patterns: impl Iterator<Item = &'a str>,
    norm: &Normalized<'_>,
) -> bool {
    patterns.any(|pattern| {
        let value: &str = if pattern.contains('/') {
            &norm.path
        } else {
            &norm.name
        };
        !value.is_empty() && glob(pattern, value)
    })
}
