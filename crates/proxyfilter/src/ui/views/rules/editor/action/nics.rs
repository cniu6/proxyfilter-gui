//! ⑤ 出口网卡: [系统默认|指定网卡] plus the opt-in adapter list, and the UDP
//! split's own [同 TCP|系统默认|指定网卡]. The list only appears after the
//! user clicks 【选择网卡】; offline adapters render disabled.
use super::super::plan;
use super::nic_cards;
use super::nodes::Side;
use crate::i18n::rules::editor as tr;
use crate::ui::{
    components::hint,
    controls::interface_toggle,
    rule_draft::{RuleDraft, UdpNic},
    widgets::segmented::segmented,
    ProxyFilterApp,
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

/// Any non-block action can carry an egress nic. The rule's picker has
/// nothing to bind when TCP is blocked and UDP is blocked or chooses for itself.
pub(super) fn visible(draft: &RuleDraft) -> bool {
    plan::nic_picker_enabled(draft.action.kind)
        || (draft.udp_nic == UdpNic::Follow
            && draft
                .udp
                .as_ref()
                .is_some_and(|udp| plan::nic_picker_enabled(udp.kind)))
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
            .child(hint(
                if draft.udp.is_some() {
                    tr::tcp_egress_nic()
                } else {
                    tr::egress_nic()
                },
                cx,
            ))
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
            .child(nic_cards::grid(app, draft, Side::Tcp, cx))
            .child(missing_policy(draft, cx));
    }
    body
}

/// What happens when a chosen adapter is gone. One setting per rule, so it
/// covers the TCP and the UDP choice alike.
fn missing_policy(draft: &RuleDraft, cx: &Context<ProxyFilterApp>) -> Div {
    v_flex()
        .gap_2()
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
        ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UdpPick {
    Follow,
    System,
    Adapter,
}

/// The UDP split's own egress choice, inside the UDP panel.
pub(super) fn render_udp(
    app: &ProxyFilterApp,
    draft: &RuleDraft,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let picked = match &draft.udp_nic {
        UdpNic::Follow => UdpPick::Follow,
        UdpNic::System => UdpPick::System,
        UdpNic::Adapter(_) => UdpPick::Adapter,
    };
    let mut body = v_flex().gap_2().child(
        h_flex()
            .gap_2()
            .items_center()
            .flex_wrap()
            .child(hint(tr::udp_egress_nic(), cx))
            .child(segmented(
                "rule-udp-nic",
                &[
                    (UdpPick::Follow, tr::udp_nic_follow()),
                    (UdpPick::System, tr::system_default()),
                    (UdpPick::Adapter, tr::select_nic()),
                ],
                picked,
                |this, pick, _, _| {
                    if let Some(draft) = this.rule.as_mut() {
                        draft.udp_nic = match pick {
                            UdpPick::Follow => UdpNic::Follow,
                            UdpPick::System => UdpNic::System,
                            UdpPick::Adapter => UdpNic::Adapter(None),
                        };
                        draft.touch_action();
                    }
                },
                cx,
            )),
    );
    if picked != UdpPick::Adapter {
        return body;
    }
    // The adapter list and its toggle are shared; the picker above already
    // shows the toggle when it lists adapters itself.
    let listed_above = visible(draft) && !draft.nic_any;
    if !listed_above {
        body = body.child(h_flex().child(interface_toggle(app, cx)));
    }
    body = body
        .when(app.interfaces.is_none(), |panel| {
            panel.child(hint(tr::nic_read_hint(), cx))
        })
        .child(nic_cards::grid(app, draft, Side::Udp, cx));
    if !listed_above {
        body = body.child(missing_policy(draft, cx));
    }
    body
}
