//! Submit-time conversion: the trimmed `Values` snapshot becomes a candidate
//! `RoutingRule`. Only fields whose text changed are recompiled; untouched
//! selectors keep their stored values verbatim, including legacy quoting.
use super::super::action::{resolve_actions, ActionSpec, NicSel};
use super::super::hosts::merge_hosts;
use super::super::terms::join_terms;
use super::{apply_hosts, update_field, Issue, Slot};
use crate::i18n::rule_editor as tr;
use proxyfilter_core::{NicMissingPolicy, RoutingRule, TransportProtocol};

/// A trimmed snapshot of the form collected only when the user submits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::ui) struct Values {
    pub name: String,
    pub group: String,
    pub tags: String,
    pub priority: String,
    pub enabled: bool,
    pub apps: String,
    pub hosts: String,
    pub ports: String,
    pub protocol: TransportProtocol,
    pub action: ActionSpec,
    pub udp: Option<ActionSpec>,
    pub nic_any: bool,
    pub nic_id: Option<String>,
    pub nic_missing_policy: NicMissingPolicy,
    /// User clicked 【改为任一匹配】 on a legacy AND rule.
    pub legacy_and_accepted: bool,
}

/// What `RuleDraft::build` would place into the fields for `rule`; the
/// invariant test round-trips through this without constructing GPUI inputs.
/// `Field::text` trims surface whitespace, so the snapshot trims the same way.
pub(in crate::ui) fn values_from_rule(rule: &RoutingRule) -> Values {
    let nic = super::super::action::draft_nic(rule);
    Values {
        name: rule.name.trim().to_owned(),
        group: rule.group.clone().unwrap_or_default(),
        tags: rule.tags.join("; "),
        priority: rule.priority.to_string(),
        enabled: rule.enabled,
        apps: join_terms(&rule.processes).trim().to_owned(),
        hosts: merge_hosts(&rule.domains, &rule.cidrs).trim().to_owned(),
        ports: join_terms(&rule.ports).trim().to_owned(),
        protocol: rule.protocol,
        action: ActionSpec::from_action(&rule.action),
        udp: rule.udp_action.as_ref().map(ActionSpec::from_action),
        nic_any: matches!(nic, NicSel::Any),
        nic_id: match nic {
            NicSel::Id(id) => Some(id),
            NicSel::Any => None,
        },
        nic_missing_policy: rule.nic_missing_policy,
        legacy_and_accepted: false,
    }
}

impl Values {
    /// Produce the candidate rule. `preserve_actions` keeps a conflicted
    /// rule's original action/udp_action/via_nic verbatim until the user
    /// touches an action or nic control.
    pub(in crate::ui) fn apply(
        self,
        mut rule: RoutingRule,
        preserve_actions: bool,
    ) -> Result<RoutingRule, Issue> {
        if self.name.is_empty() {
            return Err(Slot::Name.issue(tr::name_error));
        }
        // Field::text trims surface whitespace; a stored name with edge spaces
        // is preserved unless the user actually changed the visible text.
        if self.name != rule.name.trim() {
            rule.name = self.name;
        }
        let group = proxyfilter_core::normalize_group(&self.group);
        if !group.as_deref().is_none_or(proxyfilter_core::valid_group) {
            return Err(Slot::Group.issue(tr::reason_group));
        }
        let tags = proxyfilter_core::parse_tags(&self.tags);
        if !proxyfilter_core::valid_tags(&tags) {
            return Err(Slot::Tags.issue(tr::reason_tags));
        }
        rule.group = group;
        rule.tags = tags;
        let priority = self
            .priority
            .trim()
            .parse::<i32>()
            .map_err(|_| Slot::Priority.issue(tr::reason_priority))?;
        rule.priority = priority;
        rule.enabled = self.enabled;
        update_field(Slot::Apps, self.apps, &mut rule, |r| &mut r.processes)?;
        apply_hosts(self.hosts, self.legacy_and_accepted, &mut rule)?;
        update_field(Slot::Ports, self.ports, &mut rule, |r| &mut r.ports)?;
        rule.protocol = self.protocol;
        if rule.protocol == TransportProtocol::Any
            && rule.processes.is_empty()
            && rule.domains.is_empty()
            && rule.cidrs.is_empty()
            && rule.ports.is_empty()
        {
            return Err(Slot::Conditions.issue(tr::conditions_error));
        }
        if !preserve_actions {
            let nic = if self.nic_any {
                NicSel::Any
            } else {
                match self.nic_id {
                    Some(id) => NicSel::Id(id),
                    None => return Err(Slot::Nic.issue(tr::reason_nic)),
                }
            };
            // The UI clears the UDP selector on non-Any protocols; drop it
            // defensively so a stale spec can never produce an invalid rule.
            let udp = if rule.protocol == TransportProtocol::Any {
                self.udp.as_ref()
            } else {
                None
            };
            let (action, udp_action, via_nic) = resolve_actions(&self.action, udp, &nic)?;
            rule.action = action;
            rule.udp_action = udp_action;
            rule.via_nic = via_nic;
            rule.nic_missing_policy = if self.nic_any {
                NicMissingPolicy::Block
            } else {
                self.nic_missing_policy
            };
        }
        Ok(rule)
    }
}
