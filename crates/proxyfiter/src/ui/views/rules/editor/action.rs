//! ⑤ 协议与动作: protocol choice, the four action kinds, per-kind pickers,
//! the shared egress nic and the optional TCP/UDP split. The default-action
//! draft renders only the action part — its model has no protocol, nic or
//! UDP fields.
mod adaptive;
mod nics;
mod nodes;

use self::nodes::{form_ref, Side};
use super::chips::annotate;
use super::plan;
use crate::i18n::rules::editor as tr;
use crate::ui::{
    components::{hint, section_header, setting_switch_row},
    fields::choice,
    rule_draft::{default_udp_kind, ActionDraft, ActionPick, RuleDraft},
    widgets::segmented::segmented,
    ProxyFiterApp,
};
use gpui_kit::component::{h_flex, theme::ActiveTheme, v_flex, IconName};
use gpui_kit::*;
use proxyfiter_core::TransportProtocol;

fn kinds() -> [(ActionPick, &'static str); 4] {
    [
        (ActionPick::Direct, tr::direct()),
        (ActionPick::Block, tr::block()),
        (ActionPick::Proxy, tr::proxy()),
        (ActionPick::Adaptive, tr::adaptive()),
    ]
}

/// [TCP+UDP][仅 TCP][仅 UDP] plus a locked 「保留原值」 chip for legacy
/// Quic/Icmp rules — the stored protocol is never silently rewritten.
fn protocol_row(draft: &RuleDraft, cx: &Context<ProxyFiterApp>) -> Div {
    let options = [
        (TransportProtocol::Any, "TCP+UDP"),
        (TransportProtocol::Tcp, tr::tcp_only()),
        (TransportProtocol::Udp, tr::udp_only()),
    ];
    let mut row = h_flex()
        .gap_2()
        .items_center()
        .flex_wrap()
        .child(hint(tr::protocol(), cx));
    for (i, (protocol, label)) in options.into_iter().enumerate() {
        row = row.child(
            choice(("rule-proto", i), label, draft.protocol == protocol, cx).on_click(cx.listener(
                move |this, _, _, cx| {
                    if let Some(d) = &mut this.rule {
                        d.protocol = protocol;
                        if !plan::protocol_keeps_udp(protocol) && d.udp.is_some() {
                            d.udp = None;
                            d.touch_action();
                            this.message(tr::proto_cleared_udp());
                        }
                    }
                    cx.notify();
                },
            )),
        );
    }
    if !matches!(
        draft.protocol,
        TransportProtocol::Any | TransportProtocol::Tcp | TransportProtocol::Udp
    ) {
        row = row.child(choice(
            "rule-proto-legacy",
            tr::keep_original(draft.protocol.label()),
            true,
            cx,
        ));
    }
    row
}

fn kind_row(side: Side, selected: ActionPick, cx: &Context<ProxyFiterApp>) -> Div {
    segmented(
        match side {
            Side::Tcp => "rule-kind-tcp",
            Side::Udp => "rule-kind-udp",
        },
        &kinds(),
        selected,
        move |this, kind, _, _| {
            if let Some(draft) = this.rule.as_mut() {
                match side {
                    Side::Tcp => draft.action.kind = kind,
                    Side::Udp => {
                        if let Some(udp) = &mut draft.udp {
                            udp.kind = kind;
                        }
                    }
                }
                draft.touch_action();
            }
        },
        cx,
    )
}

/// Kind segmented control plus the picker that kind needs.
fn action_block(
    app: &ProxyFiterApp,
    draft: &RuleDraft,
    side: Side,
    cx: &Context<ProxyFiterApp>,
) -> Div {
    let Some(form) = form_ref(draft, side) else {
        return v_flex();
    };
    let kind = form.kind;
    let block = v_flex().gap_2().child(kind_row(side, kind, cx));
    match kind {
        ActionPick::Proxy => block.child(annotate(
            nodes::proxy_picker(app, draft, side, cx),
            draft,
            side.slot(),
            cx,
        )),
        ActionPick::Adaptive => block.child(annotate(
            adaptive::adaptive_picker(app, draft, side, cx),
            draft,
            side.slot(),
            cx,
        )),
        _ => block,
    }
}

/// Hand-edited rules can bind TCP and UDP to different adapters, which the
/// single nic choice cannot express; originals stay until the user edits.
fn conflict_bar(cx: &Context<ProxyFiterApp>) -> Div {
    h_flex()
        .items_center()
        .gap_1()
        .p_2()
        .rounded(px(6.))
        .border_1()
        .border_color(cx.theme().warning.opacity(0.6))
        .child(IconName::CircleAlert)
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().warning)
                .child(tr::split_nic_warning()),
        )
}

/// 「UDP 使用不同动作」 plus the second selector while it is on.
fn udp_block(app: &ProxyFiterApp, draft: &RuleDraft, cx: &Context<ProxyFiterApp>) -> Div {
    let mut block = v_flex().gap_2().child(setting_switch_row(
        "udp-split",
        tr::udp_separate(),
        tr::udp_only_hint(),
        draft.udp.is_some(),
        cx.listener(|this, _, window, cx| {
            if let Some(d) = &mut this.rule {
                if d.udp.is_some() {
                    d.udp = None;
                } else {
                    let kind = default_udp_kind(d.action.kind);
                    d.udp = Some(ActionDraft::new(kind, window, cx));
                }
                d.touch_action();
            }
            cx.notify();
        }),
        cx,
    ));
    if draft.udp.is_some() {
        block =
            block
                .child(hint(tr::udp_action(), cx))
                .child(action_block(app, draft, Side::Udp, cx));
    }
    block
}

pub(super) fn render(app: &ProxyFiterApp, draft: &RuleDraft, cx: &Context<ProxyFiterApp>) -> Div {
    let (title, subtitle) = plan::heading(plan::Section::Action, draft.is_default);
    let mut body = v_flex().gap_3();
    if !draft.is_default {
        body = body.child(protocol_row(draft, cx));
        if draft.nic_conflict() && !draft.action_touched {
            body = body.child(conflict_bar(cx));
        }
    }
    body = body.child(action_block(app, draft, Side::Tcp, cx));
    if !draft.is_default {
        body = body.child(nics::render(app, draft, cx));
        if plan::udp_split_visible(draft.protocol) {
            body = body.child(udp_block(app, draft, cx));
        }
    }
    v_flex()
        .gap_2()
        .child(section_header(title, subtitle, None, cx))
        .child(body)
}
