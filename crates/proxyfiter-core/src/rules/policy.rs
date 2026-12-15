use super::{filters::Filters, ProxyNode, RoutingRule, RuleAction, TransportProtocol};
use crate::issue::{Issue, Position};
use anyhow::{ensure, Context, Result};
use std::collections::{HashMap, HashSet};

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.trim() == id && !id.chars().any(char::is_control)
}

fn validate_action(action: &RuleAction, nodes: &HashSet<&str>) -> Result<()> {
    match action {
        RuleAction::Direct | RuleAction::Block => {}
        RuleAction::DirectNic(id) => ensure!(valid_id(id), Issue::InterfaceId),
        RuleAction::Proxy(id) => ensure!(nodes.contains(id.as_str()), Issue::MissingProxy),
        RuleAction::AdaptiveGroup {
            candidates,
            max_latency_ms,
            ..
        } => {
            ensure!(!candidates.is_empty(), Issue::NoCandidates);
            ensure!(*max_latency_ms > 0, Issue::LatencyLimit);
            let mut seen = HashSet::new();
            for id in candidates {
                ensure!(nodes.contains(id.as_str()), Issue::MissingCandidate);
                ensure!(seen.insert(id), Issue::DuplicateCandidate);
            }
        }
    }
    Ok(())
}

fn proxied(action: &RuleAction) -> bool {
    matches!(
        action,
        RuleAction::Proxy(_) | RuleAction::AdaptiveGroup { .. }
    )
}

fn validate_extensions(rule: &RoutingRule, nodes: &HashSet<&str>) -> Result<()> {
    if let Some(nic) = &rule.via_nic {
        ensure!(valid_id(nic), Issue::ViaNicId);
        ensure!(
            proxied(&rule.action) || rule.udp_action.as_ref().is_some_and(proxied),
            Issue::ViaNicAction
        );
    }
    if let Some(action) = &rule.udp_action {
        ensure!(
            rule.protocol == TransportProtocol::Any,
            Issue::UdpActionProtocol
        );
        validate_action(action, nodes)?;
    }
    ensure!(
        !rule.match_any_host || (!rule.domains.is_empty() && !rule.cidrs.is_empty()),
        Issue::AnyHostFields
    );
    Ok(())
}

pub(super) fn validate_actions(
    rules: &[RoutingRule],
    proxies: &[ProxyNode],
    default_action: &RuleAction,
) -> Result<()> {
    let mut nodes = HashSet::with_capacity(proxies.len());
    for (i, proxy) in proxies.iter().enumerate() {
        ensure!(
            valid_id(&proxy.id) && nodes.insert(proxy.id.as_str()),
            Issue::ProxyId.at(Position::Node(i + 1))
        );
    }
    validate_action(default_action, &nodes).context(Position::Default)?;
    let mut ids = HashSet::with_capacity(rules.len());
    for (i, rule) in rules.iter().enumerate() {
        ensure!(
            valid_id(&rule.id) && ids.insert(&rule.id),
            Issue::RuleId.at(Position::Rule(i + 1))
        );
        validate_action(&rule.action, &nodes).context(Position::Rule(i + 1))?;
        validate_extensions(rule, &nodes).context(Position::Rule(i + 1))?;
    }
    Ok(())
}

/// Validate all selectors and action references before saving or applying a profile.
/// Errors identify the position without disclosing node credentials or process paths.
pub fn validate_rules(
    rules: &[RoutingRule],
    proxies: &[ProxyNode],
    default_action: &RuleAction,
) -> Result<()> {
    validate_actions(rules, proxies, default_action)?;
    for (index, rule) in rules.iter().enumerate() {
        Filters::compile(rule).context(Position::Rule(index + 1))?;
    }
    Ok(())
}

pub(super) fn resolve(
    action: &RuleAction,
    proto: TransportProtocol,
    nodes: &HashMap<String, ProxyNode>,
) -> RuleAction {
    let RuleAction::AdaptiveGroup {
        candidates,
        fallback_direct,
        max_latency_ms,
    } = action
    else {
        return action.clone();
    };
    let needs_udp = matches!(proto, TransportProtocol::Udp | TransportProtocol::Quic);
    let mut measured = false;
    let mut unknown = false;
    let mut best = None;
    for id in candidates {
        let Some(node) = nodes.get(id) else {
            return RuleAction::Block;
        };
        let protocol_ok = if needs_udp {
            node.supports_udp && node.protocol.supports_mixed_udp()
        } else {
            node.protocol.supports_mixed_tcp()
        };
        if !protocol_ok || node.username.is_some() || node.password.is_some() {
            continue;
        }
        let Some(ms) = node.latency_ms else {
            unknown = true;
            continue;
        };
        measured = true;
        if node.healthy && ms <= *max_latency_ms && best.is_none_or(|(prev, _)| ms < prev) {
            best = Some((ms, id));
        }
    }
    // An untested or protocol-incompatible group provides no evidence for a direct fallback.
    if let Some((_, id)) = best {
        RuleAction::Proxy(id.clone())
    } else if *fallback_direct && measured && !unknown {
        RuleAction::Direct
    } else {
        RuleAction::Block
    }
}
