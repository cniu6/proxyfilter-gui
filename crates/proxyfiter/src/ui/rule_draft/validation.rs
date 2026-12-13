//! Locate errors at their input without interpreting the core's error text.
use crate::i18n::rule_editor as tr;
use proxyfiter_core::{
    rules::validate_rules, ProxyNode, RoutingRule, RuleAction, TransportProtocol,
};

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(in crate::ui) enum Slot {
    Name,
    Priority,
    Conditions,
    Processes,
    Domains,
    Cidrs,
    Ports,
    Action,
    Save,
}

#[derive(Debug)]
pub(in crate::ui) struct Issue {
    pub slot: Slot,
    pub text: String,
    kind: IssueKind,
}

#[derive(Debug, Clone, Copy)]
enum IssueKind {
    Name,
    Priority,
    Conditions,
    Selector,
    Action,
    Save,
}

impl Slot {
    pub(super) fn issue(self, message: impl Into<String>) -> Issue {
        let kind = match self {
            Self::Name => IssueKind::Name,
            Self::Priority => IssueKind::Priority,
            Self::Conditions => IssueKind::Conditions,
            Self::Processes | Self::Domains | Self::Cidrs | Self::Ports => IssueKind::Selector,
            Self::Action => IssueKind::Action,
            Self::Save => IssueKind::Save,
        };
        Issue {
            slot: self,
            text: message.into(),
            kind,
        }
    }

    fn policy_error(self, _error: anyhow::Error) -> Issue {
        self.issue(tr::invalid_selector())
    }
}

impl Issue {
    pub(super) fn display(&self) -> String {
        match self.kind {
            IssueKind::Name => tr::name_error().to_owned(),
            IssueKind::Priority => tr::priority_error().to_owned(),
            IssueKind::Conditions => tr::conditions_error().to_owned(),
            IssueKind::Selector => tr::invalid_selector().to_owned(),
            IssueKind::Action => tr::action_error().to_owned(),
            IssueKind::Save => tr::save_failed().to_owned(),
        }
    }
}

pub(super) fn action(value: &RuleAction, nodes: &[ProxyNode]) -> Result<(), Issue> {
    validate_rules(&[], nodes, value).map_err(|error| Slot::Action.policy_error(error))
}

pub(super) fn blank(id: String) -> RoutingRule {
    RoutingRule {
        id,
        name: String::new(),
        priority: 0,
        enabled: true,
        processes: vec![],
        domains: vec![],
        cidrs: vec![],
        ports: vec![],
        protocol: TransportProtocol::Any,
        action: RuleAction::Block,
        preferred_engine: None,
        anti_cheat_safe: false,
        hit_count: 0,
    }
}

/// A trimmed snapshot of the form collected only when the user submits.
pub(super) struct Values {
    pub name: String,
    pub priority: String,
    pub processes: String,
    pub domains: String,
    pub cidrs: String,
    pub ports: String,
}

impl Values {
    pub(super) fn apply(self, mut rule: RoutingRule) -> Result<RoutingRule, Issue> {
        if self.name.is_empty() {
            return Err(Slot::Name.issue("请输入规则名称"));
        }
        rule.name = self.name;
        rule.priority = self
            .priority
            .parse()
            .map_err(|_| Slot::Priority.issue("请输入 -2147483648 至 2147483647 的整数"))?;
        let mut update =
            |slot: Slot, raw: String, field: fn(&mut RoutingRule) -> &mut Vec<String>| {
                let old = field(&mut rule);
                // Field::text trims the surface. Preserve even legacy values with
                // embedded semicolons and surrounding spaces on unrelated edits.
                if raw == old.join("; ").trim() {
                    return Ok(());
                }
                if raw.is_empty() {
                    old.clear();
                    return Ok(());
                }
                // Compile only the changed selector field with the core parser.
                // This runs on submit only and does not publish, save or probe.
                let mut one = blank("selector".into());
                for term in raw.split(';').map(str::trim) {
                    if term.is_empty() {
                        return Err(slot.issue("分号之间不能有空条件"));
                    }
                    field(&mut one).push(term.to_owned());
                }
                validate_rules(std::slice::from_ref(&one), &[], &RuleAction::Block)
                    .map_err(|error| slot.policy_error(error))?;
                *old = std::mem::take(field(&mut one));
                Ok(())
            };
        update(Slot::Processes, self.processes, |r| &mut r.processes)?;
        update(Slot::Domains, self.domains, |r| &mut r.domains)?;
        update(Slot::Cidrs, self.cidrs, |r| &mut r.cidrs)?;
        update(Slot::Ports, self.ports, |r| &mut r.ports)?;
        if rule.protocol == TransportProtocol::Any
            && rule.processes.is_empty()
            && rule.domains.is_empty()
            && rule.cidrs.is_empty()
            && rule.ports.is_empty()
        {
            return Err(Slot::Conditions.issue("请至少设置一项条件。兜底行为请编辑默认动作。"));
        }
        Ok(rule)
    }
}

#[cfg(test)]
mod tests {
    use super::{action, blank, Slot, Values};
    use proxyfiter_core::{EngineMode, RuleAction, TransportProtocol};

    fn input() -> Values {
        Values {
            name: "测试规则".into(),
            priority: "100".into(),
            processes: String::new(),
            domains: String::new(),
            cidrs: String::new(),
            ports: String::new(),
        }
    }

    #[test]
    fn selector_edits_do_not_silently_broaden_or_split_legacy_paths() {
        let mut rule = blank("existing".into());
        rule.processes = vec![r" D:\private;a\b.exe".into(), "other.exe ".into()];
        rule.preferred_engine = Some(EngineMode::MixedInbound);
        rule.anti_cheat_safe = true;
        rule.enabled = false;
        rule.hit_count = 7;
        let mut values = input();
        values.processes = rule.processes.join("; ").trim().to_owned();
        values.priority = i32::MIN.to_string();
        let changed = values.apply(rule.clone()).unwrap();
        assert_eq!(changed.processes, rule.processes);
        assert_eq!(changed.id, rule.id);
        assert_eq!(changed.priority, i32::MIN);
        assert_eq!(changed.preferred_engine, rule.preferred_engine);
        assert!(changed.anti_cheat_safe && !changed.enabled && changed.hit_count == 7);
        let mut values = input();
        values.processes = "a; b".into();
        assert_eq!(values.apply(rule).unwrap().processes, ["a", "b"]);
    }

    #[test]
    fn invalid_conditions_reuse_the_engine_parser_and_identify_the_field() {
        for spec in ["0", "65536", "10-9", "a", "443;;53", "80;"] {
            let mut values = input();
            values.ports = spec.into();
            let error = values.apply(blank("new".into())).unwrap_err();
            assert_eq!(error.slot, Slot::Ports);
            assert!(!error.text.is_empty() && !error.text.contains("第 1 条"));
        }
        for (slot, raw) in [
            (Slot::Name, ""),
            (Slot::Priority, "2147483648"),
            (Slot::Processes, r"D:\private\"),
            (Slot::Domains, "*.private..test"),
            (Slot::Cidrs, "private/45"),
        ] {
            let mut values = input();
            match slot {
                Slot::Name => values.name = raw.into(),
                Slot::Priority => values.priority = raw.into(),
                Slot::Processes => values.processes = raw.into(),
                Slot::Domains => values.domains = raw.into(),
                Slot::Cidrs => values.cidrs = raw.into(),
                _ => unreachable!(),
            }
            let error = values.apply(blank("new".into())).unwrap_err();
            assert_eq!(error.slot, slot);
            assert!(!error.text.contains("private"));
        }
    }

    #[test]
    fn explicit_conditions_and_action_failures_stay_distinct() {
        let mut rule = blank("new".into());
        assert_eq!(
            input().apply(rule.clone()).unwrap_err().slot,
            Slot::Conditions
        );
        rule.protocol = TransportProtocol::Udp;
        assert!(input().apply(rule).is_ok());
        let issue = action(&RuleAction::Proxy("missing".into()), &[]).unwrap_err();
        assert_eq!(issue.slot, Slot::Action);
        assert!(issue.text.contains("节点不存在"));
        assert!(action(&RuleAction::Block, &[]).is_ok());
    }
}
