//! ⑤ 出口网卡: [系统默认|指定网卡] plus the opt-in adapter list. The list
//! only appears after the user clicks 【读取网卡】; offline adapters render
//! disabled. The fixed note states the no-fallback rule verbatim.
use super::super::plan;
use crate::i18n::rules::editor as tr;
use crate::ui::tokens::BODY;
use crate::ui::{
    components::hint, controls::interface_toggle, rule_draft::RuleDraft,
    widgets::segmented::segmented, ProxyFilterApp,
};
use gpui_kit::component::{button::Button, h_flex, theme::ActiveTheme, v_flex, Disableable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{NetworkInterfaceInfo, NicMissingPolicy};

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

fn speed_label(mbps: u64) -> String {
    if mbps >= 1000 {
        format!("{:.0} Gbps", mbps as f64 / 1000.)
    } else {
        format!("{mbps} Mbps")
    }
}

fn nic_row(
    nic: &NetworkInterfaceInfo,
    index: usize,
    selected: bool,
    cx: &Context<ProxyFilterApp>,
) -> Button {
    let id = nic.id.clone();
    let name = if nic.friendly_name.is_empty() {
        nic.name.clone()
    } else {
        nic.friendly_name.clone()
    };
    let ipv4 = nic.ipv4.first().cloned().unwrap_or_default();
    let gateway = nic.gateway.clone().unwrap_or_default();
    let mut detail = vec![ipv4, gateway, speed_label(nic.speed_mbps)];
    detail.retain(|part| !part.is_empty());
    let state = if nic.is_up {
        tr::online()
    } else {
        tr::unavailable()
    };
    let inner = h_flex()
        .w_full()
        .items_center()
        .gap_2()
        .min_w_0()
        .child(
            div()
                .w(px(8.))
                .h(px(8.))
                .rounded_full()
                .flex_shrink_0()
                .bg(if nic.is_up {
                    cx.theme().success
                } else {
                    cx.theme().muted_foreground
                }),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(BODY)
                        .truncate()
                        .child(tr::nic_state(name, state)),
                )
                .when(!detail.is_empty(), |col| {
                    col.child(hint(detail.join(" · "), cx))
                }),
        );
    // The segmented control already owns ("rule-nic", 0/1); adapter rows
    // need their own id space or the first two buttons would collide.
    let mut button = Button::new(("rule-nic-row", index))
        .w_full()
        .h_auto()
        .min_h(crate::ui::tokens::CONTROL_H)
        .py_1()
        .child(inner);
    if selected {
        let primary = cx.theme().primary;
        button = button.bg(primary.opacity(0.16)).border_color(primary);
    }
    if !nic.is_up {
        return button.disabled(true);
    }
    button.on_click(cx.listener(move |this, _, _, cx| {
        if let Some(draft) = this.rule.as_mut() {
            draft.nic_any = false;
            draft.nic_id = Some(id.clone());
            draft.touch_action();
        }
        cx.notify();
    }))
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
            .child(interface_toggle(app, cx))
            .when(app.interfaces.is_none(), |panel| {
                panel.child(hint(tr::nic_read_hint(), cx))
            })
            .children(
                app.adapters()
                    .iter()
                    .enumerate()
                    .map(|(i, nic)| {
                        nic_row(
                            nic,
                            i,
                            !draft.nic_any && draft.nic_id.as_deref() == Some(nic.id.as_str()),
                            cx,
                        )
                    })
                    .collect::<Vec<_>>(),
            )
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
