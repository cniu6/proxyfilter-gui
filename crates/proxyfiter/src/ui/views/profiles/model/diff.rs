//! Import preview diff: what the pending candidate changes relative to the
//! live configuration, rendered as warning/plain lines in the import card.
use super::action_label;
use proxyfiter_core::{AppConfig, RuleAction};

/// Cheap routing snapshot of the live configuration. Building it under the
/// config guard copies only counts and the default action, so the import
/// preview can diff every frame without cloning the whole `AppConfig`.
#[derive(Debug)]
pub(in crate::ui) struct DiffBase {
    pub nodes: usize,
    pub rules: usize,
    pub enabled: usize,
    pub default_action: RuleAction,
}

impl DiffBase {
    pub(in crate::ui) fn of(cfg: &AppConfig) -> Self {
        Self {
            nodes: cfg.proxies.len(),
            rules: cfg.rules.len(),
            enabled: cfg.rules.iter().filter(|r| r.enabled).count(),
            default_action: cfg.default_action.clone(),
        }
    }
}

/// One preview line; `warn` renders it in the danger color.
#[derive(Debug)]
pub(in crate::ui) struct DiffLine {
    pub text: String,
    pub warn: bool,
}

/// What the pending import changes relative to the live configuration.
/// `native` is true for TOML/JSON files, which also carry local settings.
pub(in crate::ui) fn import_diff(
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
            text: format!("节点：{} → {}", nodes.0, nodes.1),
            warn: true,
        });
    }
    if totals.0 != totals.1 || enabled.0 != enabled.1 {
        changed = true;
        lines.push(DiffLine {
            text: format!(
                "规则：{} → {}（启用 {} → {}）",
                totals.0, totals.1, enabled.0, enabled.1
            ),
            warn: true,
        });
    }
    if current.default_action != candidate.default_action {
        changed = true;
        lines.push(DiffLine {
            text: format!(
                "默认动作：{} → {}",
                action_label(&current.default_action),
                action_label(&candidate.default_action)
            ),
            warn: true,
        });
    }
    let rich = candidate
        .rules
        .iter()
        .any(|r| r.via_nic.is_some() || r.udp_action.is_some() || r.match_any_host);
    if rich {
        lines.push(DiffLine {
            text: "包含新规则字段（出口网卡 / UDP 分设 / 任一匹配主机）".to_owned(),
            warn: false,
        });
    }
    lines.push(DiffLine {
        text: if native {
            "原生格式包含本机监听与防护等设置：导入为新档案时会被丢弃，替换当前配置时会一并替换。"
                .to_owned()
        } else {
            "外部格式只包含路由内容，本机监听与防护等设置不受影响。".to_owned()
        },
        warn: native,
    });
    if !changed {
        lines.insert(
            0,
            DiffLine {
                text: "路由内容与当前配置一致".to_owned(),
                warn: false,
            },
        );
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxyfiter_core::{ProxyNode, ProxyProtocol, RoutingRule, TransportProtocol};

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
            udp_action: None,
            match_any_host: false,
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
    fn import_diff_reports_counts_action_fields_and_local_settings() {
        let current = DiffBase::of(&config(1, 2, 1, RuleAction::Direct));
        let mut candidate = config(3, 4, 2, RuleAction::Block);
        candidate.rules[0].via_nic = Some("eth0".into());
        let lines = import_diff(&current, &candidate, true);
        let text = |needle: &str| lines.iter().any(|l| l.text.contains(needle));
        assert!(text("节点：1 → 3"));
        assert!(text("规则：2 → 4（启用 1 → 2）"));
        assert!(text("默认动作：直连 → 阻断"));
        assert!(text("出口网卡"));
        assert!(text("会被丢弃"));
        // Default-action change and count changes are warnings.
        assert!(lines.iter().any(|l| l.warn && l.text.contains("默认动作")));
        // External formats keep local settings untouched.
        let ext = import_diff(&current, &candidate, false);
        assert!(ext.iter().any(|l| l.text.contains("不受影响")));
        assert!(!ext.iter().any(|l| l.text.contains("会被丢弃")));
    }

    #[test]
    fn import_diff_marks_identical_routing() {
        let cfg = config(1, 1, 1, RuleAction::Direct);
        let lines = import_diff(&DiffBase::of(&cfg), &cfg, true);
        assert_eq!(lines[0].text, "路由内容与当前配置一致");
        assert!(!lines[0].warn);
    }
}
