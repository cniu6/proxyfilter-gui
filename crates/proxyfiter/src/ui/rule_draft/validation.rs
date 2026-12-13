//! Locate errors at their input without interpreting the core's error text.
//! The saved reason is structured; display resolves the current language.
use crate::{i18n::rule_editor as tr, problem::Problem};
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
    kind: IssueKind,
    label: fn() -> &'static str,
    /// A safe typed cause. It is formatted only when the draft is rendered.
    reason: Option<Problem>,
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
    pub(super) fn issue(self, label: fn() -> &'static str) -> Issue {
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
            kind,
            label,
            reason: None,
        }
    }

    fn policy_error(self, error: anyhow::Error) -> Issue {
        let mut issue = self.issue(tr::invalid_selector);
        issue.reason = Some(Problem::from_error(&error));
        issue
    }
}

impl Issue {
    pub(super) fn display(&self) -> String {
        if let Some(reason) = self.reason {
            // No synthetic rule index: the field already identifies the input.
            return reason.text().to_owned();
        }
        match self.kind {
            IssueKind::Name => tr::name_error().to_owned(),
            IssueKind::Priority => tr::priority_error().to_owned(),
            IssueKind::Conditions => tr::conditions_error().to_owned(),
            IssueKind::Selector => tr::invalid_selector().to_owned(),
            IssueKind::Action => tr::action_error().to_owned(),
            IssueKind::Save => (self.label)().to_owned(),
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
            return Err(Slot::Name.issue(tr::name_error));
        }
        rule.name = self.name;
        rule.priority = self
            .priority
            .parse()
            .map_err(|_| Slot::Priority.issue(tr::priority_error))?;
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
                        return Err(slot.issue(tr::empty_condition));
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
            return Err(Slot::Conditions.issue(tr::conditions_error));
        }
        Ok(rule)
    }
}

#[cfg(test)]
mod tests {
    use super::{action, blank, Slot, Values};
    use crate::i18n::{with_locale, Locale};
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
            let text = error.display();
            assert!(!text.is_empty() && !text.contains("第 1 条"));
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
            assert!(!error.display().contains("private"));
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
        let zh = with_locale(Locale::Zh, || issue.display());
        let en = with_locale(Locale::En, || issue.display());
        assert!(zh.contains("节点不存在"), "{zh}");
        assert!(!en.contains("节点不存在") && en.is_ascii(), "{en}");
        assert!(!zh.contains("missing"));
        assert!(action(&RuleAction::Block, &[]).is_ok());
    }
}
