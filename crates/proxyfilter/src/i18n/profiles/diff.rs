//! Localized import-preview diff lines. Counts and neutral action labels are
//! the only dynamic data; external formats and native formats describe their
//! local-setting behaviour without guessing from translated text.
#[cfg(test)]
use crate::i18n::profiles as tr;
#[cfg(test)]
use proxyfilter_core::{AppConfig, RuleAction};

/// Cheap routing snapshot of a configuration, copied under the config guard.
#[cfg(test)]
#[derive(Debug)]
pub(crate) struct DiffBase {
    pub(crate) nodes: usize,
    pub(crate) rules: usize,
    pub(crate) enabled: usize,
    pub(crate) default_action: RuleAction,
}

#[cfg(test)]
impl DiffBase {
    pub(crate) fn of(cfg: &AppConfig) -> Self {
        Self {
            nodes: cfg.proxies.len(),
            rules: cfg.rules.len(),
            enabled: cfg.rules.iter().filter(|r| r.enabled).count(),
            default_action: cfg.default_action.clone(),
        }
    }
}

/// One localized preview line; `warn` renders it in the danger color.
#[cfg(test)]
#[derive(Debug)]
pub(crate) struct DiffLine {
    pub(crate) text: String,
    pub(crate) warn: bool,
}

/// What the pending import changes relative to the live configuration.
/// `native` is true for TOML/JSON, which also carry local settings.
#[cfg(test)]
pub(crate) fn import_diff(
    current: &DiffBase,
    candidate: &AppConfig,
    native: bool,
) -> Vec<DiffLine> {
    let mut lines = Vec::new();
    let nodes = (current.nodes, candidate.proxies.len());
    let enabled = (
        current.enabled,
        candidate.rules.iter().filter(|r| r.enabled).count(),
    );
    let totals = (current.rules, candidate.rules.len());
    let mut changed = false;
    if nodes.0 != nodes.1 {
        changed = true;
        lines.push(DiffLine {
            text: tr::diff_nodes(nodes.0, nodes.1),
            warn: true,
        });
    }
    if totals.0 != totals.1 || enabled.0 != enabled.1 {
        changed = true;
        lines.push(DiffLine {
            text: tr::diff_rules(totals.0, totals.1, enabled.0, enabled.1),
            warn: true,
        });
    }
    if current.default_action != candidate.default_action {
        changed = true;
        lines.push(DiffLine {
            text: tr::diff_action(
                super::library::action_text(&current.default_action),
                super::library::action_text(&candidate.default_action),
            ),
            warn: true,
        });
    }
    if candidate
        .rules
        .iter()
        .any(|r| r.via_nic.is_some() || r.udp_action.is_some() || r.match_any_host)
    {
        lines.push(DiffLine {
            text: tr::diff_rich_fields().to_owned(),
            warn: false,
        });
    }
    lines.push(DiffLine {
        text: if native {
            tr::native_hint()
        } else {
            tr::external_hint()
        }
        .to_owned(),
        warn: native,
    });
    if !changed {
        lines.insert(
            0,
            DiffLine {
                text: tr::diff_unchanged().to_owned(),
                warn: false,
            },
        );
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{with_locale, Locale};
    use proxyfilter_core::{ProxyNode, ProxyProtocol, RoutingRule, TransportProtocol};

    fn node(id: &str) -> ProxyNode {
        ProxyNode {
            id: id.into(),
            name: id.into(),
            protocol: ProxyProtocol::Socks5,
            host: "h".into(),
            port: 1,
            username: None,
            password: None,
            supports_udp: false,
            bind_nic_id: None,
            latency_ms: None,
            healthy: false,
            tx_bytes: 0,
            rx_bytes: 0,
        }
    }

    fn rule(enabled: bool) -> RoutingRule {
        RoutingRule {
            id: "r".into(),
            name: "r".into(),
            enabled,
            priority: 0,
            processes: vec![],
            domains: vec![],
            cidrs: vec![],
            ports: vec![],
            protocol: TransportProtocol::Any,
            preferred_engine: None,
            action: RuleAction::Direct,
            anti_cheat_safe: false,
            via_nic: None,
            nic_missing_policy: Default::default(),
            udp_action: None,
            match_any_host: false,
            notes: String::new(),
            tags: Vec::new(),
            hit_count: 0,
        }
    }

    fn config(nodes: usize, rules: usize, enabled: usize, action: RuleAction) -> AppConfig {
        AppConfig {
            proxies: (0..nodes).map(|i| node(&format!("n{i}"))).collect(),
            rules: (0..rules)
                .map(|i| {
                    let mut r = rule(i < enabled);
                    r.id = format!("r{i}");
                    r
                })
                .collect(),
            default_action: action,
            ..Default::default()
        }
    }

    #[test]
    fn diff_reports_counts_action_fields_and_local_settings_in_both_languages() {
        let current = DiffBase::of(&config(1, 2, 1, RuleAction::Direct));
        let mut candidate = config(3, 4, 2, RuleAction::Block);
        candidate.rules[0].via_nic = Some("eth0".into());
        for (locale, nodes, rules, action, rich, native, unchanged) in [
            (
                Locale::En,
                "1 → 3",
                "2 → 4",
                "Direct → Block",
                "interface",
                "discards them",
                "Routing content matches the current profile.",
            ),
            (
                Locale::Zh,
                "1 → 3",
                "2 → 4",
                "直连 → 阻断",
                "出口网卡",
                "会被丢弃",
                "路由内容与当前配置一致",
            ),
        ] {
            with_locale(locale, || {
                let lines = import_diff(&current, &candidate, true);
                let text = |needle: &str| lines.iter().any(|l| l.text.contains(needle));
                assert!(text(nodes));
                assert!(text(rules));
                assert!(text(action));
                assert!(text(rich));
                assert!(text(native));
                assert!(lines.iter().any(|l| l.warn && l.text.contains(action)));
                let ext = import_diff(&current, &candidate, false);
                assert!(ext.iter().any(|l| l.text.contains(if locale == Locale::En {
                    "stay unchanged"
                } else {
                    "不受影响"
                })));
                let same = import_diff(
                    &DiffBase::of(&config(1, 1, 1, RuleAction::Direct)),
                    &config(1, 1, 1, RuleAction::Direct),
                    true,
                );
                assert_eq!(same[0].text, unchanged);
                assert!(!same[0].warn);
            });
        }
    }
}
