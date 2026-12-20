//! Pure conversion between the editable action draft and `RuleAction` plus
//! the rule-level `via_nic`. The single egress choice maps four ways:
//! direct+nic → `DirectNic(id)`, proxy/adaptive+nic → `via_nic=Some(id)`,
//! block ignores the nic, and no nic leaves every field `None`.
use super::validation::{Cause, Issue, Slot};
use crate::i18n::rule_editor as tr;
#[cfg(test)]
use proxyfilter_core::ProxyProtocol;
use proxyfilter_core::{ProxyNode, RoutingRule, RuleAction};

/// The four action kinds the segmented control offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionPick {
    Direct,
    Block,
    Proxy,
    Adaptive,
}

/// GPUI-free mirror of `ActionDraft`; `max_latency` stays raw text and is
/// parsed only when the draft is applied. `direct_nic` carries a loaded
/// `DirectNic` id for drafts without a nic picker (the default action);
/// rule drafts resolve the same binding through the shared nic choice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ActionSpec {
    pub pick: ActionPick,
    pub node: Option<String>,
    pub candidates: Vec<String>,
    pub max_latency: String,
    pub fallback: bool,
    pub direct_nic: Option<String>,
}

impl ActionSpec {
    /// Draft state for a saved action. `DirectNic` collapses to `Direct`; its
    /// adapter id round-trips through `direct_nic`/`draft_nic`.
    pub(super) fn from_action(action: &RuleAction) -> Self {
        match action {
            RuleAction::DirectNic(id) => Self {
                pick: ActionPick::Direct,
                node: None,
                candidates: Vec::new(),
                max_latency: String::new(),
                fallback: false,
                direct_nic: Some(id.clone()),
            },
            RuleAction::Direct => Self {
                pick: ActionPick::Direct,
                node: None,
                candidates: Vec::new(),
                max_latency: String::new(),
                fallback: false,
                direct_nic: None,
            },
            RuleAction::Block => Self {
                pick: ActionPick::Block,
                node: None,
                candidates: Vec::new(),
                max_latency: String::new(),
                fallback: false,
                direct_nic: None,
            },
            RuleAction::Proxy(id) => Self {
                pick: ActionPick::Proxy,
                node: Some(id.clone()),
                candidates: Vec::new(),
                max_latency: String::new(),
                fallback: false,
                direct_nic: None,
            },
            RuleAction::AdaptiveGroup {
                candidates,
                fallback_direct,
                max_latency_ms,
            } => Self {
                pick: ActionPick::Adaptive,
                node: None,
                candidates: candidates.clone(),
                max_latency: max_latency_ms.to_string(),
                fallback: *fallback_direct,
                direct_nic: None,
            },
        }
    }

    /// Apply the shared egress choice. `slot` only decides where errors land.
    pub(super) fn to_action(&self, nic: &NicSel, slot: Slot) -> Result<RuleAction, Issue> {
        match self.pick {
            ActionPick::Direct => Ok(match nic {
                NicSel::Any => match &self.direct_nic {
                    Some(id) => RuleAction::DirectNic(id.clone()),
                    None => RuleAction::Direct,
                },
                NicSel::Id(id) => RuleAction::DirectNic(id.clone()),
            }),
            ActionPick::Block => Ok(RuleAction::Block),
            ActionPick::Proxy => {
                let id = self
                    .node
                    .clone()
                    .ok_or_else(|| slot.typed(Cause::Local(tr::reason_missing_proxy)))?;
                Ok(RuleAction::Proxy(id))
            }
            ActionPick::Adaptive => {
                if self.candidates.is_empty() {
                    return Err(slot.typed(Cause::Local(tr::reason_no_candidates)));
                }
                let max_latency_ms = self
                    .max_latency
                    .trim()
                    .parse::<u32>()
                    .ok()
                    .filter(|value| *value > 0)
                    .ok_or_else(|| slot.typed(Cause::Local(tr::reason_latency)))?;
                Ok(RuleAction::AdaptiveGroup {
                    candidates: self.candidates.clone(),
                    fallback_direct: self.fallback,
                    max_latency_ms,
                })
            }
        }
    }

    /// The `via_nic` contribution of this action under the shared choice.
    /// Direct+nic becomes `DirectNic` (no `via_nic`); block never binds.
    pub(super) fn via_nic(&self, nic: &NicSel) -> Option<String> {
        match (self.pick, nic) {
            (ActionPick::Proxy | ActionPick::Adaptive, NicSel::Id(id)) => Some(id.clone()),
            _ => None,
        }
    }
}

/// The single egress choice shared by the TCP and UDP action selectors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum NicSel {
    Any,
    Id(String),
}

/// What one saved action effectively binds to. `Block` ignores the nic
/// entirely, so it never participates in conflict detection.
#[derive(Debug, Clone, PartialEq, Eq)]
enum NicNeed {
    Ignore,
    /// System default egress: plain `Direct`, or a proxy hop without `via_nic`.
    Default,
    Specific(String),
}

fn action_nic_need(action: &RuleAction, via_nic: Option<&str>) -> NicNeed {
    match action {
        RuleAction::DirectNic(id) => NicNeed::Specific(id.clone()),
        RuleAction::Proxy(_) | RuleAction::AdaptiveGroup { .. } => match via_nic {
            Some(id) => NicNeed::Specific(id.to_owned()),
            None => NicNeed::Default,
        },
        RuleAction::Direct => NicNeed::Default,
        RuleAction::Block => NicNeed::Ignore,
    }
}

/// Two non-block actions conflict when they demand different egresses: two
/// different adapters, or one explicit adapter against the system default.
/// A single rule-level nic choice cannot express either layout.
fn needs_differ(a: &NicNeed, b: &NicNeed) -> bool {
    use NicNeed::{Default, Ignore, Specific};
    match (a, b) {
        (Ignore, _) | (_, Ignore) => false,
        (Default, Default) => false,
        (Specific(x), Specific(y)) => x != y,
        (Default, Specific(_)) | (Specific(_), Default) => true,
    }
}

/// Hand-edited profiles can bind TCP and UDP to different adapters, which the
/// draft's single nic choice cannot represent. Such rules keep their original
/// actions until the user edits an action or nic control.
pub(super) fn nic_conflict(rule: &RoutingRule) -> bool {
    let Some(udp) = rule.udp_action.as_ref() else {
        return false;
    };
    needs_differ(
        &action_nic_need(&rule.action, rule.via_nic.as_deref()),
        &action_nic_need(udp, rule.via_nic.as_deref()),
    )
}

/// The nic the draft should show: the first explicit adapter any action
/// needs. For a conflicted rule this is only a display default — saving an
/// untouched draft restores the original trio verbatim.
pub(super) fn draft_nic(rule: &RoutingRule) -> NicSel {
    for action in [&rule.action].into_iter().chain(rule.udp_action.as_ref()) {
        if let NicNeed::Specific(id) = action_nic_need(action, rule.via_nic.as_deref()) {
            return NicSel::Id(id);
        }
    }
    NicSel::Any
}

/// UDP candidates must have UDP enabled on a supported UDP relay protocol
/// with valid credentials and cipher settings.
pub fn udp_node_ok(node: &ProxyNode) -> bool {
    node.supports_udp && node.protocol.supports_mixed_udp() && node.auth_issue().is_none()
}

#[cfg(test)]
mod udp_tests {
    use super::*;
    use proxyfilter_core::ShadowsocksCipher;

    #[test]
    fn udp_node_ok_accepts_valid_socks5_and_shadowsocks_only() {
        let mut node = ProxyNode {
            id: "s1".into(),
            name: "s1".into(),
            protocol: ProxyProtocol::Socks5,
            host: "127.0.0.1".into(),
            port: 1080,
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            supports_udp: true,
            bind_nic_id: None,
            tags: vec![],
            latency_ms: None,
            healthy: true,
        };
        assert!(udp_node_ok(&node));
        node.username = Some("user".into());
        assert!(udp_node_ok(&node));
        node.password = Some("pass".into());
        assert!(udp_node_ok(&node));
        node.username = None;
        assert!(!udp_node_ok(&node));
        node.protocol = ProxyProtocol::Shadowsocks;
        assert!(!udp_node_ok(&node));
        node.cipher = Some(ShadowsocksCipher::Aes256Gcm);
        assert!(udp_node_ok(&node));
        node.supports_udp = false;
        assert!(!udp_node_ok(&node));
    }
}

/// Resolve both selectors into the stored triple `(action, udp_action,
/// via_nic)`. Both actions share one nic, so their `via_nic` contributions
/// are identical whenever both are proxied.
pub(super) fn resolve_actions(
    tcp: &ActionSpec,
    udp: Option<&ActionSpec>,
    nic: &NicSel,
) -> Result<(RuleAction, Option<RuleAction>, Option<String>), Issue> {
    let action = tcp.to_action(nic, Slot::Action)?;
    let udp_action = udp
        .map(|spec| spec.to_action(nic, Slot::UdpAction))
        .transpose()?;
    let via_nic = tcp
        .via_nic(nic)
        .or_else(|| udp.and_then(|spec| spec.via_nic(nic)));
    Ok((action, udp_action, via_nic))
}

/// The second selector opens on a harmless kind: direct stays direct, every
/// proxied kind starts blocked because its node may lack UDP support.
pub fn default_udp_kind(tcp: ActionPick) -> ActionPick {
    match tcp {
        ActionPick::Direct => ActionPick::Direct,
        _ => ActionPick::Block,
    }
}

#[cfg(test)]
mod tests;
