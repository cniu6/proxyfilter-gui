//! Stable priority display never reorders the actual profile.
use super::FILTERS;
use crate::i18n::{rule_editor as editor_tr, rules as tr};
use crate::ui::{controls::PAGE_SIZE, RuleFilter};
use proxyfilter_core::{AppConfig, ProxyGroup, ProxyNode, RoutingRule, RuleAction};
use std::cmp::Reverse;

pub(super) struct Page {
    pub count: usize,
    pub index: usize,
    pub rules: Vec<RoutingRule>,
}

fn matches(rule: &RoutingRule, filter: RuleFilter) -> bool {
    if filter == RuleFilter::Disabled {
        return !rule.enabled;
    }
    let action = &rule.action;
    match filter {
        RuleFilter::All | RuleFilter::Disabled => true,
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
    pub(super) fn new(cfg: &AppConfig, filter: RuleFilter, requested: usize) -> Self {
        let mut visible: Vec<_> = cfg.rules.iter().filter(|r| matches(r, filter)).collect();
        visible.sort_by_key(|r| Reverse(r.priority));
        let count = visible.len();
        let index = requested.min(count.saturating_sub(1) / PAGE_SIZE);
        Self {
            count,
            index,
            rules: visible
                .into_iter()
                .skip(index * PAGE_SIZE)
                .take(PAGE_SIZE)
                .cloned()
                .collect(),
        }
    }

    pub(super) fn summary(&self, filter: RuleFilter, original: Option<&str>) -> String {
        let label = FILTERS
            .iter()
            .find(|(item, _)| *item == filter)
            .map_or(tr::all(), |(_, title)| title());
        let mut text = tr::filter_summary(
            label,
            self.count,
            self.index + 1,
            self.count.div_ceil(PAGE_SIZE).max(1),
        );
        if original.is_some_and(|id| !self.rules.iter().any(|r| r.id == id)) {
            text.push('\n');
            text.push_str(tr::original_not_page());
        }
        text
    }
}

pub(super) fn action_with_groups(
    value: &RuleAction,
    nodes: &[ProxyNode],
    groups: &[ProxyGroup],
) -> String {
    super::rows::describe_action_with_groups(value, nodes, groups).1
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
    use super::{action, AppConfig, Page, RoutingRule, RuleAction, RuleFilter, PAGE_SIZE};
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
            preferred_engine: None,
            action: RuleAction::Block,
            anti_cheat_safe: false,
            via_nic: None,
            udp_action: None,
            match_any_host: false,
            notes: String::new(),
            tags: Vec::new(),
            hit_count: 0,
        }
    }

    #[test]
    fn display_order_preserves_ties_ids_and_the_original_config() {
        let cfg = AppConfig {
            rules: vec![rule(1, i32::MIN), rule(2, 0), rule(3, 0), rule(4, i32::MAX)],
            ..Default::default()
        };
        let page = Page::new(&cfg, RuleFilter::Block, 0);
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
    fn editor_context_distinguishes_the_list_filter_from_the_original_rule() {
        let mut cfg = AppConfig {
            rules: (0..=PAGE_SIZE).map(|i| rule(i, 0)).collect(),
            ..Default::default()
        };
        cfg.rules[0].action = RuleAction::Direct;
        let direct = Page::new(&cfg, RuleFilter::Direct, 0);
        let id = PAGE_SIZE.to_string();
        let summary = direct.summary(RuleFilter::Direct, Some(&id));
        assert!(summary.contains("列表筛选 · 直连 · 1 条"));
        assert!(summary.contains("原规则不在本页"));
        for original in [Some("0"), None] {
            assert!(!direct
                .summary(RuleFilter::Direct, original)
                .contains("原规则不在本页"));
        }
        let first = Page::new(&cfg, RuleFilter::All, 0);
        assert!(first
            .summary(RuleFilter::All, Some(&id))
            .contains("原规则不在本页"));
        let last = Page::new(&cfg, RuleFilter::All, 1);
        assert!(!last
            .summary(RuleFilter::All, Some(&id))
            .contains("原规则不在本页"));
    }

    #[test]
    fn filtered_page_stays_valid_after_removing_the_last_row() {
        let mut cfg = AppConfig {
            rules: (0..=PAGE_SIZE).map(|i| rule(i, 0)).collect(),
            ..Default::default()
        };
        let page = Page::new(&cfg, RuleFilter::All, 1);
        assert_eq!((page.index, page.rules.len()), (1, 1));
        cfg.rules.pop();
        let page = Page::new(&cfg, RuleFilter::All, 1);
        assert_eq!((page.index, page.rules.len()), (0, PAGE_SIZE));
        let page = Page::new(&cfg, RuleFilter::Direct, usize::MAX);
        assert_eq!((page.index, page.count), (0, 0));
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
