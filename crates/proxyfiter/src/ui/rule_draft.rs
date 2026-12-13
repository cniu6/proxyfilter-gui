//! Draft conversion. Preparation never touches the published policy or the disk.
mod validation;

use super::{
    fields::{fresh_id, Field},
    NavTab, ProxyFiterApp,
};
use crate::i18n::rule_editor as tr;
use gpui_kit::*;
use proxyfiter_core::{AppConfig, RoutingRule, RuleAction, TransportProtocol};
pub(super) use validation::Slot;
use validation::{Issue, Values};

pub(super) struct RuleDraft {
    original: Option<RoutingRule>,
    issue: Option<Issue>,
    pub is_default: bool,
    pub name: Field,
    pub priority: Field,
    pub processes: Field,
    pub domains: Field,
    pub cidrs: Field,
    pub ports: Field,
    pub protocol: TransportProtocol,
    pub action: RuleAction,
    pub targets_page: usize,
}

impl RuleDraft {
    pub(super) fn original_id(&self) -> Option<&str> {
        self.original.as_ref().map(|rule| rule.id.as_str())
    }

    pub(super) fn issue_at(&self, slot: Slot) -> Option<String> {
        self.issue
            .as_ref()
            .filter(|issue| issue.slot == slot)
            .map(|issue| issue.display())
    }

    pub(in crate::ui) fn refresh_language(&self, window: &mut Window, cx: &mut App) {
        self.name.refresh(window, cx);
        self.priority.refresh(window, cx);
        self.processes.refresh(window, cx);
        self.domains.refresh(window, cx);
        self.cidrs.refresh(window, cx);
        self.ports.refresh(window, cx);
    }

    fn build(
        original: Option<RoutingRule>,
        process: String,
        action: RuleAction,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let rule = original.as_ref();
        let mut field = |s, hint: fn() -> &'static str| Field::new(s, hint, window, cx);
        Self {
            name: field(
                rule.map(|r| r.name.clone())
                    .unwrap_or_else(|| process.clone()),
                tr::name_placeholder,
            ),
            priority: field(
                rule.map_or(100, |r| r.priority).to_string(),
                tr::priority_placeholder,
            ),
            processes: field(
                rule.map(|r| r.processes.join("; ")).unwrap_or(process),
                tr::processes_placeholder,
            ),
            domains: field(
                rule.map(|r| r.domains.join("; ")).unwrap_or_default(),
                tr::domains_placeholder,
            ),
            cidrs: field(
                rule.map(|r| r.cidrs.join("; ")).unwrap_or_default(),
                tr::cidrs_placeholder,
            ),
            ports: field(
                rule.map(|r| r.ports.join("; ")).unwrap_or_default(),
                tr::ports_placeholder,
            ),
            protocol: rule.map_or(TransportProtocol::Any, |r| r.protocol),
            original,
            action,
            is_default: false,
            targets_page: 0,
            issue: None,
        }
    }

    fn prepare(&self, cfg: &mut AppConfig, cx: &App) -> Result<(), Issue> {
        if self.is_default {
            validation::action(&self.action, &cfg.proxies)?;
            cfg.default_action.clone_from(&self.action);
            return Ok(());
        }
        let values = Values {
            name: self.name.text(cx),
            priority: self.priority.text(cx),
            processes: self.processes.text(cx),
            domains: self.domains.text(cx),
            cidrs: self.cidrs.text(cx),
            ports: self.ports.text(cx),
        };
        let mut rule = self
            .original
            .clone()
            .unwrap_or_else(|| validation::blank(fresh_id("rule")));
        rule.protocol = self.protocol;
        rule.action.clone_from(&self.action);
        let rule = values.apply(rule)?;
        validation::action(&rule.action, &cfg.proxies)?;
        if self.original.is_some() {
            let Some(target) = cfg.rules.iter_mut().find(|r| r.id == rule.id) else {
                return Err(Slot::Save.issue("原规则已不存在，请核对配置后再编辑"));
            };
            *target = rule;
        } else {
            cfg.rules.push(rule);
        }
        Ok(())
    }
}

impl ProxyFiterApp {
    pub(super) fn begin_rule(
        &mut self,
        source: Option<RoutingRule>,
        process: String,
        action: RuleAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate(NavTab::Rules);
        if self.rule.is_some() {
            self.error(tr::draft_exists());
        } else {
            self.rule = Some(RuleDraft::build(source, process, action, window, cx));
            self.open_rule_editor();
        }
        cx.notify();
    }

    pub(super) fn save_rule(&mut self, cx: &App) {
        let Some(draft) = &mut self.rule else { return };
        let mut cfg = self.core.config.read().clone();
        if let Err(issue) = draft.prepare(&mut cfg, cx) {
            let message = issue.display();
            draft.issue = Some(issue);
            return self.error(message);
        }
        if self.apply(cfg, tr::saved()) {
            self.close_rule_editor();
        } else if let Some(draft) = &mut self.rule {
            draft.issue = Some(Slot::Save.issue(tr::save_failed()));
        }
    }
}
