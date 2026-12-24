//! Stable priority display never reorders the actual profile.
use super::FILTERS;
use crate::i18n::{rule_editor as editor_tr, rules as tr};
use crate::ui::RuleFilter;
use proxyfilter_core::{AppConfig, ProxyGroup, ProxyNode, RoutingRule, RuleAction};
use std::cmp::Reverse;

/// Every saved rule that passes the list filter, in evaluation order. It is
/// read-only context beside the editor; there is no paging.
pub(super) struct Page {
    pub count: usize,
    pub rules: Vec<RoutingRule>,
}

fn matches(rule: &RoutingRule, filter: RuleFilter) -> bool {
    if filter == RuleFilter::Disabled {
        return !rule.enabled;
    }
    if filter == RuleFilter::Enabled {
        return rule.enabled;
    }
    let action = &rule.action;
    match filter {
        RuleFilter::All | RuleFilter::Enabled | RuleFilter::Disabled => true,
        RuleFilter::Direct => *action == RuleAction::Direct,
        RuleFilter::Proxy => matches!(
            action,
            RuleAction::Proxy(_) | RuleAction::AdaptiveGroup { .. }
        ),
        RuleFilter::DirectNic => matches!(action, RuleAction::DirectNic(_)),
        RuleFilter::Block => *action == RuleAction::Block,
    }
}

impl Page {
    pub(super) fn new(cfg: &AppConfig, filter: RuleFilter) -> Self {
        let mut visible: Vec<_> = cfg.rules.iter().filter(|r| matches(r, filter)).collect();
        visible.sort_by_key(|r| Reverse(r.priority));
        Self {
            count: visible.len(),
            rules: visible.into_iter().cloned().collect(),
        }
    }

    pub(super) fn summary(&self, filter: RuleFilter, original: Option<&str>) -> String {
        self.summary_with_total(filter, original, self.count)
    }

    pub(super) fn summary_with_total(
        &self,
        filter: RuleFilter,
        original: Option<&str>,
        total: usize,
    ) -> String {
        let label = FILTERS
            .iter()
            .find(|(item, _)| *item == filter)
            .map_or(tr::all(), |(_, title)| title());
        let mut text = tr::filter_summary(label, total);
        if original.is_some_and(|id| !self.rules.iter().any(|r| r.id == id)) {
            text.push('\n');
            text.push_str(tr::original_not_in_filter());
        }
        text
    }
}

pub(super) fn action_with_groups(
    value: &RuleAction,
    nodes: &[ProxyNode],
    groups: &[ProxyGroup],
    chains: &[proxyfilter_core::ProxyChain],
) -> String {
    super::rows::describe_action_with_groups(value, nodes, groups, chains).1
}

pub(super) fn action(value: &RuleAction) -> String {
    match value {
        RuleAction::AdaptiveGroup {
            candidates,
            fallback_direct,
            ..
        } => editor_tr::adaptive(
            candidates.len(),
            if *fallback_direct {
                editor_tr::fallback_yes()
            } else {
                editor_tr::fallback_no()
            },
        ),
        RuleAction::DirectNic(_) => editor_tr::adapter_direct().to_owned(),
        RuleAction::Direct => editor_tr::direct().to_owned(),
        RuleAction::Block => editor_tr::blocked().to_owned(),
        _ => crate::format::action_label(&value.summary()).to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::{action, AppConfig, Page, RoutingRule, RuleAction, RuleFilter};
    use proxyfilter_core::TransportProtocol;

    fn rule(id: usize, priority: i32) -> RoutingRule {
        RoutingRule {
            id: id.to_string(),
            name: "同名".into(),
            enabled: true,
            priority,
            processes: vec![],
            domains: vec![],
            cidrs: vec![],
            ports: vec!["443".into()],
            protocol: TransportProtocol::Tcp,
            action: RuleAction::Block,
            via_nic: None,
            nic_missing_policy: Default::default(),
            udp_action: None,
            udp_egress: None,
            match_any_host: false,
            group: None,
            tags: vec![],
            hit_count: 0,
        }
    }

    #[test]
    fn display_order_preserves_ties_ids_and_the_original_config() {
        let cfg = AppConfig {
            rules: vec![rule(1, i32::MIN), rule(2, 0), rule(3, 0), rule(4, i32::MAX)],
            ..Default::default()
        };
        let page = Page::new(&cfg, RuleFilter::Block);
        assert_eq!(
            page.rules.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["4", "2", "3", "1"]
        );
        assert_eq!(cfg.rules[0].id, "1");
        assert!(page
            .summary(RuleFilter::Block, None)
            .starts_with("列表筛选 · 阻断 · 4 条"));
    }

    #[test]
    fn editor_context_lists_every_filtered_rule_and_flags_a_hidden_original() {
        let mut cfg = AppConfig {
            rules: (0..40).map(|i| rule(i, 0)).collect(),
            ..Default::default()
        };
        cfg.rules[0].action = RuleAction::Direct;
        let all = Page::new(&cfg, RuleFilter::All);
        assert_eq!((all.count, all.rules.len()), (40, 40));
        assert!(!all.summary(RuleFilter::All, Some("39")).contains("原规则"));
        let direct = Page::new(&cfg, RuleFilter::Direct);
        let summary = direct.summary(RuleFilter::Direct, Some("39"));
        assert!(summary.contains("列表筛选 · 直连 · 1 条"));
        assert!(summary.contains("原规则不在当前筛选中"));
        assert!(!direct
            .summary(RuleFilter::Direct, Some("0"))
            .contains("原规则"));
        assert!(!direct.summary(RuleFilter::Direct, None).contains("原规则"));
        cfg.rules.clear();
        assert_eq!(Page::new(&cfg, RuleFilter::All).count, 0);
    }

    #[test]
    fn summaries_hide_adapter_ids_but_show_explicit_fallback() {
        assert_eq!(
            action(&RuleAction::DirectNic("private".into())),
            "指定网卡直连"
        );
        let adaptive = |fallback_direct| RuleAction::AdaptiveGroup {
            candidates: vec!["private".into()],
            max_latency_ms: 100,
            fallback_direct,
        };
        assert!(action(&adaptive(true)).contains("可回退直连"));
        assert!(action(&adaptive(false)).contains("不回退直连"));
    }
}
