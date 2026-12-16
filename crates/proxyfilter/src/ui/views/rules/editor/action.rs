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
use crate::ui::tokens::{BODY, CAPTION};
use crate::ui::widgets::control::ControlExt;
use crate::ui::{
    components::{hint, section_header, setting_switch_row},
    fields::choice,
    rule_draft::{default_udp_kind, udp_node_ok, ActionDraft, ActionPick, RuleDraft},
    widgets::segmented::segmented,
    ProxyFilterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, Icon, IconName, Sizable, StyledExt,
};
use gpui_kit::*;
use proxyfilter_core::TransportProtocol;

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
fn protocol_row(draft: &RuleDraft, cx: &Context<ProxyFilterApp>) -> Div {
    let options = [
        (TransportProtocol::Any, "TCP+UDP"),
        (TransportProtocol::Tcp, tr::tcp_only()),
        (TransportProtocol::Udp, tr::udp_only()),
    ];
    let mut row = h_flex()
        .gap_2()
        .items_center()
        .flex_wrap()
        .child(hint(tr::protocol(), cx))
        .child(segmented(
            "rule-editor-proto",
            &options,
            draft.protocol,
            |this, protocol, _, _| {
                if let Some(d) = &mut this.rule {
                    d.protocol = protocol;
                    if !plan::protocol_keeps_udp(protocol) && d.udp.is_some() {
                        d.udp = None;
                        d.touch_action();
                        this.message(tr::proto_cleared_udp());
                    }
                }
            },
            cx,
        ));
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

fn kind_row(side: Side, selected: ActionPick, cx: &Context<ProxyFilterApp>) -> Div {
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
    app: &ProxyFilterApp,
    draft: &RuleDraft,
    side: Side,
    cx: &Context<ProxyFilterApp>,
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
fn conflict_bar(cx: &Context<ProxyFilterApp>) -> Div {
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
                .text_size(CAPTION)
                .text_color(cx.theme().warning)
                .child(tr::split_nic_warning()),
        )
}

fn tcp_lacks_udp_capability(app: &ProxyFilterApp, draft: &RuleDraft) -> bool {
    let cfg = app.core.config.read();
    match draft.action.kind {
        ActionPick::Proxy => {
            let Some(id) = draft.action.node.as_deref() else {
                return false;
            };
            if let Some(node) = cfg.proxies.iter().find(|n| n.id == id) {
                return !udp_node_ok(node);
            }
            if let Some(group) = cfg.proxy_groups.iter().find(|g| g.id == id) {
                return !group.members.is_empty()
                    && !group.members.iter().any(|mid| {
                        cfg.proxies
                            .iter()
                            .find(|n| n.id == *mid)
                            .is_some_and(udp_node_ok)
                    });
            }
            false
        }
        ActionPick::Adaptive => {
            !draft.action.adaptive.candidates.is_empty()
                && !draft.action.adaptive.candidates.iter().any(|id| {
                    cfg.proxies
                        .iter()
                        .find(|n| n.id == *id)
                        .is_some_and(udp_node_ok)
                })
        }
        ActionPick::Direct | ActionPick::Block => false,
    }
}

/// Rich Per-Protocol UDP policy card with mode segmented switch, scenario copy,
/// 1-click QUIC/Direct presets, and UDP capability warning on TCP upstream.
fn udp_block(app: &ProxyFilterApp, draft: &RuleDraft, cx: &Context<ProxyFilterApp>) -> Div {
    let theme = cx.theme().clone();
    let split = draft.udp.is_some();
    let block_quic_active = draft
        .udp
        .as_ref()
        .is_some_and(|u| u.kind == ActionPick::Block);
    let direct_udp_active = draft
        .udp
        .as_ref()
        .is_some_and(|u| u.kind == ActionPick::Direct);

    let mode_switch = segmented(
        "udp-split-mode",
        &[(false, tr::udp_same_mode()), (true, tr::udp_split_mode())],
        split,
        |this, want_split, window, _cx| {
            if let Some(d) = &mut this.rule {
                if want_split && d.udp.is_none() {
                    let kind = default_udp_kind(d.action.kind);
                    d.udp = Some(ActionDraft::new(kind, window, _cx));
                    d.touch_action();
                } else if !want_split && d.udp.is_some() {
                    d.udp = None;
                    d.touch_action();
                }
            }
        },
        cx,
    );

    let header = h_flex()
        .items_start()
        .justify_between()
        .gap_3()
        .flex_wrap()
        .child(
            v_flex()
                .flex_1()
                .min_w(px(220.))
                .gap_0p5()
                .child(
                    div()
                        .text_size(BODY)
                        .font_semibold()
                        .child(tr::udp_strategy_title()),
                )
                .child(hint(tr::udp_strategy_desc(), cx)),
        )
        .child(mode_switch);

    let preset_btn =
        |id: &'static str, label: &'static str, kind: ActionPick, active: bool| -> Button {
            let mut btn = Button::new(id);
            if active {
                btn = btn.primary();
            }
            btn.text_label(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(d) = &mut this.rule {
                        d.udp = Some(ActionDraft::new(kind, window, cx));
                        d.touch_action();
                    }
                    cx.notify();
                }))
        };

    let presets = h_flex()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(preset_btn(
            "udp-preset-block-quic",
            tr::udp_preset_block_quic(),
            ActionPick::Block,
            block_quic_active,
        ))
        .child(preset_btn(
            "udp-preset-direct",
            tr::udp_preset_direct(),
            ActionPick::Direct,
            direct_udp_active,
        ));

    let mut block = v_flex()
        .gap_2p5()
        .p_3()
        .rounded(px(8.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.secondary.opacity(0.45))
        .child(header)
        .child(presets);

    if !split && tcp_lacks_udp_capability(app, draft) {
        block = block.child(
            h_flex()
                .items_center()
                .gap_1p5()
                .p_2()
                .rounded(px(6.))
                .border_1()
                .border_color(theme.warning.opacity(0.6))
                .bg(theme.warning.opacity(0.08))
                .child(
                    Icon::new(IconName::CircleAlert)
                        .with_size(px(14.))
                        .text_color(theme.warning),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(CAPTION)
                        .text_color(theme.warning)
                        .child(tr::udp_no_cap_warn()),
                ),
        );
    }

    if draft.udp.is_some() {
        block = block
            .child(div().h(px(1.)).w_full().bg(theme.border.opacity(0.7)))
            .child(hint(tr::udp_action(), cx))
            .child(action_block(app, draft, Side::Udp, cx));
    }
    block
}

pub(super) fn render(app: &ProxyFilterApp, draft: &RuleDraft, cx: &Context<ProxyFilterApp>) -> Div {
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
    let mut root = v_flex().gap_2();
    if draft.is_default {
        root = root
            .child(setting_switch_row(
                "default-rule-enabled-draft",
                tr::enabled_switch(),
                tr::disabled_hint(),
                draft.enabled,
                cx.listener(|this, next: &bool, _, cx| {
                    if let Some(d) = &mut this.rule {
                        d.enabled = *next;
                    }
                    cx.notify();
                }),
                cx,
            ))
            .child(div().border_t_1().border_color(cx.theme().border).my_1());
    }
    root.child(section_header(title, subtitle, None, cx))
        .child(body)
}
