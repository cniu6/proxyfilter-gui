//! Action display model: labels that never leak node or adapter identifiers.
use proxyfiter_core::{ProxyNode, RuleAction};

/// Coarse action family used for chip coloring; labels carry the detail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    Direct,
    Block,
    DirectNic,
    Proxy,
    Adaptive,
}

/// Display-ready action. `label` is safe to render: adapter and node
/// identifiers are resolved to names or masked, never shown raw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionView {
    pub kind: ActionKind,
    /// e.g. "代理 · 家宽" or "直连"; for `udp` see `udp_label`.
    pub label: String,
    /// `udp_action` nested display, e.g. "UDP: 阻断". `None` = same as TCP.
    pub udp_label: Option<String>,
    /// Action family of the `udp_action` override, for per-protocol pills.
    pub udp_kind: Option<ActionKind>,
    /// Rule binds the proxy hop to a specific adapter (`via_nic`).
    pub via_nic: bool,
    /// Friendly adapter name for `via_nic`/`DirectNic`, or the fixed masked
    /// label 「指定网卡」. Never contains the adapter identifier itself.
    pub nic_label: Option<String>,
}

/// Resolve one action to `(kind, safe label)` without a whole rule; used for
/// the default-action row which has no `RoutingRule` to wrap.
pub fn describe_action(action: &RuleAction, nodes: &[ProxyNode]) -> (ActionKind, String) {
    match action {
        RuleAction::Direct => (ActionKind::Direct, "直连".to_owned()),
        RuleAction::Block => (ActionKind::Block, "阻断".to_owned()),
        RuleAction::DirectNic(_) => (ActionKind::DirectNic, "指定网卡直连".to_owned()),
        RuleAction::Proxy(id) => {
            let label = nodes
                .iter()
                .find(|n| &n.id == id)
                .map(|n| format!("代理 · {}", n.name))
                .unwrap_or_else(|| "代理 · 节点缺失".to_owned());
            (ActionKind::Proxy, label)
        }
        RuleAction::AdaptiveGroup {
            fallback_direct, ..
        } => {
            let label = format!(
                "自适应代理{}",
                if *fallback_direct {
                    "（可回退直连）"
                } else {
                    ""
                }
            );
            (ActionKind::Adaptive, label)
        }
    }
}
