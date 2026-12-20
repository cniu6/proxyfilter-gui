//! Toolbar row 2: rule search box plus status and protocol filter chips.
use super::super::{filter, FILTERS};
use crate::i18n::rules as rules_tr;
use crate::i18n::rules::list as tr;
use crate::ui::widgets::control::{self, search_input, ControlExt};
use crate::ui::{widgets::segmented, ProxyFilterApp};
use gpui_kit::component::{h_flex, menu::PopupMenuItem, v_flex};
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
    let groups = filter::existing_groups(&app.core.config.read().rules);
    let current_group = app.rule_group_filter.clone();
    let group_label = match current_group.as_deref() {
        None => tr::all_groups().to_owned(),
        Some("") => tr::ungrouped().to_owned(),
        Some(name) => name.to_owned(),
    };
    let entity = cx.entity().downgrade();
    let group_picker = control::picker("rule-filter-group")
        .text_label(group_label)
        .tooltip(tr::filter_group_hint())
        .picker_menu(move |menu, _, _| {
            let mut menu = menu
                .item(
                    control::menu_item(tr::all_groups())
                        .checked(current_group.is_none())
                        .on_click({
                            let entity = entity.clone();
                            move |_, _, cx| {
                                let _ = entity.update(cx, |this, cx| {
                                    this.rule_group_filter = None;
                                    this.rule_screen.scroll_to_top();
                                    this.rule_screen.selected = None;
                                    this.sync_rule_selection(cx);
                                    cx.notify();
                                });
                            }
                        }),
                )
                .item(
                    control::menu_item(tr::ungrouped())
                        .checked(current_group.as_deref() == Some(""))
                        .on_click({
                            let entity = entity.clone();
                            move |_, _, cx| {
                                let _ = entity.update(cx, |this, cx| {
                                    this.rule_group_filter = Some(String::new());
                                    this.rule_screen.scroll_to_top();
                                    this.rule_screen.selected = None;
                                    this.sync_rule_selection(cx);
                                    cx.notify();
                                });
                            }
                        }),
                );
            if !groups.is_empty() {
                menu = menu.item(PopupMenuItem::separator());
                for name in &groups {
                    let chosen = name.clone();
                    let entity = entity.clone();
                    menu = menu.item(
                        control::menu_item(name.clone())
                            .checked(current_group.as_deref() == Some(name.as_str()))
                            .on_click(move |_, _, cx| {
                                let _ = entity.update(cx, |this, cx| {
                                    this.rule_group_filter = Some(chosen.clone());
                                    this.rule_screen.scroll_to_top();
                                    this.rule_screen.selected = None;
                                    this.sync_rule_selection(cx);
                                    cx.notify();
                                });
                            }),
                    );
                }
            }
            menu
        });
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
        .child(group_picker)
}
