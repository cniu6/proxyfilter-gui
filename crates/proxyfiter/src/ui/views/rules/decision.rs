//! Preview input describes a single destination, never a selector or a URL.
use super::model;
use crate::i18n::{common, connections, rule_editor as tr};
use crate::problem::Problem;
use crate::ui::fields::port;
use proxyfiter_core::{FlowQuery, MatchOutcome, RuleAction, RuleSource, TransportProtocol};
use std::fmt;

const INVALID_TARGET: Problem = Problem::new(tr::invalid_target, "PF8003");
const INVALID_PROCESS: Problem = Problem::new(tr::invalid_process, "PF8004");

fn domain(target: &str) -> bool {
    let host = target.strip_suffix('.').unwrap_or(target);
    host.len() <= 253
        && host.split('.').all(|part| {
            (1..=63).contains(&part.len())
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-'))
        })
}

/// Structured, safe preview shown with the current language on every repaint.
pub(in crate::ui) struct Preview {
    protocol: TransportProtocol,
    /// `None` represents an intentionally unknown process, not literal text.
    process: Option<String>,
    target: String,
    port: u16,
    rule_name: String,
    rule_source: RuleSource,
    action: RuleAction,
}

impl fmt::Display for Preview {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let process = match &self.process {
            Some(name) => name.as_str(),
            None => tr::unknown_process(),
        };
        let rule = connections::rule_name(self.rule_source, &self.rule_name);
        f.write_str(&tr::preview_line(
            common::transport(self.protocol),
            process,
            &self.target,
            self.port,
            rule,
            model::action(&self.action),
        ))
    }
}

/// Only the basename leaves this function. The full path is for matching only.
pub(super) fn preview(
    process: &str,
    target: &str,
    number: &str,
    protocol: TransportProtocol,
    decide: impl FnOnce(&FlowQuery<'_>) -> MatchOutcome,
) -> Result<Preview, Problem> {
    let ip = target.parse().ok();
    if ip.is_none() && !domain(target) {
        return Err(INVALID_TARGET);
    }
    let port = port(number).map_err(|error| Problem::from_error(&error))?;
    let name = process.rsplit(['/', '\\']).next().unwrap_or_default();
    if (!process.is_empty() && name.is_empty()) || process.chars().any(char::is_control) {
        return Err(INVALID_PROCESS);
    }
    let decision = decide(&FlowQuery {
        process_name: name,
        process_path: process,
        dst_domain: ip.is_none().then_some(target),
        dst_ip: ip,
        dst_port: port,
        protocol,
    });
    Ok(Preview {
        protocol,
        process: (!name.is_empty()).then(|| name.to_owned()),
        target: target.to_owned(),
        port,
        rule_name: decision.rule_name,
        rule_source: decision.rule_source,
        action: decision.action,
    })
}

#[cfg(test)]
mod tests {
    use super::preview;
    use crate::i18n::{with_locale, Locale};
    use proxyfiter_core::{
        MatchOutcome, ProxyNode, ProxyProtocol, RoutingRule, RuleAction, RuleEngine,
        TransportProtocol,
    };

    #[test]
    fn preview_matches_saved_paths_without_revealing_paths_adapters_or_counting_hits() {
        let engine = RuleEngine::new(
            vec![RoutingRule {
                id: "fixture".into(),
                name: "匹配路径".into(),
                priority: 1,
                enabled: true,
                processes: vec![r"D:\private\demo.exe".into()],
                domains: vec!["example.test".into()],
                cidrs: vec![],
                ports: vec!["443".into()],
                protocol: TransportProtocol::Tcp,
                action: RuleAction::DirectNic("private-adapter".into()),
                preferred_engine: None,
                anti_cheat_safe: false,
                hit_count: 7,
            }],
            vec![],
            RuleAction::Block,
        );
        let before = (engine.version(), engine.hit_snapshot());
        let run = |process| {
            preview(
                process,
                "example.test",
                "443",
                TransportProtocol::Tcp,
                |q| engine.preview(q),
            )
            .unwrap()
            .to_string()
        };
        let matched = run(r"D:\private\demo.exe");
        assert!(matched.contains("demo.exe") && matched.contains("匹配路径 · 指定网卡直连"));
        assert!(!matched.contains("private"));
        assert!(run("demo.exe").contains("默认兜底策略"));
        let unknown = run("");
        assert!(unknown.contains("未识别进程") && unknown.contains("默认兜底策略"));
        let english = with_locale(Locale::En, || run(""));
        assert!(english.contains("Unknown process") && english.contains("Default policy"));
        assert!(!english.is_empty());
        assert_eq!(before, (engine.version(), engine.hit_snapshot()));
    }

    #[test]
    fn mask_only_the_decision_action_not_a_similar_rule_name_or_bound_proxy() {
        let name = "指定网卡直连 -> 保留的规则名";
        for id in [String::new(), "private-adapter".repeat(500)] {
            // Empty IDs can be checked at the display boundary without publishing invalid rules.
            let text = preview("", "::1", "443", TransportProtocol::Tcp, |_| MatchOutcome {
                rule_id: "fixture".into(),
                rule_name: name.into(),
                rule_source: proxyfiter_core::RuleSource::User,
                action: RuleAction::DirectNic(id),
                preferred_engine: None,
                eval_ns: 0,
            })
            .unwrap()
            .to_string();
            assert!(text.ends_with(&format!("{name} · 指定网卡直连")));
        }
        let proxy = ProxyNode {
            id: "指定网卡直连 -> 代理名".into(),
            name: "fixture".into(),
            protocol: ProxyProtocol::Socks5,
            host: "private.example.test".into(),
            port: 1080,
            username: None,
            password: None,
            supports_udp: true,
            bind_nic_id: Some("private-adapter".into()),
            latency_ms: None,
            healthy: false,
            tx_bytes: 0,
            rx_bytes: 0,
        };
        let action = RuleAction::Proxy(proxy.id.clone());
        let engine = RuleEngine::new(vec![], vec![proxy], action.clone());
        let text = preview("", "::1", "443", TransportProtocol::Tcp, |q| {
            engine.preview(q)
        })
        .unwrap()
        .to_string();
        assert!(text.ends_with(&action.summary()));
        assert!(!text.contains("private"));
    }

    #[test]
    fn invalid_targets_and_ports_never_reach_policy_lookup() {
        for (host, port) in [
            ("", "1"),
            ("https://private@example.test", "443"),
            ("bad..test", "80"),
            ("example.test:443", "80"),
            ("example.test", "0"),
            ("::1", "65536"),
        ] {
            assert!(preview("", host, port, TransportProtocol::Udp, |_| panic!()).is_err());
        }
        let engine = RuleEngine::new(vec![], vec![], RuleAction::Block);
        preview("", "::1", "53", TransportProtocol::Udp, |query| {
            assert!(query.dst_domain.is_none() && query.dst_ip.unwrap().is_loopback());
            engine.preview(query)
        })
        .unwrap();
    }
}
