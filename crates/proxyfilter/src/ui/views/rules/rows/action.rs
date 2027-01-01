//! Action display model: labels that never leak node or adapter identifiers.
use crate::i18n::{rule_editor as editor_tr, rules as tr};
use proxyfilter_core::{ProxyChain, ProxyGroup, ProxyNode, RuleAction};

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
    /// Internal adapter identifier used only for read-only lookups against the
    /// loaded interface list (never displayed verbatim to users).
    pub nic_id: Option<String>,
    /// Behavior when the bound adapter is absent or disconnected.
    pub nic_missing_policy: proxyfilter_core::NicMissingPolicy,
    /// Target node, proxy group, or proxy chain ID when `Proxy(id)` is active.
    pub proxy_id: Option<String>,
}

/// Resolve one action against both single nodes and logical proxy groups.
pub fn describe_action_with_groups(
    action: &RuleAction,
    nodes: &[ProxyNode],
    groups: &[ProxyGroup],
    chains: &[ProxyChain],
) -> (ActionKind, String) {
    match action {
        RuleAction::Direct => (ActionKind::Direct, tr::direct().to_owned()),
        RuleAction::Block => (ActionKind::Block, tr::block().to_owned()),
        RuleAction::DirectNic(_) => (
            ActionKind::DirectNic,
            editor_tr::adapter_direct().to_owned(),
        ),
        RuleAction::Proxy(id) => {
            let label = groups
                .iter()
                .find(|g| &g.id == id)
                .map(|g| editor_tr::proxy_group_badge(&g.name))
                .or_else(|| {
                    chains
                        .iter()
                        .find(|c| &c.id == id)
                        .map(|c| crate::i18n::chains::badge(&c.name))
                })
                .or_else(|| {
                    nodes
                        .iter()
                        .find(|n| &n.id == id)
                        .map(|n| editor_tr::proxy_node(&n.name))
                })
                .unwrap_or_else(|| tr::proxy_node_missing().to_owned());
            (ActionKind::Proxy, label)
        }
        RuleAction::AdaptiveGroup {
            candidates,
            fallback_direct,
            ..
        } => {
            let label = editor_tr::adaptive(
                candidates.len(),
                if *fallback_direct {
                    editor_tr::fallback_yes()
                } else {
                    editor_tr::fallback_no()
                },
            );
            (ActionKind::Adaptive, label)
        }
    }
}
