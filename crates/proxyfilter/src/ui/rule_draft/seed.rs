//! Pre-filled drafts from picker rows and rule templates. A seed only opens
//! the editor; nothing reaches the policy until the user saves.
#[cfg(test)]
use super::action::ActionSpec;
use super::draft::{PlaceChoice, RuleDraft};
#[cfg(test)]
use super::validation::{blank, Values};
#[cfg(test)]
use crate::ui::fields::fresh_id;
use gpui_kit::*;
#[cfg(test)]
use proxyfilter_core::RoutingRule;
use proxyfilter_core::{RuleAction, TransportProtocol};

/// Everything needed to open a pre-filled new-rule draft. The `;`-separated
/// text fields use the same codec as the editor inputs.
#[derive(Clone)]
pub(in crate::ui) struct RuleSeed {
    pub name: String,
    pub apps: String,
    pub hosts: String,
    pub ports: String,
    pub protocol: TransportProtocol,
    pub action: RuleAction,
    pub place: PlaceChoice,
}

impl RuleDraft {
    /// Same lifecycle as `build` for a brand-new draft; `place` comes from
    /// the seed (templates and connection picks insert at the top).
    pub(super) fn build_seeded(
        seed: RuleSeed,
        window: &mut Window,
        cx: &mut Context<crate::ui::ProxyFilterApp>,
    ) -> Self {
        Self::assemble(
            None,
            seed.name,
            "0".to_owned(),
            seed.apps,
            seed.hosts,
            seed.ports,
            seed.protocol,
            true,
            seed.action,
            seed.place,
            window,
            cx,
        )
    }
}

/// Test/support conversion: run the seed through the same `Values::apply`
/// path the editor submit uses, so tests validate what the user would save.
#[cfg(test)]
pub(in crate::ui) fn rule_from_seed(seed: &RuleSeed) -> RoutingRule {
    Values {
        name: seed.name.clone(),
        group: String::new(),
        tags: String::new(),
        priority: "0".into(),
        enabled: true,
        apps: seed.apps.clone(),
        hosts: seed.hosts.clone(),
        ports: seed.ports.clone(),
        protocol: seed.protocol,
        action: ActionSpec::from_action(&seed.action),
        udp: None,
        nic_any: true,
        nic_id: None,
        udp_nic: Default::default(),
        nic_missing_policy: proxyfilter_core::NicMissingPolicy::FallbackDirect,
        legacy_and_accepted: false,
    }
    .apply(blank(fresh_id("rule")), false)
    .expect("a RuleSeed only carries values the submit path accepts")
}
