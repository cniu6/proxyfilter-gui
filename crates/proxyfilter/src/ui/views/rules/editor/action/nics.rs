//! ⑤ 出口网卡: [系统默认|指定网卡] plus the opt-in adapter list. The list
//! only appears after the user clicks 【选择网卡】; offline adapters render
//! disabled. The fixed note states the no-fallback rule verbatim.
use super::super::plan;
use super::nic_cards;
use crate::i18n::rules::editor as tr;
use crate::ui::{
    components::hint, controls::interface_toggle, rule_draft::RuleDraft,
    widgets::segmented::segmented, ProxyFilterApp,
};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::NicMissingPolicy;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NicPick {
    System,
    Adapter,
}

/// Any non-block action can carry an egress nic; a rule that is block on
/// both sides has nothing for the picker to bind.
pub(super) fn visible(draft: &RuleDraft) -> bool {
    plan::nic_picker_enabled(draft.action.kind)
        || draft
            .udp
            .as_ref()
            .is_some_and(|udp| plan::nic_picker_enabled(udp.kind))
}

pub(super) fn render(app: &ProxyFilterApp, draft: &RuleDraft, cx: &Context<ProxyFilterApp>) -> Div {
    if !visible(draft) {
        return v_flex().gap_1().child(hint(tr::block_nic_hint(), cx));
    }
    let picked = if draft.nic_any {
        NicPick::System
    } else {
        NicPick::Adapter
    };
    let mut body = v_flex().gap_2().child(
        h_flex()
            .gap_2()
            .items_center()
            .flex_wrap()
            .child(hint(tr::egress_nic(), cx))
            .child(segmented(
                "rule-nic",
                &[
                    (NicPick::System, tr::system_default()),
                    (NicPick::Adapter, tr::select_nic()),
                ],
                picked,
                |this, pick, _, _| {
                    if let Some(draft) = this.rule.as_mut() {
                        draft.nic_any = pick == NicPick::System;
                        // 「系统默认」 resolves through NicSel::Any, which
                        // would resurrect a stale loaded DirectNic id.
                        draft.action.direct_nic = None;
                        if let Some(udp) = &mut draft.udp {
                            udp.direct_nic = None;
                        }
                        draft.touch_action();
                    }
                },
                cx,
            )),
    );
    if !draft.nic_any {
        body = body
            // A row of its own keeps the button from stretching across the editor.
            .child(h_flex().child(interface_toggle(app, cx)))
            .when(app.interfaces.is_none(), |panel| {
                panel.child(hint(tr::nic_read_hint(), cx))
            })
            .child(nic_cards::grid(app, draft, cx))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(hint(tr::nic_missing_label(), cx))
                    .child(segmented(
                        "rule-nic-missing-policy",
                        &[
                            (NicMissingPolicy::FallbackDirect, tr::nic_missing_fallback()),
                            (NicMissingPolicy::Block, tr::nic_missing_block()),
                        ],
                        draft.nic_missing_policy,
                        |this, policy, _, _| {
                            if let Some(draft) = this.rule.as_mut() {
                                draft.nic_missing_policy = policy;
                                draft.touch_action();
                            }
                        },
                        cx,
                    )),
            )
            .child(hint(
                match draft.nic_missing_policy {
                    NicMissingPolicy::FallbackDirect => tr::nic_fallback_hint(),
                    NicMissingPolicy::Block => tr::nic_fail_hint(),
                },
                cx,
            ));
    }
    body
}
