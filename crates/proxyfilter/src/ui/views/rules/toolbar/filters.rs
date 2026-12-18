//! Toolbar row 2: rule search box plus status and protocol filter chips.
use super::super::FILTERS;
use crate::i18n::rules as rules_tr;
use crate::i18n::rules::list as tr;
use crate::ui::widgets::control::search_input;
use crate::ui::{widgets::segmented, ProxyFilterApp};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use proxyfilter_core::TransportProtocol;

/// Search field, 「全部/直连/…」 status segmented track and the TCP/UDP protocol track.
pub(super) fn row(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    let screen = &app.rule_screen;
    let status_options: Vec<_> = FILTERS
        .into_iter()
        .map(|(filter, label)| (filter, label()))
        .collect();
    let status = segmented::segmented_wrap(
        "rule-filter-status",
        &status_options,
        app.rule_filter,
        |this, filter, _, cx| {
            if this.rule_filter != filter {
                this.rule_filter = filter;
                this.rule_screen.scroll_to_top();
                this.rule_screen.selected = None;
                this.sync_rule_selection(cx);
            }
            this.confirm = None;
        },
        cx,
    );
    let protos = [
        (TransportProtocol::Any, tr::all_protocols()),
        (TransportProtocol::Tcp, "TCP"),
        (TransportProtocol::Udp, "UDP"),
    ];
    let proto_chips = segmented::segmented(
        "rule-filter-proto",
        &protos,
        screen.proto,
        |this, proto, _, cx| {
            this.rule_screen.proto = proto;
            this.rule_screen.scroll_to_top();
            this.rule_screen.selected = None;
            this.sync_rule_selection(cx);
        },
        cx,
    );
    h_flex()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(v_flex().flex_1().min_w(px(200.)).child(search_input(
            &screen.search.entity(),
            rules_tr::search_rules(),
        )))
        .child(status)
        .child(proto_chips)
}
