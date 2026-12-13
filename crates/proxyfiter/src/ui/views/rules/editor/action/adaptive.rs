//! Adaptive-group controls: candidate multi-select (the shared node list in
//! multi mode), latency bound and the fallback-direct switch.
use super::super::plan;
use super::nodes::{form, form_ref, node_list, Side};
use crate::ui::{
    components::{hint, setting_switch_row},
    rule_draft::{udp_node_ok, RuleDraft},
    ProxyFiterApp,
};
use gpui_kit::component::v_flex;
use gpui_kit::*;
use std::collections::HashSet;

/// Adaptive group: candidate multi-select plus latency bound and fallback.
pub(super) fn adaptive_picker(
    app: &ProxyFiterApp,
    draft: &RuleDraft,
    side: Side,
    cx: &Context<ProxyFiterApp>,
) -> Div {
    let Some(current) = form_ref(draft, side) else {
        return v_flex();
    };
    let mut body = v_flex()
        .gap_2()
        .child(hint("候选节点（可多选）", cx))
        .child(node_list(app, draft, side, true, cx))
        .child(
            current
                .adaptive
                .max_latency
                .render("延迟上限（毫秒，>0）", cx),
        );
    if side.is_udp() {
        // Stored ids may predate the UDP filter; report them honestly.
        let eligible: HashSet<String> = app
            .core
            .config
            .read()
            .proxies
            .iter()
            .filter(|node| udp_node_ok(node))
            .map(|node| node.id.clone())
            .collect();
        let ineligible = plan::ineligible_udp_candidates(&current.adaptive.candidates, &|id| {
            eligible.contains(id)
        });
        if ineligible > 0 {
            body = body.child(hint(
                format!("{ineligible} 个已存候选不符合 UDP 上游要求，保存时会保留。"),
                cx,
            ));
        }
    }
    body.child(setting_switch_row(
        ("adaptive-fallback", side as usize),
        "允许回退直连",
        "仅当至少一个候选已测且全部失败/超限时才允许；未测或未知不会回退直连。",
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
