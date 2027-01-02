//! Pure conversion between the editable action draft and `RuleAction` plus
//! the rule-level `via_nic`. The single egress choice maps four ways:
//! direct+nic → `DirectNic(id)`, proxy/adaptive+nic → `via_nic=Some(id)`,
//! block ignores the nic, and no nic leaves every field `None`.
use super::validation::{Cause, Issue, Slot};
use crate::i18n::rule_editor as tr;
#[cfg(test)]
use proxyfilter_core::ProxyProtocol;
use proxyfilter_core::{ProxyNode, RoutingRule, RuleAction, UdpEgress};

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

/// The rule's egress choice: the TCP side's, which UDP follows unless told otherwise.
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

/// Where the UDP action leaves, relative to the rule's own egress choice.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum UdpNic {
    /// The same choice as TCP.
    #[default]
    Follow,
    /// No rule-level adapter for UDP.
    System,
    /// A rule-level adapter of its own; `None` until the user picks one.
    Adapter(Option<String>),
}

/// The nic the draft shows for the rule: what TCP asks for. A blocked TCP
/// side has no say, so the UDP action's adapter is shown instead.
pub(super) fn draft_nic(rule: &RoutingRule) -> NicSel {
    let need = match action_nic_need(&rule.action, rule.via_nic.as_deref()) {
        NicNeed::Ignore if rule.udp_egress.is_none() => {
            rule.udp_action.as_ref().map_or(NicNeed::Ignore, |udp| {
                action_nic_need(udp, rule.via_nic.as_deref())
            })
        }
        need => need,
    };
    match need {
        NicNeed::Specific(id) => NicSel::Id(id),
        NicNeed::Default | NicNeed::Ignore => NicSel::Any,
    }
}

/// The UDP side's adapter choice as the saved rule expresses it.
pub(super) fn draft_udp_nic(rule: &RoutingRule) -> UdpNic {
    let Some(udp) = rule.udp_action.as_ref() else {
        return UdpNic::Follow;
    };
    match &rule.udp_egress {
        Some(UdpEgress::System) => return UdpNic::System,
        Some(UdpEgress::Nic(id)) => return UdpNic::Adapter(Some(id.clone())),
        None => {}
    }
    match (
        action_nic_need(udp, rule.via_nic.as_deref()),
        draft_nic(rule),
    ) {
        (NicNeed::Specific(id), NicSel::Id(shared)) if id == shared => UdpNic::Follow,
        (NicNeed::Specific(id), _) => UdpNic::Adapter(Some(id)),
        (NicNeed::Default, NicSel::Id(_)) => UdpNic::System,
        _ => UdpNic::Follow,
    }
}

/// UDP candidates must have UDP enabled on a supported UDP relay protocol
/// with valid credentials and cipher settings.
pub fn udp_node_ok(node: &ProxyNode) -> bool {
    udp_fit(node) == UdpFit::Ready
}

#[cfg(test)]
mod udp_tests {
    use super::*;
    use proxyfilter_core::ShadowsocksCipher;

    #[test]
    fn udp_node_ok_accepts_valid_socks5_and_shadowsocks_only() {
        let mut node = ProxyNode {
            ipsec_psk: None,
            id: "s1".into(),
            name: "s1".into(),
            protocol: ProxyProtocol::Socks5,
            host: "127.0.0.1".into(),
            port: 1080,
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            tls_fragment: false,
            supports_udp: true,
            bind_nic_id: None,
            dns: Vec::new(),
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

/// The stored form of both selectors and their adapter choices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Resolved {
    pub action: RuleAction,
    pub udp_action: Option<RuleAction>,
    pub via_nic: Option<String>,
    pub udp_egress: Option<UdpEgress>,
}

/// Resolve both selectors into what the rule stores. A following UDP side
/// shares `via_nic`; one with its own choice keeps it in `DirectNic` when
/// direct and in `udp_egress` when proxied.
pub(super) fn resolve_actions(
    tcp: &ActionSpec,
    udp: Option<(&ActionSpec, &UdpNic)>,
    nic: &NicSel,
) -> Result<Resolved, Issue> {
    let mut resolved = Resolved {
        action: tcp.to_action(nic, Slot::Action)?,
        udp_action: None,
        via_nic: tcp.via_nic(nic),
        udp_egress: None,
    };
    let Some((spec, udp_nic)) = udp else {
        return Ok(resolved);
    };
    // The UDP adapter is decided here alone, never by a loaded `DirectNic`.
    let spec = ActionSpec {
        direct_nic: None,
        ..spec.clone()
    };
    let own = match udp_nic {
        _ if spec.pick == ActionPick::Block => None,
        UdpNic::Follow => None,
        UdpNic::System => Some(NicSel::Any),
        UdpNic::Adapter(Some(id)) => Some(NicSel::Id(id.clone())),
        UdpNic::Adapter(None) => return Err(Slot::Nic.issue(tr::reason_nic)),
    };
    let udp_action = spec.to_action(own.as_ref().unwrap_or(nic), Slot::UdpAction)?;
    match own {
        None => resolved.via_nic = resolved.via_nic.or_else(|| spec.via_nic(nic)),
        Some(own) if matches!(spec.pick, ActionPick::Proxy | ActionPick::Adaptive) => {
            resolved.udp_egress = Some(match own {
                NicSel::Any => UdpEgress::System,
                NicSel::Id(id) => UdpEgress::Nic(id),
            });
        }
        Some(_) => {}
    }
    resolved.udp_action = Some(udp_action);
    Ok(resolved)
}

/// Whether a node can carry a rule's UDP, and what stands in the way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UdpFit {
    Ready,
    /// The protocol can relay UDP but the node has it switched off.
    Disabled,
    /// HTTP, HTTPS and SOCKS4a tunnel TCP only.
    Protocol,
    /// The credentials or cipher settings cannot be dialed.
    Credentials,
}

pub fn udp_fit(node: &ProxyNode) -> UdpFit {
    if !node.protocol.supports_mixed_udp() {
        UdpFit::Protocol
    } else if node.auth_issue().is_some() {
        UdpFit::Credentials
    } else if !node.supports_udp {
        UdpFit::Disabled
    } else {
        UdpFit::Ready
    }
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
