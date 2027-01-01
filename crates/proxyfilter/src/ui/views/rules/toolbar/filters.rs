//! Toolbar row 2: status, protocol, group, exit-target
//! and tag filters with a one-click reset button whenever narrowed.
use super::super::{filter, FILTERS};
use crate::i18n::rules as rules_tr;
use crate::i18n::rules::list as tr;
use crate::ui::widgets::control::{self, ControlExt};
use crate::ui::widgets::upstream_picker::{self, collect_rows, Panel};
use crate::ui::{widgets::segmented, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    menu::PopupMenuItem,
};
use gpui_kit::*;
use proxyfilter_core::TransportProtocol;
use std::rc::Rc;

fn count_label(name: &str, count: usize) -> String {
    format!("{name} ({count})")
}

/// Status segmented track, TCP/UDP track, group/target/tag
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
    let (ungrouped_count, groups, target_names, untagged_count, tags) = {
        let cfg = app.core.config.read();
        let (ungrouped, groups) = filter::group_counts(&cfg);
        let names = collect_rows(&cfg);
        let (untagged, tags) = filter::tag_counts(&cfg.rules);
        (ungrouped, groups, names, untagged, tags)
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
        Some(id) => target_names
            .iter()
            .find(|row| row.id == id)
            .map(|row| row.name.clone())
            .unwrap_or_else(|| id.to_owned()),
    };
    let target_trigger = Button::new("rule-filter-target")
        .dropdown_caret(true)
        .text_label(target_label)
        .tooltip(tr::filter_target_hint());
    let target_picker = upstream_picker::dropdown(
        app,
        "rule-filter-target",
        target_trigger,
        false,
        target_panel,
        cx,
    );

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
        .child(status)
        .child(proto_chips)
        .child(group_picker)
        .child(target_picker)
        .child(tag_picker);
    if filtered {
        row = row.child(
            Button::new("rule-filter-reset-inline")
                .icon(AssetIcon::RefreshCcw)
                .text_label(rules_tr::empty_hero_clear_filter())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.reset_rule_filters(window, cx);
                    cx.notify();
                })),
        );
    }
    row
}

fn filter_by_target(
    app: &mut ProxyFilterApp,
    target: Option<String>,
    cx: &mut Context<ProxyFilterApp>,
) {
    app.upstream_menu = None;
    app.rule_screen.target_filter = target;
    app.rule_screen.popover = None;
    app.rule_screen.scroll_to_top();
    app.rule_screen.selected = None;
    app.sync_rule_selection(cx);
    cx.notify();
}

/// The exit filter: every exit, the broken and adaptive ones, or one group,
/// chain or node, each with the number of rules that use it.
fn target_panel(app: &ProxyFilterApp, entity: &WeakEntity<ProxyFilterApp>, _: &App) -> Panel {
    let (rows, summary) = {
        let cfg = app.core.config.read();
        (collect_rows(&cfg), filter::target_summary(&cfg))
    };
    let current = app.rule_screen.target_filter.clone();
    let quick = |id: &'static str, label: String, target: Option<String>| {
        let entity = entity.clone();
        let mut button = Button::new(id);
        if current == target {
            button = button.primary().icon(AssetIcon::Check);
        }
        button
            .text_label(label)
            .on_click(move |_, _, cx| {
                let target = target.clone();
                let _ = entity.update(cx, |this, cx| filter_by_target(this, target, cx));
            })
            .into_any_element()
    };
    let mut buttons = vec![quick("rule-target-all", tr::all_targets().to_owned(), None)];
    if summary.missing > 0 {
        buttons.push(quick(
            "rule-target-missing",
            count_label(tr::missing_targets(), summary.missing),
            Some(filter::TARGET_FILTER_MISSING.to_owned()),
        ));
    }
    if summary.adaptive > 0 {
        buttons.push(quick(
            "rule-target-adaptive",
            count_label(tr::adaptive_targets(), summary.adaptive),
            Some(filter::TARGET_FILTER_ADAPTIVE.to_owned()),
        ));
    }
    let extra = rows
        .iter()
        .map(|row| {
            let count = summary.targets.get(&row.id).copied().unwrap_or(0);
            (row.id.clone(), format!("({count})").into())
        })
        .collect();
    let mut panel = Panel::new(
        rows,
        Rc::new(|this, row, _, _, cx| filter_by_target(this, Some(row.id.clone()), cx)),
    );
    panel.quick = buttons;
    panel.extra = extra;
    panel.selected = current.into_iter().collect();
    panel
}
