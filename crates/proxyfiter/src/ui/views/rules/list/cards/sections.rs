//! Middle sections of a card: the action/protocol/hit line and the three
//! labelled chip rows for applications, hosts and ports.
use super::super::super::rows::{HostLogic, RuleRow};
use super::super::hit_bar;
use crate::i18n::rules::list as tr;
use crate::ui::components::hint;
use crate::ui::widgets::chips::{chip_list, text_chip_list};
use crate::ui::widgets::pill::{action_pill, tag_pill, TagTone};
use crate::ui::ProxyFiterApp;
use gpui_kit::component::{h_flex, theme::ActiveTheme, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::TransportProtocol;

/// Chips per condition row before folding into 「+N」.
const CONDITION_CHIPS: usize = 6;

/// Action capsule first, then nic/UDP/protocol pills and the hit bar.
pub(super) fn action_line(row: &RuleRow, cx: &Context<ProxyFiterApp>) -> Div {
    let proto = if row.protocol == TransportProtocol::Any {
        tr::all()
    } else {
        row.protocol.label()
    };
    h_flex()
        .items_center()
        .gap_1()
        .flex_wrap()
        .px_3()
        .pt_1()
        .child(action_pill(row.action.kind, row.action.label.clone(), cx))
        .when_some(row.action.nic_label.as_ref(), |line, nic| {
            line.child(tag_pill(tr::via(nic), TagTone::Neutral, cx))
        })
        .when_some(row.action.udp_label.as_ref(), |line, udp| {
            line.child(tag_pill(format!("UDP: {udp}"), TagTone::Warning, cx))
        })
        .child(tag_pill(proto, TagTone::Neutral, cx))
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .flex_1()
                .min_w_0()
                .child(hint(tr::hit_count(row.hit_count), cx))
                .child(div().flex_1().min_w_0().child(hit_bar(row.hit_ratio, cx))),
        )
}

/// Three labelled chip rows: 应用 / 主机 / 端口, folded at six entries.
pub(super) fn condition_rows(row: &RuleRow, cx: &Context<ProxyFiterApp>) -> Div {
    let line = |label: &'static str, body: Div| {
        h_flex()
            .items_start()
            .gap_2()
            .child(
                div()
                    .w(px(40.))
                    .flex_shrink_0()
                    .pt_0p5()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(label),
            )
            .child(div().flex_1().min_w_0().child(body))
    };
    let apps = if row.apps.is_empty() {
        hint(tr::any(), cx)
    } else {
        text_chip_list(&row.apps, CONDITION_CHIPS, cx)
    };
    let hosts = if row.host_logic == HostLogic::None {
        hint(tr::any(), cx)
    } else {
        let mut h = h_flex().items_center().gap_1().flex_wrap();
        match row.host_logic {
            HostLogic::Or => {
                h = h.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr::or()),
                );
            }
            HostLogic::And => {
                h = h.child(tag_pill(tr::all_of(), TagTone::Warning, cx));
            }
            _ => {}
        }
        h.child(chip_list(&row.hosts, CONDITION_CHIPS, cx))
    };
    let ports = if row.ports.is_empty() {
        hint(tr::any(), cx)
    } else {
        text_chip_list(&row.ports, CONDITION_CHIPS, cx)
    };
    v_flex()
        .gap_1()
        .px_3()
        .pb_2()
        .child(line(tr::application(), apps))
        .child(line(tr::host(), hosts))
        .child(line(tr::port(), ports))
}
