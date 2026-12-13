use super::{filters::Filters, ProxyNode, RoutingRule, RuleAction, TransportProtocol};
use anyhow::{ensure, Context, Result};
use std::collections::{HashMap, HashSet};

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.trim() == id && !id.chars().any(char::is_control)
}

fn validate_action(action: &RuleAction, nodes: &HashSet<&str>) -> Result<()> {
    match action {
        RuleAction::Direct | RuleAction::Block => {}
        RuleAction::DirectNic(id) => ensure!(valid_id(id), "网卡 ID 无效"),
        RuleAction::Proxy(id) => ensure!(nodes.contains(id.as_str()), "引用的代理节点不存在"),
        RuleAction::AdaptiveGroup {
            candidates,
            max_latency_ms,
            ..
        } => {
            ensure!(!candidates.is_empty(), "自适应组缺少候选节点");
            ensure!(*max_latency_ms > 0, "延迟上限必须大于 0");
            let mut seen = HashSet::new();
            for id in candidates {
                ensure!(nodes.contains(id.as_str()), "自适应组引用的代理节点不存在");
                ensure!(seen.insert(id), "自适应组的候选节点重复");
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
        ensure!(valid_id(nic), "出口网卡 ID 无效");
        ensure!(
            proxied(&rule.action) || rule.udp_action.as_ref().is_some_and(proxied),
            "出口网卡仅适用于代理或自适应动作；直连请使用指定网卡直连"
        );
    }
    if let Some(action) = &rule.udp_action {
        ensure!(
            rule.protocol == TransportProtocol::Any,
            "TCP/UDP 分别处理仅适用于同时匹配 TCP 与 UDP 的规则"
        );
        validate_action(action, nodes)?;
    }
    ensure!(
        !rule.match_any_host || (!rule.domains.is_empty() && !rule.cidrs.is_empty()),
        "任一匹配需同时填写域名与地址"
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
            "第 {} 个代理节点的 ID 无效或重复",
            i + 1
        );
    }
    validate_action(default_action, &nodes).context("默认动作无效")?;
    let mut ids = HashSet::with_capacity(rules.len());
    for (i, rule) in rules.iter().enumerate() {
        ensure!(
            valid_id(&rule.id) && ids.insert(&rule.id),
            "第 {} 条规则的 ID 无效或重复",
            i + 1
        );
        validate_action(&rule.action, &nodes)
            .with_context(|| format!("第 {} 条规则的动作无效", i + 1))?;
        validate_extensions(rule, &nodes)
            .with_context(|| format!("第 {} 条规则的扩展字段无效", i + 1))?;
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
        Filters::compile(rule).with_context(|| format!("第 {} 条规则的匹配条件无效", index + 1))?;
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
        if needs_udp && !(node.supports_udp && node.protocol.supports_udp()) {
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
