//! Toolbar row 2: rule search box plus status, protocol, group, exit-target
//! and tag filters with a one-click reset button whenever narrowed.
use super::super::{filter, FILTERS};
use crate::i18n::rules as rules_tr;
use crate::i18n::rules::list as tr;
use crate::ui::widgets::control::{self, search_input, ControlExt};
use crate::ui::{widgets::segmented, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{button::Button, h_flex, menu::PopupMenuItem, v_flex};
use gpui_kit::*;
use proxyfilter_core::TransportProtocol;

fn count_label(name: &str, count: usize) -> String {
    format!("{name} ({count})")
}

/// Search field, status segmented track, TCP/UDP track, group/target/tag
/// dropdowns (with live counts) and an active-filter reset button.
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
                this.rule_screen.popover = None;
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
            this.rule_screen.popover = None;
            this.rule_screen.scroll_to_top();
            this.rule_screen.selected = None;
            this.sync_rule_selection(cx);
        },
        cx,
    );
    let (
        ungrouped_count,
        groups,
        target_summary,
        group_items,
        chain_items,
        node_items,
        untagged_count,
        tags,
    ) = {
        let cfg = app.core.config.read();
        let (ungrouped, groups) = filter::group_counts(&cfg);
        let target_summary = filter::target_summary(&cfg);
        let group_items: Vec<(String, String)> = cfg
            .proxy_groups
            .iter()
            .map(|g| (g.id.clone(), g.name.clone()))
            .collect();
        let chain_items: Vec<(String, String)> = cfg
            .proxy_chains
            .iter()
            .map(|c| (c.id.clone(), c.name.clone()))
            .collect();
        let node_items: Vec<(String, String)> = cfg
            .proxies
            .iter()
            .map(|n| (n.id.clone(), n.name.clone()))
            .collect();
        let (untagged, tags) = filter::tag_counts(&cfg.rules);
        (
            ungrouped,
            groups,
            target_summary,
            group_items,
            chain_items,
            node_items,
            untagged,
            tags,
        )
    };
    let current_group = app.rule_group_filter.clone();
    let group_label = match current_group.as_deref() {
        None => tr::all_groups().to_owned(),
        Some("") => tr::ungrouped().to_owned(),
        Some(name) => name.to_owned(),
    };
    let entity = cx.entity().downgrade();
    let group_entity = entity.clone();
    let group_picker = control::picker("rule-filter-group")
        .text_label(group_label)
        .tooltip(tr::filter_group_hint())
        .picker_menu(move |menu, _, _| {
            let mut menu = menu
                .item(
                    control::menu_item(tr::all_groups())
                        .checked(current_group.is_none())
                        .on_click({
                            let entity = group_entity.clone();
                            move |_, _, cx| {
                                let _ = entity.update(cx, |this, cx| {
                                    this.rule_group_filter = None;
                                    this.rule_screen.popover = None;
                                    this.rule_screen.scroll_to_top();
                                    this.rule_screen.selected = None;
                                    this.sync_rule_selection(cx);
                                    cx.notify();
                                });
                            }
                        }),
                )
                .item(
                    control::menu_item(count_label(tr::ungrouped(), ungrouped_count))
                        .checked(current_group.as_deref() == Some(""))
                        .on_click({
                            let entity = group_entity.clone();
                            move |_, _, cx| {
                                let _ = entity.update(cx, |this, cx| {
                                    this.rule_group_filter = Some(String::new());
                                    this.rule_screen.popover = None;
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
                for (name, count) in &groups {
                    let chosen = name.clone();
                    let entity = group_entity.clone();
                    menu = menu.item(
                        control::menu_item(count_label(name, *count))
                            .checked(current_group.as_deref() == Some(name.as_str()))
                            .on_click(move |_, _, cx| {
                                let _ = entity.update(cx, |this, cx| {
                                    this.rule_group_filter = Some(chosen.clone());
                                    this.rule_screen.popover = None;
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

    let current_target = screen.target_filter.clone();
    let target_label = match current_target.as_deref() {
        None => tr::all_targets().to_owned(),
        Some(filter::TARGET_FILTER_MISSING) => tr::missing_targets().to_owned(),
        Some(filter::TARGET_FILTER_ADAPTIVE) => tr::adaptive_targets().to_owned(),
        Some(id) => group_items
            .iter()
            .chain(chain_items.iter())
            .chain(node_items.iter())
            .find(|(item_id, _)| item_id == id)
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| tr::missing_targets().to_owned()),
    };
    let target_entity = entity.clone();
    let target_picker = control::picker("rule-filter-target")
        .text_label(target_label)
        .tooltip(tr::filter_target_hint())
        .picker_menu(move |menu, _, _| {
            let mut menu = menu.item(
                control::menu_item(tr::all_targets())
                    .checked(current_target.is_none())
                    .on_click({
                        let entity = target_entity.clone();
                        move |_, _, cx| {
                            let _ = entity.update(cx, |this, cx| {
                                this.rule_screen.target_filter = None;
                                this.rule_screen.popover = None;
                                this.rule_screen.scroll_to_top();
                                this.rule_screen.selected = None;
                                this.sync_rule_selection(cx);
                                cx.notify();
                            });
                        }
                    }),
            );
            if target_summary.missing > 0 {
                let entity = target_entity.clone();
                menu = menu.item(
                    control::menu_item(count_label(tr::missing_targets(), target_summary.missing))
                        .checked(current_target.as_deref() == Some(filter::TARGET_FILTER_MISSING))
                        .on_click(move |_, _, cx| {
                            let _ = entity.update(cx, |this, cx| {
                                this.rule_screen.target_filter =
                                    Some(filter::TARGET_FILTER_MISSING.to_owned());
                                this.rule_screen.popover = None;
                                this.rule_screen.scroll_to_top();
                                this.rule_screen.selected = None;
                                this.sync_rule_selection(cx);
                                cx.notify();
                            });
                        }),
                );
            }
            if target_summary.adaptive > 0 {
                let entity = target_entity.clone();
                menu = menu.item(
                    control::menu_item(count_label(
                        tr::adaptive_targets(),
                        target_summary.adaptive,
                    ))
                    .checked(current_target.as_deref() == Some(filter::TARGET_FILTER_ADAPTIVE))
                    .on_click(move |_, _, cx| {
                        let _ = entity.update(cx, |this, cx| {
                            this.rule_screen.target_filter =
                                Some(filter::TARGET_FILTER_ADAPTIVE.to_owned());
                            this.rule_screen.popover = None;
                            this.rule_screen.scroll_to_top();
                            this.rule_screen.selected = None;
                            this.sync_rule_selection(cx);
                            cx.notify();
                        });
                    }),
                );
            }
            for section in [&group_items, &chain_items, &node_items] {
                if section.is_empty() {
                    continue;
                }
                menu = menu.item(PopupMenuItem::separator());
                for (id, name) in section {
                    let count = target_summary.targets.get(id).copied().unwrap_or(0);
                    let chosen = id.clone();
                    let entity = target_entity.clone();
                    menu = menu.item(
                        control::menu_item(count_label(name, count))
                            .checked(current_target.as_deref() == Some(id.as_str()))
                            .on_click(move |_, _, cx| {
                                let _ = entity.update(cx, |this, cx| {
                                    this.rule_screen.target_filter = Some(chosen.clone());
                                    this.rule_screen.popover = None;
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

    let current_tag = screen.tag_filter.clone();
    let tag_label = match current_tag.as_deref() {
        None => tr::all_tags().to_owned(),
        Some("") => tr::untagged().to_owned(),
        Some(tag) => tag.to_owned(),
    };
    let tag_picker = control::picker("rule-filter-tag")
        .text_label(tag_label)
        .tooltip(tr::filter_tag_hint())
        .picker_menu(move |menu, _, _| {
            let mut menu = menu
                .item(
                    control::menu_item(tr::all_tags())
                        .checked(current_tag.is_none())
                        .on_click({
                            let entity = entity.clone();
                            move |_, _, cx| {
                                let _ = entity.update(cx, |this, cx| {
                                    this.rule_screen.tag_filter = None;
                                    this.rule_screen.popover = None;
                                    this.rule_screen.scroll_to_top();
                                    this.rule_screen.selected = None;
                                    this.sync_rule_selection(cx);
                                    cx.notify();
                                });
                            }
                        }),
                )
                .item(
                    control::menu_item(count_label(tr::untagged(), untagged_count))
                        .checked(current_tag.as_deref() == Some(""))
                        .on_click({
                            let entity = entity.clone();
                            move |_, _, cx| {
                                let _ = entity.update(cx, |this, cx| {
                                    this.rule_screen.tag_filter = Some(String::new());
                                    this.rule_screen.popover = None;
                                    this.rule_screen.scroll_to_top();
                                    this.rule_screen.selected = None;
                                    this.sync_rule_selection(cx);
                                    cx.notify();
                                });
                            }
                        }),
                );
            if !tags.is_empty() {
                menu = menu.item(PopupMenuItem::separator());
                for (tag, count) in &tags {
                    let chosen = tag.clone();
                    let entity = entity.clone();
                    menu = menu.item(
                        control::menu_item(count_label(tag, *count))
                            .checked(
                                current_tag
                                    .as_deref()
                                    .is_some_and(|cur| cur.eq_ignore_ascii_case(tag)),
                            )
                            .on_click(move |_, _, cx| {
                                let _ = entity.update(cx, |this, cx| {
                                    this.rule_screen.tag_filter = Some(chosen.clone());
                                    this.rule_screen.popover = None;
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

    let search = screen.search.text(cx);
    let filtered = filter::has_active_filter(
        app.rule_filter,
        app.rule_group_filter.as_deref(),
        filter::ExtraFilters {
            target: screen.target_filter.as_deref(),
            tag: screen.tag_filter.as_deref(),
        },
        screen.proto,
        &search,
    );

    let mut row = h_flex()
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
        .child(target_picker)
        .child(tag_picker);
    if filtered {
        row = row.child(
            Button::new("rule-filter-reset-inline")
                .icon(AssetIcon::RefreshCw)
                .text_label(rules_tr::empty_hero_clear_filter())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.reset_rule_filters(window, cx);
                    cx.notify();
                })),
        );
    }
    row
}
