//! Pure-Rust compiler translating `CompiledRuleSnapshot` + `DnsAndLeakConfig`
//! into ordered Windows Filtering Platform (WFP) ALE filter specifications.
//!
//! Kept OS-independent so all compilation, CIDR bitmasking, port-range parsing,
//! and self/loopback safety-permit invariants are verified headlessly in tests.

use super::programs::Program;
use ipnet::IpNet;
use proxyfilter_core::{
    program_matches, rule_networks, rulesets::rule_uses_sets, AutoBypassReason,
    CompiledRuleSnapshot, DnsAndLeakConfig, Ipv6LeakPolicy, QuicFallbackPolicy, RoutingRule,
    RuleAction, TransportProtocol,
};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::Path;

/// Hard upper bound on generated BFE filters per transaction to avoid kernel exhaustion.
pub const MAX_WFP_FILTERS: usize = 512;
/// Weight class of the programs that are exempt from every rule.
const EXEMPT_WEIGHT: u8 = 14;
/// Weight class of the leak guards, above every rule.
const LEAK_WEIGHT: u8 = 13;
/// Weight class of the user's rules.
const RULE_WEIGHT: u8 = 12;
/// Weight class of the default action, below every rule.
const DEFAULT_WEIGHT: u8 = 11;
/// Upper bound on leak-guard filters (QUIC V4/V6 + IPv6 leak guard).
#[allow(dead_code)]
const LEAK_MAX_FILTERS: usize = 3;
/// Upper bound on default-block filters (2 DHCP + 10 local + 4 catch-all block).
const DEFAULT_BLOCK_MAX_FILTERS: usize = 16;
/// Filters kept free for what is added after the rules (covers LEAK + DEFAULT_BLOCK + exempts).
const RESERVED_FILTERS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WfpLayer {
    AleAuthConnectV4,
    AleAuthConnectV6,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WfpAction {
    Permit,
    Block,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WfpProtocol {
    Tcp,
    Udp,
    IcmpV4,
    IcmpV6,
}

impl WfpProtocol {
    pub fn ip_proto(self) -> u8 {
        match self {
            Self::Tcp => 6,
            Self::Udp => 17,
            Self::IcmpV4 => 1,
            Self::IcmpV6 => 58,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WfpCidr {
    V4 { addr: u32, mask: u32 },
    V6 { addr: [u8; 16], prefix: u8 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WfpPortMatch {
    Exact(u16),
    Range(u16, u16),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WfpFilterSpec {
    pub name: String,
    pub layer: WfpLayer,
    pub action: WfpAction,
    /// WFP weight class 0..=15 inside our dedicated sublayer (15 = safety permits).
    pub weight: u8,
    /// Position inside the class: the higher one is decided first, so filters
    /// of an earlier rule beat those of a later one.
    pub order: u32,
    /// Concrete local executable path for `FWPM_CONDITION_ALE_APP_ID`.
    pub app_path: Option<String>,
    pub remote_cidr: Option<WfpCidr>,
    pub remote_port: Option<WfpPortMatch>,
    pub protocol: Option<WfpProtocol>,
}

impl WfpFilterSpec {
    /// The 64-bit weight handed to Windows: the class in the top four bits (as
    /// Windows itself lays out a class weight), the order below it.
    pub fn full_weight(&self) -> u64 {
        (u64::from(self.weight.min(15)) << 60) | u64::from(self.order)
    }
}

#[derive(Debug, Clone, Default)]
pub struct WfpCompileReport {
    pub specs: Vec<WfpFilterSpec>,
    pub skipped_domain_rules: usize,
    /// Process patterns without a full path that no known program fits yet.
    pub unmatched_apps: usize,
    /// Whether the filters depend on which programs run, because a rule names
    /// a program without its path or running proxy cores are exempt.
    pub follows_programs: bool,
    pub truncated: bool,
}

impl WfpCompileReport {
    /// Next to another engine that engine applies the default action, and it
    /// can tell domains apart; blocking everything here would cut off what its
    /// domain rules let through.
    pub fn drop_default_block(&mut self) {
        self.specs.retain(|spec| spec.weight != DEFAULT_WEIGHT);
    }

    /// Next to another engine, drop duplicate hard leak-guard blocks (such as
    /// unconditional IPv6 blocks and port-only UDP:443 blocks) so the primary
    /// data plane enforces them per flow without killing direct IPv6 or
    /// non-QUIC UDP:443 traffic (STUN/DTLS/games).
    pub fn drop_leak_guards(&mut self) {
        self.specs.retain(|spec| spec.weight != LEAK_WEIGHT);
    }
}

pub fn ipv4_prefix_mask(prefix: u8) -> u32 {
    if prefix == 0 {
        0
    } else if prefix >= 32 {
        u32::MAX
    } else {
        !0u32 << (32 - prefix)
    }
}

fn wfp_cidr(net: IpNet) -> WfpCidr {
    match net {
        IpNet::V4(v4) => WfpCidr::V4 {
            addr: u32::from(v4.network()),
            mask: ipv4_prefix_mask(v4.prefix_len()),
        },
        IpNet::V6(v6) => WfpCidr::V6 {
            addr: v6.network().octets(),
            prefix: v6.prefix_len(),
        },
    }
}

pub fn parse_port_spec(raw: &str) -> Option<WfpPortMatch> {
    let trimmed = raw.trim();
    if let Some((a, b)) = trimmed.split_once('-') {
        let lo: u16 = a.trim().parse().ok()?;
        let hi: u16 = b.trim().parse().ok()?;
        if lo == 0 || hi == 0 || lo > hi {
            return None;
        }
        return if lo == hi {
            Some(WfpPortMatch::Exact(lo))
        } else {
            Some(WfpPortMatch::Range(lo, hi))
        };
    }
    let port: u16 = trimmed.parse().ok()?;
    (port != 0).then_some(WfpPortMatch::Exact(port))
}

fn concrete_app_path(pattern: &str) -> Option<String> {
    let trimmed = pattern.trim();
    if trimmed.is_empty() || trimmed.contains('*') || trimmed.contains('?') {
        return None;
    }
    // `FwpmGetAppIdFromFileName0` requires a full filesystem path, not a bare filename.
    // Check Windows drive/UNC syntax explicitly so cross-platform tests agree on Linux.
    let bytes = trimmed.as_bytes();
    let is_drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    let is_unc = trimmed.starts_with(r"\\");
    if is_drive || is_unc || Path::new(trimmed).is_absolute() {
        Some(trimmed.to_owned())
    } else {
        None
    }
}

/// Compile routing block rules and leak-guard policies into WFP ALE filter specs.
///
/// Windows matches a program by its full path only. `programs` are the ones
/// seen running so far; a rule that names a program without its path covers
/// those that fit.
pub fn compile_wfp_specs(
    snapshot: &CompiledRuleSnapshot,
    dns: &DnsAndLeakConfig,
    dns_ip_leak_protection: bool,
    self_exe: Option<&str>,
    programs: &[Program],
    beside_engine: bool,
) -> WfpCompileReport {
    let mut report = WfpCompileReport::default();

    // 1. Highest-priority (weight 15) safety permits: never lock out ourselves or loopback IPC.
    if let Some(exe) = self_exe.filter(|p| !p.trim().is_empty()) {
        for layer in [WfpLayer::AleAuthConnectV4, WfpLayer::AleAuthConnectV6] {
            report.specs.push(WfpFilterSpec {
                name: "ProxyFilterGUI Self Permit".into(),
                layer,
                action: WfpAction::Permit,
                weight: 15,
                order: 0,
                app_path: Some(exe.to_owned()),
                remote_cidr: None,
                remote_port: None,
                protocol: None,
            });
        }
    }
    report.specs.push(WfpFilterSpec {
        name: "ProxyFilterGUI Loopback V4 Permit".into(),
        layer: WfpLayer::AleAuthConnectV4,
        action: WfpAction::Permit,
        weight: 15,
        order: 0,
        app_path: None,
        remote_cidr: Some(WfpCidr::V4 {
            addr: u32::from(Ipv4Addr::new(127, 0, 0, 0)),
            mask: ipv4_prefix_mask(8),
        }),
        remote_port: None,
        protocol: None,
    });
    report.specs.push(WfpFilterSpec {
        name: "ProxyFilterGUI Loopback V6 Permit".into(),
        layer: WfpLayer::AleAuthConnectV6,
        action: WfpAction::Permit,
        weight: 15,
        order: 0,
        app_path: None,
        remote_cidr: Some(WfpCidr::V6 {
            addr: Ipv6Addr::LOCALHOST.octets(),
            prefix: 128,
        }),
        remote_port: None,
        protocol: None,
    });

    // 2. User rules, in evaluation order. A rule that lets traffic through is a
    // permit, so a block further down does not swallow its exception.
    let first = report.specs.len();
    let rules = snapshot.reachable_rules();
    let mut skipped_permits: Vec<SkippedPermit> = Vec::new();
    let mut skipped_permit_blocks_default = false;
    for rule in rules.into_iter().filter(|rule| rule.enabled) {
        for (protocol, action) in actions_of(rule) {
            if requires_domain_matching(rule) {
                report.skipped_domain_rules += 1;
                // Beside another engine that sees the name, leave the traffic to
                // it. Alone, this firewall is the only thing enforcing the
                // blocks below, so they stay.
                if beside_engine && action == WfpAction::Permit {
                    if let Some(skipped) = SkippedPermit::from_rule(rule, protocol) {
                        if protocols_may_overlap(protocol, TransportProtocol::Tcp)
                            || protocols_may_overlap(protocol, TransportProtocol::Udp)
                        {
                            skipped_permit_blocks_default = true;
                        }
                        skipped_permits.push(skipped);
                    }
                }
                continue;
            }
            if action == WfpAction::Block
                && skipped_permits
                    .iter()
                    .any(|p| p.may_overlap_block(rule, protocol))
            {
                continue;
            }
            compile_single_rule(rule, protocol, action, programs, &mut report);
        }
        if report.truncated {
            break;
        }
    }
    let default_block =
        matches!(snapshot.fallback_action(), RuleAction::Block) && !skipped_permit_blocks_default;
    // Permits with no block after them change nothing.
    while !default_block
        && report.specs.len() > first
        && report.specs.last().map(|s| s.action) == Some(WfpAction::Permit)
    {
        report.specs.pop();
    }
    for (index, spec) in report.specs[first..].iter_mut().enumerate() {
        spec.order = (MAX_WFP_FILTERS - index) as u32;
    }

    // 3. Leak-protection policies, above the rules: a permit made for a rule's
    // exception must not open them.
    if dns.quic_policy == QuicFallbackPolicy::DropUdp443ToForceTcp {
        for layer in [WfpLayer::AleAuthConnectV4, WfpLayer::AleAuthConnectV6] {
            push_bounded(
                &mut report,
                WfpFilterSpec {
                    name: "ProxyFilterGUI Block QUIC UDP:443".into(),
                    layer,
                    action: WfpAction::Block,
                    weight: LEAK_WEIGHT,
                    order: 0,
                    app_path: None,
                    remote_cidr: None,
                    remote_port: Some(WfpPortMatch::Exact(443)),
                    protocol: Some(WfpProtocol::Udp),
                },
            );
        }
    }

    if dns_ip_leak_protection && dns.ipv6_policy == Ipv6LeakPolicy::BlockIpv6WhenProxyIsV4 {
        push_bounded(
            &mut report,
            WfpFilterSpec {
                name: "ProxyFilterGUI IPv6 Leak Guard".into(),
                layer: WfpLayer::AleAuthConnectV6,
                action: WfpAction::Block,
                weight: LEAK_WEIGHT,
                order: 0,
                app_path: None,
                remote_cidr: None,
                remote_port: None,
                protocol: None,
            },
        );
    }

    // 4. What the other engines leave alone before asking the rules.
    let mut exempt_truncated = false;
    if report.specs.iter().any(|s| s.action == WfpAction::Block) || default_block {
        exempt_truncated = push_exempt_programs(dns, programs, &mut report);
    }
    if default_block {
        if exempt_truncated {
            report.truncated = true;
        } else {
            push_default_block(dns, &mut report);
        }
    }

    report
}

/// Running proxy cores, and the system resolver's own queries, keep their way
/// out: cutting them off would cut off everything that goes through them.
/// Returns `true` if any exempt filter was dropped due to budget exhaustion.
fn push_exempt_programs(
    dns: &DnsAndLeakConfig,
    programs: &[Program],
    report: &mut WfpCompileReport,
) -> bool {
    let mut truncated = false;
    report.follows_programs |= dns.auto_exempt_proxy_cores || dns.prevent_dnscache_loop;
    for program in programs {
        let port = match dns.check_auto_bypass(&program.name, &program.path, 53) {
            Some(AutoBypassReason::ProxyCore) => None,
            Some(AutoBypassReason::DnsCacheLoop) => Some(WfpPortMatch::Exact(53)),
            _ => continue,
        };
        for layer in [WfpLayer::AleAuthConnectV4, WfpLayer::AleAuthConnectV6] {
            let before = report.specs.len();
            push_bounded(
                report,
                WfpFilterSpec {
                    name: format!("ProxyFilterGUI Exempt: {}", program.name),
                    layer,
                    action: WfpAction::Permit,
                    weight: EXEMPT_WEIGHT,
                    order: 0,
                    app_path: Some(program.path.clone()),
                    remote_cidr: None,
                    remote_port: port,
                    protocol: None,
                },
            );
            if report.specs.len() == before {
                truncated = true;
            }
        }
    }
    truncated
}

/// The default action "block". Like the other engines it covers TCP and UDP;
/// ICMP keeps working, which IPv6 needs to find its neighbours.
fn push_default_block(dns: &DnsAndLeakConfig, report: &mut WfpCompileReport) {
    let needed = if dns.bypass_lan_multicast {
        DEFAULT_BLOCK_MAX_FILTERS
    } else {
        6
    };
    if report.specs.len() + needed > MAX_WFP_FILTERS {
        report.truncated = true;
        return;
    }
    let mut add = |name: &str, layer, action, order, remote_cidr, remote_port, protocol| {
        push_bounded(
            report,
            WfpFilterSpec {
                name: format!("ProxyFilterGUI Default: {name}"),
                layer,
                action,
                weight: DEFAULT_WEIGHT,
                order,
                app_path: None,
                remote_cidr,
                remote_port,
                protocol: Some(protocol),
            },
        );
    };
    let (v4, v6) = (WfpLayer::AleAuthConnectV4, WfpLayer::AleAuthConnectV6);
    // Renewing the address lease; losing it would take the whole network down.
    for (layer, port) in [(v4, 67), (v6, 547)] {
        let port = Some(WfpPortMatch::Exact(port));
        let udp = WfpProtocol::Udp;
        add("DHCP", layer, WfpAction::Permit, 1, None, port, udp);
    }
    if dns.bypass_lan_multicast {
        for net in [
            "224.0.0.0/4",
            "255.255.255.255/32",
            "169.254.0.0/16",
            "ff00::/8",
            "fe80::/10",
        ] {
            let net: IpNet = net.parse().expect("constant network");
            let layer = if net.addr().is_ipv4() { v4 } else { v6 };
            let cidr = Some(wfp_cidr(net));
            for protocol in [WfpProtocol::Tcp, WfpProtocol::Udp] {
                add("local", layer, WfpAction::Permit, 1, cidr, None, protocol);
            }
        }
    }
    for layer in [v4, v6] {
        for protocol in [WfpProtocol::Tcp, WfpProtocol::Udp] {
            add("block", layer, WfpAction::Block, 0, None, None, protocol);
        }
    }
}

fn verdict(action: &RuleAction) -> WfpAction {
    match action {
        RuleAction::Block => WfpAction::Block,
        _ => WfpAction::Permit,
    }
}

/// What a rule does per protocol, with its separate UDP action applied.
fn actions_of(rule: &RoutingRule) -> Vec<(TransportProtocol, WfpAction)> {
    let main = verdict(&rule.action);
    let udp = rule.udp_action.as_ref().map_or(main, verdict);
    match rule.protocol {
        TransportProtocol::Udp | TransportProtocol::Quic => vec![(rule.protocol, udp)],
        TransportProtocol::Any if udp != main => vec![
            (TransportProtocol::Tcp, main),
            (TransportProtocol::Udp, udp),
        ],
        other => vec![(other, main)],
    }
}

fn rule_protocol_for_layer(proto: TransportProtocol, layer: WfpLayer) -> Option<WfpProtocol> {
    match proto {
        TransportProtocol::Tcp => Some(WfpProtocol::Tcp),
        TransportProtocol::Udp | TransportProtocol::Quic => Some(WfpProtocol::Udp),
        TransportProtocol::Icmp => Some(match layer {
            WfpLayer::AleAuthConnectV4 => WfpProtocol::IcmpV4,
            WfpLayer::AleAuthConnectV6 => WfpProtocol::IcmpV6,
        }),
        TransportProtocol::Any => None,
    }
}

fn push_bounded(report: &mut WfpCompileReport, spec: WfpFilterSpec) {
    let room = match spec.weight {
        RULE_WEIGHT => MAX_WFP_FILTERS - RESERVED_FILTERS,
        LEAK_WEIGHT | EXEMPT_WEIGHT => MAX_WFP_FILTERS - DEFAULT_BLOCK_MAX_FILTERS,
        _ => MAX_WFP_FILTERS,
    };
    if report.specs.len() >= room {
        report.truncated = true;
        return;
    }
    report.specs.push(spec);
}

fn requires_domain_matching(rule: &RoutingRule) -> bool {
    // Rules requiring domain matching (including domain+CIDR AND rules, and
    // match_any_host rules with no CIDRs to constrain ALE filtering) cannot be
    // enforced safely at WFP ALE without DNS mapping; skipping avoids over-blocking.
    rule_uses_sets(rule)
        || (!rule.domains.is_empty() && (!rule.match_any_host || rule.cidrs.is_empty()))
}

fn port_bounds(port: WfpPortMatch) -> (u16, u16) {
    match port {
        WfpPortMatch::Exact(p) => (p, p),
        WfpPortMatch::Range(lo, hi) => (lo, hi),
    }
}

fn norm_protocol(proto: TransportProtocol) -> TransportProtocol {
    match proto {
        TransportProtocol::Quic => TransportProtocol::Udp,
        other => other,
    }
}

fn protocols_may_overlap(a: TransportProtocol, b: TransportProtocol) -> bool {
    match (norm_protocol(a), norm_protocol(b)) {
        (TransportProtocol::Any, _) | (_, TransportProtocol::Any) => true,
        (lhs, rhs) => lhs == rhs,
    }
}

fn has_wildcards(pattern: &str) -> bool {
    pattern.contains('*') || pattern.contains('?')
}

fn file_basename(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

fn process_sets_may_overlap(a: &[String], b: &[String]) -> bool {
    if a.is_empty() || b.is_empty() {
        return true;
    }
    for pa in a {
        for pb in b {
            match (concrete_app_path(pa), concrete_app_path(pb)) {
                (Some(fa), Some(fb)) => {
                    if fa.eq_ignore_ascii_case(&fb) {
                        return true;
                    }
                }
                (Some(fa), None) => {
                    if program_matches(std::slice::from_ref(pb), file_basename(&fa), &fa) {
                        return true;
                    }
                }
                (None, Some(fb)) => {
                    if program_matches(std::slice::from_ref(pa), file_basename(&fb), &fb) {
                        return true;
                    }
                }
                (None, None) => {
                    let wa = has_wildcards(pa);
                    let wb = has_wildcards(pb);
                    if !wa && !wb {
                        if pa.eq_ignore_ascii_case(pb) {
                            return true;
                        }
                    } else if wa && !wb {
                        if program_matches(std::slice::from_ref(pa), pb, pb) {
                            return true;
                        }
                    } else if !wa && wb {
                        if program_matches(std::slice::from_ref(pb), pa, pa) {
                            return true;
                        }
                    } else {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn cidrs_may_overlap(a: &[IpNet], b: &[IpNet]) -> bool {
    if a.is_empty() || b.is_empty() {
        return true;
    }
    a.iter().any(|na| {
        b.iter().any(|nb| match (na, nb) {
            (IpNet::V4(va), IpNet::V4(vb)) => {
                va.contains(&vb.network()) || vb.contains(&va.network())
            }
            (IpNet::V6(va), IpNet::V6(vb)) => {
                va.contains(&vb.network()) || vb.contains(&va.network())
            }
            _ => false,
        })
    })
}

fn ports_may_overlap(a: &[WfpPortMatch], b: &[WfpPortMatch]) -> bool {
    if a.is_empty() || b.is_empty() {
        return true;
    }
    a.iter().any(|&pa| {
        let (alo, ahi) = port_bounds(pa);
        b.iter().any(|&pb| {
            let (blo, bhi) = port_bounds(pb);
            alo <= bhi && blo <= ahi
        })
    })
}

fn rule_effective_ports(
    rule: &RoutingRule,
    protocol: TransportProtocol,
) -> Option<Vec<WfpPortMatch>> {
    if protocol == TransportProtocol::Quic && rule.ports.is_empty() {
        return Some(vec![WfpPortMatch::Exact(443)]);
    }
    if rule.ports.is_empty() {
        return Some(Vec::new());
    }
    let parsed: Vec<_> = rule
        .ports
        .iter()
        .filter_map(|p| parse_port_spec(p))
        .collect();
    (!parsed.is_empty()).then_some(parsed)
}

/// A higher-priority `Permit` rule skipped because WFP ALE cannot match domains.
struct SkippedPermit {
    protocol: TransportProtocol,
    processes: Vec<String>,
    cidrs: Vec<IpNet>,
    ports: Vec<WfpPortMatch>,
}

impl SkippedPermit {
    fn from_rule(rule: &RoutingRule, protocol: TransportProtocol) -> Option<Self> {
        // A set can hold any address, so the exception is not narrowed.
        let cidrs = if rule.cidrs.is_empty() || rule_uses_sets(rule) {
            Vec::new()
        } else {
            let parsed = rule_networks(rule);
            if parsed.is_empty() {
                return None;
            }
            parsed
        };
        let ports = rule_effective_ports(rule, protocol)?;
        Some(Self {
            protocol,
            processes: rule.processes.clone(),
            cidrs,
            ports,
        })
    }

    fn may_overlap_block(&self, rule: &RoutingRule, protocol: TransportProtocol) -> bool {
        if !protocols_may_overlap(self.protocol, protocol) {
            return false;
        }
        if !process_sets_may_overlap(&self.processes, &rule.processes) {
            return false;
        }
        let block_cidrs = if rule.cidrs.is_empty() {
            Vec::new()
        } else {
            rule_networks(rule)
        };
        if !rule.cidrs.is_empty() && block_cidrs.is_empty() {
            return false;
        }
        if !cidrs_may_overlap(&self.cidrs, &block_cidrs) {
            return false;
        }
        let Some(block_ports) = rule_effective_ports(rule, protocol) else {
            return false;
        };
        ports_may_overlap(&self.ports, &block_ports)
    }
}

fn compile_single_rule(
    rule: &RoutingRule,
    protocol: TransportProtocol,
    action: WfpAction,
    programs: &[Program],
    report: &mut WfpCompileReport,
) {
    if requires_domain_matching(rule) {
        report.skipped_domain_rules += 1;
        return;
    }
    if rule.match_any_host && !rule.domains.is_empty() {
        // Only the CIDR portion can be compiled at WFP ALE; record the skipped domain match.
        report.skipped_domain_rules += 1;
    }

    let mut apps: Vec<Option<String>> = Vec::new();
    if rule.processes.is_empty() {
        apps.push(None);
    } else {
        for p in &rule.processes {
            if let Some(full) = concrete_app_path(p) {
                apps.push(Some(full));
                continue;
            }
            report.follows_programs = true;
            let known = apps.len();
            for program in programs {
                if program_matches(std::slice::from_ref(p), &program.name, &program.path) {
                    apps.push(Some(program.path.clone()));
                }
            }
            report.unmatched_apps += usize::from(apps.len() == known);
        }
        apps.sort_unstable_by_key(|a| a.as_deref().map(str::to_ascii_lowercase));
        apps.dedup_by(|a, b| match (a.as_deref(), b.as_deref()) {
            (Some(x), Some(y)) => x.eq_ignore_ascii_case(y),
            (None, None) => true,
            _ => false,
        });
        if apps.is_empty() {
            return;
        }
    }

    let cidrs: Vec<Option<WfpCidr>> = if rule.cidrs.is_empty() {
        vec![None]
    } else {
        let parsed: Vec<_> = rule_networks(rule)
            .into_iter()
            .map(|net| Some(wfp_cidr(net)))
            .collect();
        if parsed.is_empty() {
            return;
        }
        parsed
    };

    let ports: Vec<Option<WfpPortMatch>> =
        if protocol == TransportProtocol::Quic && rule.ports.is_empty() {
            vec![Some(WfpPortMatch::Exact(443))]
        } else if rule.ports.is_empty() {
            vec![None]
        } else {
            let parsed: Vec<_> = rule
                .ports
                .iter()
                .filter_map(|p| parse_port_spec(p))
                .map(Some)
                .collect();
            if parsed.is_empty() {
                return;
            }
            parsed
        };

    for app in &apps {
        for cidr in &cidrs {
            let layers: &[WfpLayer] = match cidr {
                Some(WfpCidr::V4 { .. }) => &[WfpLayer::AleAuthConnectV4],
                Some(WfpCidr::V6 { .. }) => &[WfpLayer::AleAuthConnectV6],
                None => &[WfpLayer::AleAuthConnectV4, WfpLayer::AleAuthConnectV6],
            };
            for &layer in layers {
                let layer_protocol = rule_protocol_for_layer(protocol, layer);
                for &port in &ports {
                    push_bounded(
                        report,
                        WfpFilterSpec {
                            name: format!("ProxyFilterGUI Rule: {}", rule.name),
                            layer,
                            action,
                            weight: RULE_WEIGHT,
                            order: 0,
                            app_path: app.clone(),
                            remote_cidr: *cidr,
                            remote_port: port,
                            protocol: layer_protocol,
                        },
                    );
                    if report.truncated {
                        return;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiles_safety_permits_block_rules_and_leak_guards() {
        let rules = vec![
            RoutingRule {
                id: "r1".into(),
                name: "Block Telemetry CIDR".into(),
                enabled: true,
                cidrs: vec!["203.0.113.0/24".into(), "2001:db8::/32".into()],
                ports: vec!["443".into(), "8000-8080".into()],
                protocol: TransportProtocol::Tcp,
                action: RuleAction::Block,
                ..Default::default()
            },
            RoutingRule {
                id: "r2".into(),
                name: "Block Domain Only".into(),
                enabled: true,
                domains: vec!["ads.example.com".into()],
                action: RuleAction::Block,
                ..Default::default()
            },
            RoutingRule {
                id: "r3".into(),
                name: "Block Concrete App".into(),
                enabled: true,
                processes: vec![r"C:\Program Files\Demo\demo.exe".into(), "wild*.exe".into()],
                action: RuleAction::Block,
                ..Default::default()
            },
        ];
        let snap = CompiledRuleSnapshot::compile(1, rules, vec![], RuleAction::Direct);
        let dns = DnsAndLeakConfig {
            quic_policy: QuicFallbackPolicy::DropUdp443ToForceTcp,
            ipv6_policy: Ipv6LeakPolicy::BlockIpv6WhenProxyIsV4,
            ..Default::default()
        };

        let report = compile_wfp_specs(
            &snap,
            &dns,
            true,
            Some(r"C:\App\proxyfilter.exe"),
            &[],
            false,
        );
        assert_eq!(report.skipped_domain_rules, 1);
        assert_eq!(report.unmatched_apps, 1);
        assert!(!report.truncated);

        // Safety permits: 2 self-EXE + 2 loopback = 4 weight-15 permits.
        let permits: Vec<_> = report
            .specs
            .iter()
            .filter(|s| s.action == WfpAction::Permit && s.weight == 15)
            .collect();
        assert_eq!(permits.len(), 4);

        // Rule r1: 2 CIDRs x 2 ports = 4 block specs.
        let cidr_blocks = report
            .specs
            .iter()
            .filter(|s| s.name.contains("Block Telemetry CIDR"))
            .count();
        assert_eq!(cidr_blocks, 4);

        // Rule r3: 1 concrete app across V4 + V6 = 2 block specs.
        let app_blocks = report
            .specs
            .iter()
            .filter(|s| s.app_path.as_deref() == Some(r"C:\Program Files\Demo\demo.exe"))
            .count();
        assert_eq!(app_blocks, 2);

        // Leak guards: 2 UDP:443 + 1 IPv6 block.
        assert!(report
            .specs
            .iter()
            .any(|s| s.remote_port == Some(WfpPortMatch::Exact(443))
                && s.protocol == Some(WfpProtocol::Udp)));
        assert!(report
            .specs
            .iter()
            .any(|s| s.name.contains("IPv6 Leak Guard") && s.layer == WfpLayer::AleAuthConnectV6));
    }

    #[test]
    fn cidr_and_port_parsers_handle_edge_cases() {
        assert_eq!(ipv4_prefix_mask(0), 0);
        assert_eq!(ipv4_prefix_mask(24), 0xFFFF_FF00);
        assert_eq!(ipv4_prefix_mask(32), u32::MAX);
        assert_eq!(parse_port_spec("443"), Some(WfpPortMatch::Exact(443)));
        assert_eq!(parse_port_spec("80-80"), Some(WfpPortMatch::Exact(80)));
        assert_eq!(
            parse_port_spec("1000-2000"),
            Some(WfpPortMatch::Range(1000, 2000))
        );
        assert_eq!(parse_port_spec("0"), None);
        assert_eq!(parse_port_spec("2000-1000"), None);
    }

    #[test]
    fn icmp_block_rule_emits_icmp_protocol_and_never_wildcard() {
        let rules = vec![RoutingRule {
            id: "r-icmp".into(),
            name: "Block ICMP".into(),
            enabled: true,
            protocol: TransportProtocol::Icmp,
            action: RuleAction::Block,
            ..Default::default()
        }];
        let snap = CompiledRuleSnapshot::compile(1, rules, vec![], RuleAction::Direct);
        let report = compile_wfp_specs(&snap, &DnsAndLeakConfig::default(), true, None, &[], false);
        let icmp_specs: Vec<_> = report
            .specs
            .iter()
            .filter(|s| s.name.contains("Block ICMP"))
            .collect();
        assert_eq!(icmp_specs.len(), 2);
        assert!(icmp_specs.iter().any(|s| {
            s.layer == WfpLayer::AleAuthConnectV4 && s.protocol == Some(WfpProtocol::IcmpV4)
        }));
        assert!(icmp_specs.iter().any(|s| {
            s.layer == WfpLayer::AleAuthConnectV6 && s.protocol == Some(WfpProtocol::IcmpV6)
        }));
        assert!(icmp_specs.iter().all(|s| s.protocol.is_some()));
    }

    #[test]
    fn leak_guard_domain_and_quic_and_udp_override_behave_safely() {
        let dns = DnsAndLeakConfig {
            ipv6_policy: Ipv6LeakPolicy::BlockIpv6WhenProxyIsV4,
            ..Default::default()
        };
        let rules = vec![
            RoutingRule {
                id: "mixed".into(),
                name: "DomainAndCidr".into(),
                enabled: true,
                domains: vec!["example.com".into()],
                cidrs: vec!["1.2.3.0/24".into()],
                action: RuleAction::Block,
                ..Default::default()
            },
            RoutingRule {
                id: "quic".into(),
                name: "BlockQuic".into(),
                enabled: true,
                protocol: TransportProtocol::Quic,
                action: RuleAction::Block,
                ..Default::default()
            },
            RoutingRule {
                id: "udp-direct".into(),
                name: "BlockTcpKeepUdp".into(),
                enabled: true,
                protocol: TransportProtocol::Any,
                action: RuleAction::Block,
                udp_action: Some(RuleAction::Direct),
                udp_egress: None,
                ..Default::default()
            },
        ];
        let snap = CompiledRuleSnapshot::compile(1, rules, vec![], RuleAction::Direct);
        let report = compile_wfp_specs(&snap, &dns, false, None, &[], false);
        assert!(!report
            .specs
            .iter()
            .any(|s| s.name.contains("IPv6 Leak Guard")));
        assert_eq!(report.skipped_domain_rules, 1);
        assert!(!report
            .specs
            .iter()
            .any(|s| s.name.contains("DomainAndCidr")));
        let quic_specs: Vec<_> = report
            .specs
            .iter()
            .filter(|s| s.name.contains("BlockQuic"))
            .collect();
        assert_eq!(quic_specs.len(), 2);
        assert!(quic_specs
            .iter()
            .all(|s| s.remote_port == Some(WfpPortMatch::Exact(443))
                && s.protocol == Some(WfpProtocol::Udp)));
        let udp_override: Vec<_> = report
            .specs
            .iter()
            .filter(|s| s.name.contains("BlockTcpKeepUdp"))
            .collect();
        assert_eq!(udp_override.len(), 2);
        assert!(udp_override
            .iter()
            .all(|s| s.protocol == Some(WfpProtocol::Tcp)));
    }

    #[test]
    fn match_any_host_with_domains_and_no_cidrs_never_emits_wildcard_block() {
        let rule = RoutingRule {
            id: "bad-or".into(),
            name: "DomainOnlyOr".into(),
            enabled: true,
            priority: 100,
            domains: vec!["blocked.example".into()],
            cidrs: vec![],
            match_any_host: true,
            action: RuleAction::Block,
            ..Default::default()
        };
        let mut report = WfpCompileReport::default();
        compile_single_rule(
            &rule,
            TransportProtocol::Any,
            WfpAction::Block,
            &[],
            &mut report,
        );
        assert_eq!(report.skipped_domain_rules, 1);
        assert!(
            report.specs.is_empty(),
            "must never emit a wildcard block filter"
        );
    }

    fn block(name: &str) -> RoutingRule {
        RoutingRule {
            id: name.into(),
            name: name.into(),
            enabled: true,
            action: RuleAction::Block,
            ..Default::default()
        }
    }

    fn rule_specs(rules: Vec<RoutingRule>) -> Vec<WfpFilterSpec> {
        let snap = CompiledRuleSnapshot::compile(1, rules, vec![], RuleAction::Direct);
        compile_wfp_specs(&snap, &DnsAndLeakConfig::default(), false, None, &[], false)
            .specs
            .into_iter()
            .filter(|s| s.weight == RULE_WEIGHT)
            .collect()
    }

    #[test]
    fn ranges_and_wildcards_are_blocked_like_the_rule_matches_them() {
        let nets = |entry: &str| {
            rule_specs(vec![RoutingRule {
                cidrs: vec![entry.into()],
                ..block("net")
            }])
            .into_iter()
            .map(|s| s.remote_cidr.unwrap())
            .collect::<Vec<_>>()
        };
        let v4 = |ip: [u8; 4], len| WfpCidr::V4 {
            addr: u32::from(Ipv4Addr::from(ip)),
            mask: ipv4_prefix_mask(len),
        };
        assert_eq!(nets("192.168.*.*"), [v4([192, 168, 0, 0], 16)]);
        assert_eq!(nets("10.0.0.9"), [v4([10, 0, 0, 9], 32)]);
        assert_eq!(
            nets("10.0.0.4-10.0.0.8"),
            [v4([10, 0, 0, 4], 30), v4([10, 0, 0, 8], 32)]
        );
    }

    #[test]
    fn an_exception_above_a_block_is_decided_first() {
        let office = RoutingRule {
            cidrs: vec!["10.1.0.0/16".into()],
            action: RuleAction::Direct,
            ..block("office")
        };
        let wide = RoutingRule {
            cidrs: vec!["10.0.0.0/8".into()],
            ..block("wide")
        };
        let after = RoutingRule {
            action: RuleAction::Direct,
            ..block("after")
        };
        let specs = rule_specs(vec![office, wide, after]);
        let seen: Vec<_> = specs.iter().map(|s| (s.name.as_str(), s.action)).collect();
        assert_eq!(
            seen,
            [
                ("ProxyFilterGUI Rule: office", WfpAction::Permit),
                ("ProxyFilterGUI Rule: wide", WfpAction::Block),
            ]
        );
        assert!(specs[0].full_weight() > specs[1].full_weight());
        assert_eq!(specs[0].full_weight() >> 60, u64::from(RULE_WEIGHT));
    }

    #[test]
    fn a_rule_that_only_blocks_udp_keeps_tcp_open_against_later_blocks() {
        let mixed = RoutingRule {
            ports: vec!["443".into()],
            action: RuleAction::Direct,
            udp_action: Some(RuleAction::Block),
            udp_egress: None,
            ..block("mixed")
        };
        let specs = rule_specs(vec![mixed, block("all")]);
        let mixed: Vec<_> = specs
            .iter()
            .filter(|s| s.name.ends_with("mixed") && s.layer == WfpLayer::AleAuthConnectV4)
            .map(|s| (s.protocol, s.action))
            .collect();
        assert_eq!(
            mixed,
            [
                (Some(WfpProtocol::Tcp), WfpAction::Permit),
                (Some(WfpProtocol::Udp), WfpAction::Block),
            ]
        );
    }

    #[test]
    fn a_permit_rule_never_opens_a_leak_guard() {
        let all = RoutingRule {
            action: RuleAction::Direct,
            ..block("all")
        };
        let snap =
            CompiledRuleSnapshot::compile(1, vec![all, block("b")], vec![], RuleAction::Direct);
        let dns = DnsAndLeakConfig {
            quic_policy: QuicFallbackPolicy::DropUdp443ToForceTcp,
            ..Default::default()
        };
        let specs = compile_wfp_specs(&snap, &dns, false, None, &[], false).specs;
        let of = |name: &str| {
            let spec = specs.iter().find(|s| s.name.contains(name)).unwrap();
            spec.full_weight()
        };
        assert!(of("Block QUIC") > of("Rule: all"));
    }

    fn program(path: &str) -> Program {
        Program {
            name: path.rsplit('\\').next().unwrap().into(),
            path: path.into(),
        }
    }

    fn specs_with(
        rules: Vec<RoutingRule>,
        default: RuleAction,
        dns: &DnsAndLeakConfig,
    ) -> WfpCompileReport {
        let programs = [
            program(r"C:\Games\Game.exe"),
            program(r"D:\Old\game.exe"),
            program(r"C:\Tools\xray.exe"),
            program(r"C:\Windows\System32\svchost.exe"),
        ];
        let snap = CompiledRuleSnapshot::compile(1, rules, vec![], default);
        compile_wfp_specs(&snap, dns, false, None, &programs, false)
    }

    #[test]
    fn a_rule_that_only_names_a_program_covers_every_copy_seen_running() {
        let rule = RoutingRule {
            processes: vec!["game.exe".into(), "never-seen.exe".into()],
            ..block("game")
        };
        let report = specs_with(vec![rule], RuleAction::Direct, &DnsAndLeakConfig::default());
        let mut paths: Vec<_> = report
            .specs
            .iter()
            .filter(|s| s.name.ends_with("game") && s.layer == WfpLayer::AleAuthConnectV4)
            .map(|s| s.app_path.as_deref().unwrap())
            .collect();
        paths.sort_unstable();
        assert_eq!(paths, [r"C:\Games\Game.exe", r"D:\Old\game.exe"]);
        assert_eq!(report.unmatched_apps, 1);
        assert!(report.follows_programs);
    }

    #[test]
    fn a_program_name_nothing_fits_never_blocks_everything() {
        let rule = RoutingRule {
            processes: vec!["never-seen.exe".into()],
            ..block("game")
        };
        let report = specs_with(vec![rule], RuleAction::Direct, &DnsAndLeakConfig::default());
        assert!(!report.specs.iter().any(|s| s.action == WfpAction::Block));
    }

    #[test]
    fn a_blocking_default_stays_below_rules_and_keeps_the_network_alive() {
        let open = RoutingRule {
            ports: vec!["443".into()],
            action: RuleAction::Direct,
            ..block("web")
        };
        let report = specs_with(vec![open], RuleAction::Block, &DnsAndLeakConfig::default());
        let weight = |name: &str| {
            let spec = report.specs.iter().find(|s| s.name.ends_with(name));
            spec.unwrap_or_else(|| panic!("no filter {name}"))
                .full_weight()
        };
        assert!(weight("Rule: web") > weight("Default: block"));
        assert!(weight("Default: DHCP") > weight("Default: block"));
        assert!(weight("Default: local") > weight("Default: block"));
        assert!(weight("Exempt: xray.exe") > weight("Rule: web"));
        let blocks: Vec<_> = report
            .specs
            .iter()
            .filter(|s| s.action == WfpAction::Block)
            .map(|s| (s.layer, s.protocol))
            .collect();
        assert_eq!(blocks.len(), 4);
        assert!(blocks
            .iter()
            .all(|(_, protocol)| matches!(protocol, Some(WfpProtocol::Tcp | WfpProtocol::Udp))));
        let dns_only = report.specs.iter().find(|s| s.name.contains("svchost.exe"));
        assert_eq!(dns_only.unwrap().remote_port, Some(WfpPortMatch::Exact(53)));
    }

    #[test]
    fn nothing_is_exempt_when_nothing_is_blocked() {
        let report = specs_with(vec![], RuleAction::Direct, &DnsAndLeakConfig::default());
        assert!(report.specs.iter().all(|s| s.weight == 15));
    }

    #[test]
    fn filters_follow_rule_priority_and_not_the_order_in_the_file() {
        let wide = RoutingRule {
            priority: 10,
            cidrs: vec!["10.0.0.0/8".into()],
            ..block("wide")
        };
        let office = RoutingRule {
            priority: 90,
            cidrs: vec!["10.1.0.0/16".into()],
            action: RuleAction::Direct,
            ..block("office")
        };
        let specs = rule_specs(vec![wide, office]);
        let names: Vec<_> = specs.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            ["ProxyFilterGUI Rule: office", "ProxyFilterGUI Rule: wide"]
        );
    }

    #[test]
    fn a_huge_rule_leaves_room_for_the_default_block() {
        let huge = RoutingRule {
            cidrs: (0..4000u32)
                .map(|n| Ipv4Addr::from(n << 9).to_string())
                .collect(),
            ..block("huge")
        };
        let report = specs_with(vec![huge], RuleAction::Block, &DnsAndLeakConfig::default());
        assert!(report.truncated);
        assert!(report.specs.len() <= MAX_WFP_FILTERS);
        assert!(report
            .specs
            .iter()
            .any(|s| s.name.ends_with("Default: block")));
    }

    #[test]
    fn companion_mode_drops_default_and_leak_guard_blocks() {
        let dns = DnsAndLeakConfig {
            quic_policy: QuicFallbackPolicy::DropUdp443ToForceTcp,
            ipv6_policy: Ipv6LeakPolicy::BlockIpv6WhenProxyIsV4,
            ..Default::default()
        };
        let rule = RoutingRule {
            cidrs: vec!["203.0.113.0/24".into()],
            ..block("explicit")
        };
        let snap = CompiledRuleSnapshot::compile(1, vec![rule], vec![], RuleAction::Block);
        let mut report = compile_wfp_specs(&snap, &dns, true, None, &[], false);
        assert!(report.specs.iter().any(|s| s.weight == DEFAULT_WEIGHT));
        assert!(report.specs.iter().any(|s| s.weight == LEAK_WEIGHT));

        report.drop_default_block();
        report.drop_leak_guards();
        assert!(!report.specs.iter().any(|s| s.weight == DEFAULT_WEIGHT));
        assert!(!report.specs.iter().any(|s| s.weight == LEAK_WEIGHT));
        assert!(report
            .specs
            .iter()
            .any(|s| s.name.ends_with("explicit") && s.action == WfpAction::Block));
    }

    #[test]
    fn beside_an_engine_a_skipped_domain_permit_suppresses_overlapping_blocks() {
        let permit_domain = RoutingRule {
            id: "allow-dom".into(),
            name: "Allow Domain".into(),
            enabled: true,
            priority: 100,
            domains: vec!["allowed.example".into()],
            action: RuleAction::Direct,
            ..Default::default()
        };
        let broad_block = RoutingRule {
            priority: 50,
            cidrs: vec!["0.0.0.0/0".into()],
            ..block("broad-block")
        };
        let snap = CompiledRuleSnapshot::compile(
            1,
            vec![permit_domain, broad_block],
            vec![],
            RuleAction::Block,
        );
        let report = compile_wfp_specs(&snap, &DnsAndLeakConfig::default(), false, None, &[], true);
        assert_eq!(report.skipped_domain_rules, 1);
        assert!(
            !report.specs.iter().any(|s| s.action == WfpAction::Block),
            "must not emit broad or default block beneath a skipped domain permit: {:?}",
            report.specs
        );

        // With nothing else running, the firewall is all that enforces the
        // blocks: a rule it cannot read must not open them.
        let alone = compile_wfp_specs(&snap, &DnsAndLeakConfig::default(), false, None, &[], false);
        assert!(alone.specs.iter().any(|s| s.name.ends_with("broad-block")));
        assert!(alone
            .specs
            .iter()
            .any(|s| s.name.ends_with("Default: block")));

        // Disjoint protocol/process blocks remain active.
        let p1 = proxyfilter_core::ProxyNode {
            ipsec_psk: None,
            id: "p1".into(),
            name: "p1".into(),
            protocol: proxyfilter_core::ProxyProtocol::Socks5,
            host: "127.0.0.1".into(),
            port: 1080,
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            supports_udp: true,
            bind_nic_id: None,
            dns: Vec::new(),
            tags: Vec::new(),
            latency_ms: None,
            healthy: true,
        };
        let tcp_permit_domain = RoutingRule {
            id: "allow-tcp-dom".into(),
            name: "Allow TCP Domain".into(),
            enabled: true,
            priority: 100,
            domains: vec!["allowed.example".into()],
            processes: vec![r"C:\Apps\browser.exe".into()],
            protocol: TransportProtocol::Tcp,
            action: RuleAction::Proxy("p1".into()),
            ..Default::default()
        };
        let other_app_block = RoutingRule {
            priority: 50,
            processes: vec![r"C:\Apps\blocked.exe".into()],
            ..block("other-app")
        };
        let udp_block = RoutingRule {
            priority: 40,
            processes: vec![r"C:\Apps\browser.exe".into()],
            protocol: TransportProtocol::Udp,
            ..block("browser-udp")
        };
        let snap2 = CompiledRuleSnapshot::compile(
            2,
            vec![tcp_permit_domain, other_app_block, udp_block],
            vec![p1],
            RuleAction::Direct,
        );
        let report2 =
            compile_wfp_specs(&snap2, &DnsAndLeakConfig::default(), false, None, &[], true);
        assert_eq!(report2.skipped_domain_rules, 1);
        assert!(report2
            .specs
            .iter()
            .any(|s| s.name.ends_with("other-app") && s.action == WfpAction::Block));
        assert!(report2
            .specs
            .iter()
            .any(|s| s.name.ends_with("browser-udp") && s.action == WfpAction::Block));
    }
}
