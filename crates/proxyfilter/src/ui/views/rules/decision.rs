//! Preview input describes a single destination, never a selector or a URL.
use super::model;
use crate::i18n::{common, connections, rule_editor as tr};
use crate::problem::Problem;
use crate::ui::fields::port;
use proxyfilter_core::{FlowQuery, MatchOutcome, TransportProtocol};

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

/// One preview outcome: the safe display text plus the matched rule id so the
/// list can outline the winning row. `"default"` means the fallback action.
#[derive(Debug, Clone)]
pub(in crate::ui) struct PreviewReport {
    pub rule_id: String,
    pub text: String,
}

/// Only the basename leaves this function. The full path is for matching only.
pub(super) fn preview(
    process: &str,
    target: &str,
    number: &str,
    protocol: TransportProtocol,
    decide: impl FnOnce(&FlowQuery<'_>) -> MatchOutcome,
) -> Result<PreviewReport, Problem> {
    let raw_host = target
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(target);
    let ip = raw_host
        .parse::<std::net::IpAddr>()
        .ok()
        .map(|addr| addr.to_canonical());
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
    let source = if name.is_empty() {
        tr::unknown_process()
    } else {
        name
    };
    let rule = connections::rule_name(decision.rule_source, &decision.rule_name);
    Ok(PreviewReport {
        rule_id: decision.rule_id.clone(),
        text: tr::preview_line(
            common::transport(protocol),
            source,
            target,
            port,
            rule,
            model::action(&decision.action),
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::preview;
    use crate::i18n::{with_locale, Locale};
    use proxyfilter_core::{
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
                via_nic: None,
                nic_missing_policy: Default::default(),
                udp_action: None,
                udp_egress: None,
                match_any_host: false,
                group: None,
                tags: vec![],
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
        };
        let matched = run(r"D:\private\demo.exe");
        assert!(
            matched.text.contains("demo.exe") && matched.text.contains("匹配路径 · 指定网卡直连")
        );
        assert_eq!(matched.rule_id, "fixture");
        assert!(!matched.text.contains("private"));
        let fallback = run("demo.exe");
        assert!(fallback.text.contains("默认兜底策略"));
        assert_eq!(fallback.rule_id, "default");
        let unknown = run("");
        assert!(unknown.text.contains("未识别进程") && unknown.text.contains("默认兜底策略"));
        assert_eq!(unknown.rule_id, "default");
        let english = with_locale(Locale::En, || run(""));
        assert!(english.text.contains("Unknown process"));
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
                rule_source: proxyfilter_core::RuleSource::User,
                action: RuleAction::DirectNic(id),
                via_nic: None,
                nic_missing_policy: Default::default(),
                eval_ns: 0,
            })
            .unwrap();
            assert!(text.text.ends_with(&format!("{name} · 指定网卡直连")));
            assert_eq!(text.rule_id, "fixture");
        }
        let proxy = ProxyNode {
            ipsec_psk: None,
            id: "指定网卡直连 -> 代理名".into(),
            name: "fixture".into(),
            protocol: ProxyProtocol::Socks5,
            host: "private.example.test".into(),
            port: 1080,
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            tls_fragment: false,
            supports_udp: true,
            bind_nic_id: Some("private-adapter".into()),
            dns: Vec::new(),
            tags: vec![],
            latency_ms: None,
            healthy: false,
        };
        let action = RuleAction::Proxy(proxy.id.clone());
        let engine = RuleEngine::new(vec![], vec![proxy], action.clone());
        let text = preview("", "::1", "443", TransportProtocol::Tcp, |q| {
            engine.preview(q)
        })
        .unwrap();
        assert!(text.text.ends_with(&action.summary()));
        assert_eq!(text.rule_id, "default");
        assert!(!text.text.contains("private"));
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
        preview("", "[::1]", "443", TransportProtocol::Tcp, |query| {
            assert_eq!(query.dst_ip, Some("::1".parse().unwrap()));
            engine.preview(query)
        })
        .unwrap();
        preview(
            "",
            "::ffff:127.0.0.1",
            "443",
            TransportProtocol::Tcp,
            |query| {
                assert_eq!(query.dst_ip, Some("127.0.0.1".parse().unwrap()));
                engine.preview(query)
            },
        )
        .unwrap();
    }
}
