//! Quick-control strip for the right-hand rule detail sidebar: inline enable
//! switch, protocol selector, one-click Top/Bottom, and jump-to-preview.
use super::super::nav_state::{self, ActionState, RowAction};
use super::super::rows::RuleRow;
use super::super::{batch, batch_popovers};
use crate::i18n::rules::{self as rules_tr, list as tr};
use crate::ui::tokens::CAPTION;
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::segmented::segmented;
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::Button, h_flex, switch::Switch, theme::ActiveTheme, v_flex, Disableable, Sizable,
};
use gpui_kit::*;
use proxyfilter_core::{Move, TransportProtocol};

/// Header enable/disable switch for the selected rule (or Default rule).
pub(super) fn enable_switch(row: &RuleRow, locked: bool, cx: &Context<ProxyFilterApp>) -> Switch {
    let id = row.id.clone();
    let is_default = row.is_default;
    Switch::new(SharedString::from(format!("detail-enabled-{id}")))
        .checked(row.enabled)
        .xsmall()
        .disabled(locked)
        .accessibility_label(rules_tr::enable_rule(&row.name))
        .on_change(cx.listener(move |this, value, window, cx| {
            let rid = id.clone();
            let enabled = *value;
            this.change_config(
                rules_tr::updated(),
                window,
                cx,
                move |cfg| {
                    if is_default {
                        cfg.default_rule_enabled = enabled;
                    } else if let Some(target) = cfg.rules.iter_mut().find(|r| r.id == rid) {
                        target.enabled = enabled;
                    }
                },
                |_, _, _| {},
            );
            cx.notify();
        }))
}

/// Quick controls shown in the right-hand sidebar (`wide == false`).
pub(super) fn section(
    app: &ProxyFilterApp,
    row: &RuleRow,
    state: &ActionState,
    locked: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let theme = cx.theme();
    let proto_id = row.id.clone();
    let proto_ctrl = segmented(
        "detail-proto-seg",
        &[
            (TransportProtocol::Any, tr::any()),
            (TransportProtocol::Tcp, TransportProtocol::Tcp.label()),
            (TransportProtocol::Udp, TransportProtocol::Udp.label()),
        ],
        row.protocol,
        move |this, next_proto, window, cx| {
            if locked || next_proto == row_proto_current(this, &proto_id) {
                return;
            }
            let rid = proto_id.clone();
            this.change_config(
                rules_tr::batch_proto_updated(),
                window,
                cx,
                move |cfg| {
                    batch::apply_protocol(cfg, std::slice::from_ref(&rid), next_proto);
                },
                |_, _, _| {},
            );
            cx.notify();
        },
        cx,
    );

    let top_reason = nav_state::disabled_reason_for(state, row.is_default, RowAction::Top);
    let bottom_reason = nav_state::disabled_reason_for(state, row.is_default, RowAction::Bottom);
    let top_id = row.id.clone();
    let bottom_id = row.id.clone();

    let first_app = row.apps.first().cloned().unwrap_or_default();
    let first_host = row
        .hosts
        .first()
        .map(|h| h.text.clone())
        .unwrap_or_default();
    let first_port = row.ports.first().cloned().unwrap_or_default();
    let rule_proto = row.protocol;

    let mut row_btns = h_flex()
        .items_center()
        .gap_1p5()
        .flex_wrap()
        .child(
            Button::new("detail-move-top")
                .dense()
                .text_label(rules_tr::detail_top())
                .disabled(top_reason.is_some())
                .tooltip(top_reason.unwrap_or(rules_tr::move_top()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.reorder_rule(&top_id, Move::Top, window, cx);
                })),
        )
        .child(
            Button::new("detail-move-bottom")
                .dense()
                .text_label(rules_tr::detail_bottom())
                .disabled(bottom_reason.is_some())
                .tooltip(bottom_reason.unwrap_or(rules_tr::move_bottom()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.reorder_rule(&bottom_id, Move::Bottom, window, cx);
                })),
        )
        .child(
            Button::new("detail-preview-rule")
                .dense()
                .icon(AssetIcon::Play)
                .text_label(rules_tr::detail_preview_rule())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.rule_screen.preview = true;
                    this.tester.prefill(
                        &first_app,
                        &first_host,
                        &first_port,
                        rule_proto,
                        window,
                        cx,
                    );
                    cx.notify();
                })),
        );

    if !row.is_default {
        let gid = row.id.clone();
        row_btns = row_btns.child(
            batch_popovers::batch_group_trigger(
                app,
                Button::new("detail-group-btn")
                    .dense()
                    .icon(AssetIcon::Folder)
                    .text_label(rules_tr::batch_move_group()),
                locked,
                cx,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    let rev = this.rule_revision();
                    this.rule_batch.clear_selection();
                    this.rule_batch.toggle(&gid, false, &[gid.as_str()], rev);
                    cx.notify();
                }),
            ),
        );
    }

    v_flex()
        .gap_1p5()
        .pt_1()
        .border_t_1()
        .border_color(theme.border)
        .child(
            div()
                .text_size(CAPTION)
                .text_color(theme.muted_foreground)
                .child(rules_tr::detail_quick()),
        )
        .child(proto_ctrl)
        .child(row_btns)
}

fn row_proto_current(app: &ProxyFilterApp, id: &str) -> TransportProtocol {
    app.core
        .config
        .read()
        .rules
        .iter()
        .find(|r| r.id == id)
        .map_or(TransportProtocol::Any, |r| r.protocol)
}
