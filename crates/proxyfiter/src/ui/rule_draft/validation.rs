//! Locate errors at their input without interpreting the core's error text.
//! Only fields whose text changed are recompiled; untouched selectors keep
//! their stored values verbatim, including legacy quoting and spacing.
mod apply;

use super::hosts::{merge_hosts, split_hosts};
use super::terms::{join_terms, split_terms};
use proxyfiter_core::{
    rules::validate_rules, ProxyNode, RoutingRule, RuleAction, TransportProtocol,
};

pub(super) use apply::{values_from_rule, Values};

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(in crate::ui) enum Slot {
    Name,
    Apps,
    Hosts,
    Ports,
    Action,
    UdpAction,
    Nic,
    Save,
    Conditions,
}

#[derive(Debug)]
pub(in crate::ui) struct Issue {
    pub slot: Slot,
    pub text: String,
}

/// The core wraps each field error in a positional context; keep the
/// localized inner reason and never echo the input or parser internals.
fn reason(error: anyhow::Error) -> String {
    error.chain().nth(1).unwrap_or(error.as_ref()).to_string()
}

impl Slot {
    pub(super) fn issue(self, message: impl Into<String>) -> Issue {
        Issue {
            slot: self,
            text: message.into(),
        }
    }

    fn policy_error(self, error: anyhow::Error) -> Issue {
        self.issue(reason(error))
    }
}

/// Validate a standalone action (default action or one selector's result).
pub(in crate::ui) fn action_at(
    value: &RuleAction,
    nodes: &[ProxyNode],
    slot: Slot,
) -> Result<(), Issue> {
    validate_rules(&[], nodes, value).map_err(|error| slot.policy_error(error))
}

pub(super) fn blank(id: String) -> RoutingRule {
    RoutingRule {
        id,
        // The core requires a name; drafts overwrite it on apply anyway.
        name: "未命名规则".into(),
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
        via_nic: None,
        udp_action: None,
        match_any_host: false,
        hit_count: 0,
    }
}

/// Which single-term field a chips preview validates a token against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum TermKind {
    App,
    Port,
    HostDomain,
    HostAddress,
}

/// Per-token check for the live chips preview. Returns the same localized
/// reason the submit path would produce, without echoing the token.
pub(in crate::ui) fn term_issue(kind: TermKind, term: &str) -> Option<String> {
    let mut one = blank("selector".into());
    match kind {
        TermKind::App => one.processes.push(term.to_owned()),
        TermKind::Port => one.ports.push(term.to_owned()),
        TermKind::HostDomain => one.domains.push(term.to_owned()),
        TermKind::HostAddress => one.cidrs.push(term.to_owned()),
    }
    validate_rules(std::slice::from_ref(&one), &[], &RuleAction::Block)
        .err()
        .map(reason)
}

/// Rewrite one `;`-list only when its text changed; the stored vec keeps
/// legacy quoting, embedded separators and edge spaces otherwise.
fn update_field(
    slot: Slot,
    raw: String,
    rule: &mut RoutingRule,
    field: fn(&mut RoutingRule) -> &mut Vec<String>,
) -> Result<(), Issue> {
    let old = field(rule);
    if raw == join_terms(old).trim() {
        return Ok(());
    }
    if raw.is_empty() {
        old.clear();
        return Ok(());
    }
    let mut one = blank("selector".into());
    for term in split_terms(&raw).map_err(|error| slot.issue(error))? {
        field(&mut one).push(term);
    }
    validate_rules(std::slice::from_ref(&one), &[], &RuleAction::Block)
        .map_err(|error| slot.policy_error(error))?;
    *old = std::mem::take(field(&mut one));
    Ok(())
}

/// The merged host text maps back to `domains`/`cidrs`. A legacy AND rule
/// (both lists, `match_any_host=false`) keeps AND semantics until the user
/// explicitly accepts OR; other rules derive `match_any_host` from whether
/// both lists end up non-empty.
fn apply_hosts(raw: String, accepted: bool, rule: &mut RoutingRule) -> Result<(), Issue> {
    let pending = !rule.domains.is_empty() && !rule.cidrs.is_empty() && !rule.match_any_host;
    if raw == merge_hosts(&rule.domains, &rule.cidrs).trim() && !(pending && accepted) {
        return Ok(());
    }
    let (domains, cidrs) = split_hosts(&raw).map_err(|error| Slot::Hosts.issue(error))?;
    let mut one = blank("selector".into());
    one.domains = domains.clone();
    one.cidrs = cidrs.clone();
    validate_rules(std::slice::from_ref(&one), &[], &RuleAction::Block)
        .map_err(|error| Slot::Hosts.policy_error(error))?;
    rule.domains = domains;
    rule.cidrs = cidrs;
    rule.match_any_host = if pending && !accepted {
        false
    } else {
        !rule.domains.is_empty() && !rule.cidrs.is_empty()
    };
    Ok(())
}

#[cfg(test)]
mod invariant_tests;
#[cfg(test)]
mod tests;
