//! Pure-Rust compiler translating `CompiledRuleSnapshot` + `DnsAndLeakConfig`
//! into ordered Windows Filtering Platform (WFP) ALE filter specifications.
//!
//! Kept OS-independent so all compilation, CIDR bitmasking, port-range parsing,
//! and self/loopback safety-permit invariants are verified headlessly in tests.

use ipnet::IpNet;
use proxyfilter_core::{
    CompiledRuleSnapshot, DnsAndLeakConfig, Ipv6LeakPolicy, QuicFallbackPolicy, RoutingRule,
    RuleAction, TransportProtocol,
};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;

/// Hard upper bound on generated BFE filters per transaction to avoid kernel exhaustion.
pub const MAX_WFP_FILTERS: usize = 512;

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
    /// WFP weight 0..=15 inside our dedicated sublayer (15 = highest priority safety permits).
    pub weight: u8,
    /// Concrete local executable path for `FWPM_CONDITION_ALE_APP_ID`.
    pub app_path: Option<String>,
    pub remote_cidr: Option<WfpCidr>,
    pub remote_port: Option<WfpPortMatch>,
    pub protocol: Option<WfpProtocol>,
}

#[derive(Debug, Clone, Default)]
pub struct WfpCompileReport {
    pub specs: Vec<WfpFilterSpec>,
    pub skipped_domain_rules: usize,
    pub skipped_wildcard_apps: usize,
    pub truncated: bool,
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

pub fn parse_cidr(raw: &str) -> Option<WfpCidr> {
    let trimmed = raw.trim();
    if let Ok(net) = trimmed.parse::<IpNet>() {
        return match net {
            IpNet::V4(v4) => Some(WfpCidr::V4 {
                addr: u32::from(v4.network()),
                mask: ipv4_prefix_mask(v4.prefix_len()),
            }),
            IpNet::V6(v6) => Some(WfpCidr::V6 {
                addr: v6.network().octets(),
                prefix: v6.prefix_len(),
            }),
        };
    }
    match trimmed.parse::<IpAddr>().ok()? {
        IpAddr::V4(v4) => Some(WfpCidr::V4 {
            addr: u32::from(v4),
            mask: u32::MAX,
        }),
        IpAddr::V6(v6) => Some(WfpCidr::V6 {
            addr: v6.octets(),
            prefix: 128,
        }),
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
    let path = Path::new(trimmed);
    if path.is_absolute() || trimmed.contains('\\') || trimmed.contains('/') {
        Some(trimmed.to_owned())
    } else {
        None
    }
}

/// Compile routing block rules and leak-guard policies into WFP ALE filter specs.
pub fn compile_wfp_specs(
    snapshot: &CompiledRuleSnapshot,
    dns: &DnsAndLeakConfig,
    dns_ip_leak_protection: bool,
    self_exe: Option<&str>,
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
        app_path: None,
        remote_cidr: Some(WfpCidr::V6 {
            addr: Ipv6Addr::LOCALHOST.octets(),
            prefix: 128,
        }),
        remote_port: None,
        protocol: None,
    });

    // 2. User-configured Block rules (weight 12).
    for rule in snapshot.rules() {
        if !rule.enabled {
            continue;
        }
        let main_blocks = matches!(rule.action, RuleAction::Block);
        let udp_blocks = matches!(rule.udp_action, Some(RuleAction::Block));
        if !main_blocks && !udp_blocks {
            continue;
        }
        if main_blocks {
            let udp_override = matches!(
                rule.udp_action,
                Some(RuleAction::Direct | RuleAction::DirectNic(_) | RuleAction::Proxy(_))
            );
            let proto = match (rule.protocol, udp_override) {
                (TransportProtocol::Any, true) => TransportProtocol::Tcp,
                (TransportProtocol::Udp | TransportProtocol::Quic, true) => continue,
                (p, _) => p,
            };
            compile_single_rule(rule, proto, &mut report);
        } else if udp_blocks {
            compile_single_rule(rule, TransportProtocol::Udp, &mut report);
        }
        if report.truncated {
            break;
        }
    }

    // 3. Leak-protection policies (weight 10).
    if dns.quic_policy == QuicFallbackPolicy::DropUdp443ToForceTcp {
        for layer in [WfpLayer::AleAuthConnectV4, WfpLayer::AleAuthConnectV6] {
            push_bounded(
                &mut report,
                WfpFilterSpec {
                    name: "ProxyFilterGUI Block QUIC UDP:443".into(),
                    layer,
                    action: WfpAction::Block,
                    weight: 10,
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
                weight: 10,
                app_path: None,
                remote_cidr: None,
                remote_port: None,
                protocol: None,
            },
        );
    }

    report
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
    if report.specs.len() >= MAX_WFP_FILTERS {
        report.truncated = true;
        return;
    }
    report.specs.push(spec);
}

fn compile_single_rule(
    rule: &RoutingRule,
    protocol: TransportProtocol,
    report: &mut WfpCompileReport,
) {
    // Rules requiring domain matching (including domain+CIDR AND rules, and
    // match_any_host rules with no CIDRs to constrain ALE filtering) cannot be
    // enforced safely at WFP ALE without DNS mapping; skipping avoids over-blocking.
    if !rule.domains.is_empty() && (!rule.match_any_host || rule.cidrs.is_empty()) {
        report.skipped_domain_rules += 1;
        return;
    }

    let mut apps: Vec<Option<String>> = Vec::new();
    if rule.processes.is_empty() {
        apps.push(None);
    } else {
        for p in &rule.processes {
            if let Some(full) = concrete_app_path(p) {
                apps.push(Some(full));
            } else {
                report.skipped_wildcard_apps += 1;
            }
        }
        if apps.is_empty() {
            return;
        }
    }

    let cidrs: Vec<Option<WfpCidr>> = if rule.cidrs.is_empty() {
        vec![None]
    } else {
        let parsed: Vec<_> = rule
            .cidrs
            .iter()
            .filter_map(|c| parse_cidr(c))
            .map(Some)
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
                            action: WfpAction::Block,
                            weight: 12,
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

        let report = compile_wfp_specs(&snap, &dns, true, Some(r"C:\App\proxyfilter.exe"));
        assert_eq!(report.skipped_domain_rules, 1);
        assert_eq!(report.skipped_wildcard_apps, 1);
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
        let report = compile_wfp_specs(&snap, &DnsAndLeakConfig::default(), true, None);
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
                ..Default::default()
            },
        ];
        let snap = CompiledRuleSnapshot::compile(1, rules, vec![], RuleAction::Direct);
        let report = compile_wfp_specs(&snap, &dns, false, None);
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
        compile_single_rule(&rule, TransportProtocol::Any, &mut report);
        assert_eq!(report.skipped_domain_rules, 1);
        assert!(
            report.specs.is_empty(),
            "must never emit a wildcard block filter"
        );
    }
}
