//! Adaptive-group controls: candidate multi-select (the shared dropdown in
//! multi mode), latency bound and the fallback-direct switch.
use super::super::plan;
use super::nodes::{form, form_ref, node_select, Side};
use crate::i18n::rules::editor as tr;
use crate::ui::{
    components::{hint, setting_switch_row},
    rule_draft::{udp_node_ok, RuleDraft},
    ProxyFilterApp,
};
use gpui_kit::component::v_flex;
use gpui_kit::*;
use std::collections::HashSet;

/// Adaptive group: candidate multi-select plus latency bound and fallback.
pub(super) fn adaptive_picker(
    app: &ProxyFilterApp,
    draft: &RuleDraft,
    side: Side,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let Some(current) = form_ref(draft, side) else {
        return v_flex();
    };
    let mut body = v_flex()
        .gap_2()
        .child(hint(tr::candidate_nodes(), cx))
        .child(node_select(app, draft, side, true, cx))
        .child(current.adaptive.max_latency.render(tr::latency_limit(), cx));
    if side.carries_udp(draft) {
        // Stored ids may predate the UDP filter; report them honestly.
        let eligible: HashSet<String> = app
            .core
            .config
            .read()
            .proxies
            .iter()
            .filter(|node| udp_node_ok(node) || draft.udp_enable.contains(&node.id))
            .map(|node| node.id.clone())
            .collect();
        let ineligible = plan::ineligible_udp_candidates(&current.adaptive.candidates, &|id| {
            eligible.contains(id)
        });
        if ineligible > 0 {
            body = body.child(hint(tr::ineligible_candidates(ineligible), cx));
        }
    }
    body.child(setting_switch_row(
        ("adaptive-fallback", side as usize),
        tr::allow_fallback(),
        tr::fallback_hint(),
        current.adaptive.fallback,
        cx.listener(move |this, next: &bool, _, cx| {
            if let Some(draft) = this.rule.as_mut() {
                if let Some(form) = form(draft, side) {
                    form.adaptive.fallback = *next;
                    draft.touch_action();
                }
            }
            cx.notify();
        }),
        cx,
    ))
}
