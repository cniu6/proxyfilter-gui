//! Which programs get the DLL: those a rule names for something other than a
//! plain direct connection. A program no rule names keeps running untouched.

use proxyfilter_core::{program_matches, RoutingRule, RuleAction};

/// System processes that are never touched, whatever a rule says.
const PROTECTED: &[&str] = &[
    "system",
    "registry",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "lsaiso.exe",
    "svchost.exe",
    "dwm.exe",
    "fontdrvhost.exe",
    "conhost.exe",
    "msmpeng.exe",
    // Another copy of ourselves would send its upstream connections to itself.
    "proxyfilter.exe",
];

/// A pattern of wildcards alone would reach into every program.
fn names_a_program(pattern: &str) -> bool {
    let literal: String = pattern
        .chars()
        .filter(|c| !matches!(c, '*' | '?' | '\\' | '/' | ':'))
        .collect();
    let literal = literal.trim().to_ascii_lowercase();
    !literal.is_empty() && literal != ".exe" && literal != "."
}

/// The process patterns of the rules that need their program's connections.
pub(crate) fn patterns(rules: &[RoutingRule]) -> Vec<String> {
    let mut patterns: Vec<String> = rules
        .iter()
        .filter(|rule| rule.enabled && rule.action != RuleAction::Direct)
        .flat_map(|rule| rule.processes.iter())
        .map(|pattern| pattern.trim().to_owned())
        .filter(|pattern| names_a_program(pattern))
        .collect();
    patterns.sort();
    patterns.dedup();
    patterns
}

/// Whether the program with this file name and full path is to be hooked.
pub(crate) fn wanted(patterns: &[String], name: &str, path: &str) -> bool {
    !PROTECTED.iter().any(|p| name.eq_ignore_ascii_case(p)) && program_matches(patterns, name, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxyfilter_core::TransportProtocol;

    fn rule(processes: &[&str], action: RuleAction, enabled: bool) -> RoutingRule {
        RoutingRule {
            id: "r".into(),
            name: "r".into(),
            enabled,
            priority: 0,
            processes: processes.iter().map(|p| (*p).to_owned()).collect(),
            domains: Vec::new(),
            cidrs: Vec::new(),
            ports: Vec::new(),
            protocol: TransportProtocol::Any,
            action,
            via_nic: None,
            nic_missing_policy: Default::default(),
            udp_action: None,
            udp_egress: None,
            match_any_host: false,
            group: None,
            tags: Vec::new(),
            hit_count: 0,
        }
    }

    #[test]
    fn only_rules_that_change_the_route_name_targets() {
        let rules = [
            rule(&["chrome.exe"], RuleAction::Proxy("p".into()), true),
            rule(&["game.exe"], RuleAction::Block, true),
            rule(&["direct.exe"], RuleAction::Direct, true),
            rule(&["off.exe"], RuleAction::Block, false),
            rule(&["*", "*.exe", "  "], RuleAction::Block, true),
        ];
        assert_eq!(patterns(&rules), ["chrome.exe", "game.exe"]);
    }

    #[test]
    fn system_processes_and_ourselves_are_never_targets() {
        let patterns = vec!["*host.exe".to_owned(), "proxyfilter*".to_owned()];
        assert!(wanted(&patterns, "myhost.exe", r"C:\app\myhost.exe"));
        assert!(!wanted(&patterns, "SvcHost.exe", r"C:\Windows\svchost.exe"));
        assert!(!wanted(
            &patterns,
            "proxyfilter.exe",
            r"C:\p\proxyfilter.exe"
        ));
    }
}
