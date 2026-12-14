//! Toolbar row 2: rule search box plus status and protocol filter chips.
use super::super::FILTERS;
use crate::i18n::rules as rules_tr;
use crate::i18n::rules::list as tr;
use crate::ui::{fields::choice, ProxyFiterApp};
use gpui_kit::component::{h_flex, input::Input, v_flex, Sizable};
use gpui_kit::*;
use proxyfiter_core::TransportProtocol;

/// Search field, 「全部/直连/…」 status chips and the TCP/UDP protocol chips.
pub(super) fn row(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Div {
    let screen = &app.rule_screen;
    let status =
        h_flex()
            .items_center()
            .gap_1()
            .flex_wrap()
            .children(FILTERS.into_iter().enumerate().map(|(i, (filter, label))| {
                choice(("filter-rule", i), label(), app.rule_filter == filter, cx).on_click(
                    cx.listener(move |this, _, _, cx| {
                        if this.rule_filter != filter {
                            this.rule_filter = filter;
                            this.rule_page = 0;
                            this.rule_screen.selected = None;
                        }
                        this.confirm = None;
                        cx.notify();
                    }),
                )
            }));
    let protos = [
        (TransportProtocol::Any, tr::all_protocols()),
        (TransportProtocol::Tcp, "TCP"),
        (TransportProtocol::Udp, "UDP"),
    ];
    let proto_chips = h_flex()
        .items_center()
        .gap_1()
        .children(protos.into_iter().enumerate().map(|(i, (proto, label))| {
            choice(("filter-proto", i), label, screen.proto == proto, cx).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.rule_screen.proto = proto;
                    this.rule_page = 0;
                    this.rule_screen.selected = None;
                    cx.notify();
                },
            ))
        }));
    h_flex()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(
            v_flex().flex_1().min_w(px(200.)).child(
                Input::new(&screen.search.entity())
                    .small()
                    .aria_label(rules_tr::search_rules()),
            ),
        )
        .child(status)
        .child(proto_chips)
}
