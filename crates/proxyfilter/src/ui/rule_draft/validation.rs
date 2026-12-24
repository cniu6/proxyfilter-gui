//! Locate errors at their input without interpreting the core's error text.
//! Only fields whose text changed are recompiled; untouched selectors keep
//! their stored values verbatim, including legacy quoting and spacing.
mod apply;

use super::hosts::{merge_hosts, split_hosts};
use super::terms::{join_terms, split_terms, TermError};
use crate::{i18n::rule_editor as tr, problem::Problem};
use proxyfilter_core::{
    rules::validate_rules, validate_routing_with_chains, ProxyChain, ProxyGroup, ProxyNode,
    RoutingRule, RuleAction, TransportProtocol,
};

pub(super) use apply::{values_from_rule, Values};

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(in crate::ui) enum Slot {
    Name,
    Group,
    Tags,
    Priority,
    Apps,
    Hosts,
    Ports,
    Action,
    UdpAction,
    Nic,
    Save,
    Conditions,
}

/// A safe typed cause; never the raw `anyhow` chain, input or parser internals.
/// Text is resolved only while rendering, so a language switch needs no replay.
#[derive(Debug)]
pub(in crate::ui) enum Cause {
    Typed(Problem),
    Local(fn() -> &'static str),
}

#[derive(Debug)]
pub(in crate::ui) struct Issue {
    pub slot: Slot,
    cause: Cause,
}

/// The core wraps each field error in a positional context; keep a typed inner
/// reason and never echo the input, rule index or parser details into a field.
fn policy_cause(error: anyhow::Error) -> Cause {
    Cause::Typed(Problem::from_error(&error))
}

impl Slot {
    pub(super) fn issue(self, label: fn() -> &'static str) -> Issue {
        Issue {
            slot: self,
            cause: Cause::Local(label),
        }
    }

    pub(in crate::ui) fn typed(self, cause: Cause) -> Issue {
        Issue { slot: self, cause }
    }

    fn policy_error(self, error: anyhow::Error) -> Issue {
        self.typed(policy_cause(error))
    }
}

impl Cause {
    /// Safe, localized text for both banner and inline display.
    pub(in crate::ui) fn text(&self) -> String {
        match self {
            Self::Typed(problem) => problem.text().to_owned(),
            Self::Local(label) => label().to_owned(),
        }
    }
}

impl Issue {
    /// Rendered on demand against the current language; the stored cause is
    /// typed, so no locale text is captured when validation runs.
    pub(in crate::ui) fn text(&self) -> String {
        self.cause.text()
    }
}

/// Validate a standalone action (default action or one selector's result).
pub(in crate::ui) fn action_at(
    value: &RuleAction,
    nodes: &[ProxyNode],
    groups: &[ProxyGroup],
    chains: &[ProxyChain],
    slot: Slot,
) -> Result<(), Issue> {
    validate_routing_with_chains(&[], nodes, groups, chains, value)
        .map_err(|error| slot.policy_error(error))
}

pub(super) fn blank(id: String) -> RoutingRule {
    RoutingRule {
        id,
        // Internal seed for validation only; `Values::apply` always replaces
        // it with the submitted name before the rule reaches the config.
        name: tr::draft_name_seed().to_owned(),
        priority: 0,
        enabled: true,
        processes: vec![],
        domains: vec![],
        cidrs: vec![],
        ports: vec![],
        protocol: TransportProtocol::Any,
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

/// Which single-term field a chips preview validates a token against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum TermKind {
    App,
    Port,
    HostDomain,
    HostAddress,
}

impl TermError {
    pub(in crate::ui) fn cause(self) -> Cause {
        match self {
            Self::UnclosedQuote => Cause::Local(tr::reason_unclosed_quote),
            Self::Empty => Cause::Local(tr::empty_condition),
        }
    }
}

impl From<TermError> for Cause {
    fn from(error: TermError) -> Self {
        error.cause()
    }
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
        .map(policy_cause)
        .map(|cause| cause.text())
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
    for term in split_terms(&raw).map_err(|error| slot.typed(error.cause()))? {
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
    let (domains, cidrs) = split_hosts(&raw).map_err(|error| Slot::Hosts.typed(error.cause()))?;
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
