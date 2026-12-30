//! The footer: what is ticked and what to do with it.
use super::super::action_popover::{collect_targets, TargetKind};
use super::select::{ports_of, seed_name};
use super::{ProcModalState, ProcModalTarget};
use crate::i18n::rules::{pickers as ptr, programs as tr};
use crate::i18n::{common, rule_editor, rules as rtr};
use crate::ui::components::hint;
use crate::ui::fields::fresh_id;
use crate::ui::rule_draft::{join_terms, split_terms, PlaceChoice, RuleSeed};
use crate::ui::widgets::control::{self, ControlExt};
use crate::ui::{app_icons, tokens, ProxyFilterApp};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    h_flex,
    menu::PopupMenuItem,
    theme::ActiveTheme,
    v_flex, Disableable, Icon, IconName, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{sort_preserving_priorities, RoutingRule, RuleAction, TransportProtocol};
use std::collections::BTreeSet;

/// Ticked items shown by name; the rest are counted.
const SHOWN: usize = 8;

fn default_proxy_target(app: &ProxyFilterApp) -> Option<String> {
    let cfg = app.core.config.read();
    cfg.proxy_groups
        .first()
        .map(|g| g.id.clone())
        .or_else(|| cfg.proxy_chains.first().map(|c| c.id.clone()))
        .or_else(|| cfg.proxies.first().map(|n| n.id.clone()))
}

/// Unique host strings from picked connections, preserving sorted order.
fn picked_hosts(modal: &ProcModalState) -> Vec<String> {
    let set: BTreeSet<String> = modal
        .conn_picks
        .iter()
        .filter_map(|p| p.host.as_deref())
        .filter(|h| !h.is_empty())
        .map(str::to_owned)
        .collect();
    set.into_iter().collect()
}

/// Unique destination ports from picked connections as `;`-separated terms.
fn picked_conn_ports(modal: &ProcModalState) -> Vec<String> {
    let set: BTreeSet<u16> = modal
        .conn_picks
        .iter()
        .filter_map(|p| p.port)
        .filter(|&p| p != 0)
        .collect();
    set.into_iter().take(20).map(|p| p.to_string()).collect()
}

/// Program names coming from either `ticks` or picked connections.
fn picked_apps(modal: &ProcModalState) -> Vec<String> {
    let mut names = modal.ticks.names();
    if names.is_empty() && !modal.conn_picks.is_empty() {
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for pick in &modal.conn_picks {
            if pick.program.usable() && seen.insert(pick.program.name.to_lowercase()) {
                names.push(pick.program.name.clone());
            }
        }
    }
    names
}

/// The selection spans tabs, so it is spelled out where it always shows.
fn ticked(modal: &ProcModalState, cx: &Context<ProxyFilterApp>) -> Div {
    let theme = cx.theme();
    let programs = modal.ticks.items();
    let conns = &modal.conn_picks;
    let show_conns = modal.target == ProcModalTarget::DraftHosts || modal.include_hosts;
    let total = if show_conns {
        conns.len()
            + if modal.include_apps {
                programs.len()
            } else {
                0
            }
    } else {
        programs.len() + conns.iter().filter(|c| !c.program.usable()).count()
    };
    let mut line = h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap_1p5()
        .flex_wrap();
    if total == 0 && programs.is_empty() && conns.is_empty() {
        return line.child(hint(tr::none_ticked(), cx));
    }
    let chip_count = programs.len() + conns.len();
    line = line.child(
        div()
            .text_size(tokens::CAPTION)
            .text_color(theme.muted_foreground)
            .child(tr::ticked(total.max(chip_count))),
    );
    let mut shown = 0usize;
    if modal.target != ProcModalTarget::DraftHosts || modal.include_apps {
        for (ix, program) in programs.iter().enumerate() {
            if shown >= SHOWN {
                break;
            }
            shown += 1;
            let name = program.name.clone();
            line = line.child(
                h_flex()
                    .h(tokens::CONTROL_DENSE_H)
                    .max_w(px(220.))
                    .items_center()
                    .gap_1()
                    .pl_1p5()
                    .pr_1()
                    .rounded(tokens::ROW_RADIUS)
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.secondary)
                    .text_size(tokens::CAPTION)
                    .child(app_icons::app_icon(&program.path, &program.name, 14., cx))
                    .child(div().min_w_0().truncate().child(name.clone()))
                    .child(
                        div()
                            .id(("program-untick", ix))
                            .role(Role::Button)
                            .aria_label(format!("{} {name}", rtr::proc_remove_chip()))
                            .tab_index(0)
                            .focus_visible(|s| s.border_1().border_color(theme.primary))
                            .flex_shrink_0()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(modal) = &mut this.proc_modal {
                                    modal.ticks.remove(&name);
                                }
                                cx.notify();
                            }))
                            .child(
                                Icon::new(IconName::Close)
                                    .with_size(px(11.))
                                    .text_color(theme.muted_foreground),
                            ),
                    ),
            );
        }
    }
    if show_conns || programs.is_empty() {
        for (ix, pick) in conns.iter().enumerate() {
            if shown >= SHOWN {
                break;
            }
            shown += 1;
            let key = pick.key.clone();
            let label = pick.label.clone();
            line = line.child(
                h_flex()
                    .h(tokens::CONTROL_DENSE_H)
                    .max_w(px(220.))
                    .items_center()
                    .gap_1()
                    .pl_1p5()
                    .pr_1()
                    .rounded(tokens::ROW_RADIUS)
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.secondary)
                    .text_size(tokens::CAPTION)
                    .child(div().min_w_0().truncate().child(label.clone()))
                    .child(
                        div()
                            .id(("conn-untick", ix))
                            .role(Role::Button)
                            .aria_label(format!("{} {label}", rtr::proc_remove_chip()))
                            .tab_index(0)
                            .focus_visible(|s| s.border_1().border_color(theme.primary))
                            .flex_shrink_0()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(modal) = &mut this.proc_modal {
                                    modal.remove_conn(&key);
                                }
                                cx.notify();
                            }))
                            .child(
                                Icon::new(IconName::Close)
                                    .with_size(px(11.))
                                    .text_color(theme.muted_foreground),
                            ),
                    ),
            );
        }
    }
    let hidden = chip_count.saturating_sub(shown);
    line.when(hidden > 0, |line| {
        line.child(hint(tr::more_ticked(hidden), cx))
    })
    .child(
        Button::new("program-clear-ticks")
            .dense()
            .ghost()
            .text_label(rtr::proc_clear_sel())
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(modal) = &mut this.proc_modal {
                    modal.clear_all_picks();
                }
                cx.notify();
            })),
    )
}

pub(super) fn footer(
    app: &ProxyFilterApp,
    modal: &ProcModalState,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let theme = cx.theme();
    let summary = if modal.loading {
        rtr::proc_snapshot_wait().to_owned()
    } else {
        tr::snapshot_at(&modal.captured_at)
    };
    let has_conns = !modal.conn_picks.is_empty();
    let left = h_flex()
        .items_center()
        .gap_3()
        .flex_wrap()
        .child(hint(summary, cx))
        .when(modal.target == ProcModalTarget::DraftHosts, |row| {
            row.child(
                Checkbox::new("program-include-apps")
                    .checked(modal.include_apps)
                    .label(tr::include_apps())
                    .on_click(cx.listener(|this, next: &bool, _, cx| {
                        if let Some(modal) = &mut this.proc_modal {
                            modal.include_apps = *next;
                        }
                        cx.notify();
                    })),
            )
        })
        .when(
            modal.target == ProcModalTarget::QuickCreate
                || (modal.target == ProcModalTarget::DraftApps && has_conns),
            |row| {
                row.when(has_conns, |row| {
                    row.child(
                        Checkbox::new("program-include-hosts")
                            .checked(modal.include_hosts)
                            .label(tr::include_hosts())
                            .on_click(cx.listener(|this, next: &bool, _, cx| {
                                if let Some(modal) = &mut this.proc_modal {
                                    modal.include_hosts = *next;
                                }
                                cx.notify();
                            })),
                    )
                })
                .child(
                    Checkbox::new("program-include-ports")
                        .checked(modal.include_ports)
                        .label(rtr::proc_include_ports())
                        .on_click(cx.listener(|this, next: &bool, _, cx| {
                            if let Some(modal) = &mut this.proc_modal {
                                modal.include_ports = *next;
                            }
                            cx.notify();
                        })),
                )
            },
        )
        .when(modal.target == ProcModalTarget::DraftHosts, |row| {
            row.child(
                Checkbox::new("program-include-ports")
                    .checked(modal.include_ports)
                    .label(rtr::proc_include_ports())
                    .on_click(cx.listener(|this, next: &bool, _, cx| {
                        if let Some(modal) = &mut this.proc_modal {
                            modal.include_ports = *next;
                        }
                        cx.notify();
                    })),
            )
        });
    let right = match modal.target {
        ProcModalTarget::DraftApps | ProcModalTarget::DraftHosts => draft_actions(modal, cx),
        ProcModalTarget::QuickCreate => create_actions(app, modal, cx),
    };
    v_flex()
        .flex_shrink_0()
        .w_full()
        .gap_2()
        .px_4()
        .py_3()
        .border_t_1()
        .border_color(theme.border)
        .bg(theme.muted.opacity(0.3))
        .child(ticked(modal, cx))
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_2()
                .flex_wrap()
                .child(left)
                .child(right),
        )
}

fn draft_count(modal: &ProcModalState) -> usize {
    match modal.target {
        ProcModalTarget::DraftHosts => {
            let mut n = 0;
            if modal.include_hosts {
                n += picked_hosts(modal).len();
            }
            if modal.include_apps {
                n += picked_apps(modal).len();
            }
            if modal.include_ports {
                n += picked_conn_ports(modal).len();
            }
            n
        }
        _ => {
            let mut n = modal.ticks.names().len();
            if modal.include_hosts {
                n += picked_hosts(modal).len();
            }
            if modal.include_ports {
                n += picked_conn_ports(modal).len();
            }
            n
        }
    }
}

fn draft_actions(modal: &ProcModalState, cx: &Context<ProxyFilterApp>) -> Div {
    let count = draft_count(modal);
    let label = if modal.target == ProcModalTarget::DraftHosts {
        tr::add_hosts_to_draft(count)
    } else {
        ptr::added_apps(count)
    };
    h_flex()
        .items_center()
        .gap_2()
        .child(
            Button::new("program-cancel")
                .text_label(common::cancel())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.proc_modal = None;
                    cx.notify();
                })),
        )
        .child(
            Button::new("program-add-to-draft")
                .primary()
                .text_label(label)
                .disabled(count == 0)
                .on_click(cx.listener(|this, _, window, cx| {
                    add_to_draft(this, window, cx);
                })),
        )
}

fn add_to_draft(app: &mut ProxyFilterApp, window: &mut Window, cx: &mut Context<ProxyFilterApp>) {
    let Some(modal) = app.proc_modal.take() else {
        return;
    };
    let apps = if modal.include_apps {
        picked_apps(&modal)
    } else {
        Vec::new()
    };
    let hosts = if modal.include_hosts {
        picked_hosts(&modal)
    } else {
        Vec::new()
    };
    let ports = if modal.include_ports {
        let mut p = picked_conn_ports(&modal);
        if p.is_empty() && !modal.ticks.is_empty() {
            let fallback = ports_of(&modal.items, &modal.ticks);
            if !fallback.is_empty() {
                p = split_terms(&fallback).unwrap_or_default();
            }
        }
        p
    } else {
        Vec::new()
    };
    let mut added_count = 0usize;
    let mut failed = false;
    if let Some(draft) = &app.rule {
        for (field, terms) in [
            (&draft.apps, &apps),
            (&draft.hosts, &hosts),
            (&draft.ports, &ports),
        ] {
            if terms.is_empty() {
                continue;
            }
            if field.append_terms(terms, window, cx) {
                added_count += terms.len();
            } else {
                failed = true;
            }
        }
    }
    if failed {
        app.error(ptr::invalid_condition());
    } else if added_count > 0 {
        if modal.target == ProcModalTarget::DraftHosts {
            app.message(ptr::appended_conditions(added_count));
        } else {
            app.message(ptr::appended_processes(added_count));
        }
    }
    cx.notify();
}

/// Reusable proxy target dropdown reusing `action_popover::collect_targets` so
/// groups, chains and nodes appear identically with protocol/status details.
fn proxy_rule_picker(
    app: &ProxyFilterApp,
    enabled: bool,
    cx: &Context<ProxyFilterApp>,
) -> impl IntoElement {
    let targets = collect_targets(app, false, "");
    let has_targets = !targets.is_empty();
    let entity = cx.entity().downgrade();
    control::picker("program-rule-proxy")
        .text_label(rtr::proc_create_proxy())
        .disabled(!enabled || !has_targets)
        .when(!has_targets, |b| b.tooltip(rtr::proxy_node_missing()))
        .picker_menu(move |menu, _, _| {
            let mut menu = menu.scrollable(true).max_h(px(320.));
            let mut wrote_section = false;
            for (kind, heading) in [
                (TargetKind::Group, rtr::popover_section_groups()),
                (TargetKind::Chain, rtr::popover_section_chains()),
                (TargetKind::Node, rtr::popover_section_nodes()),
            ] {
                let section: Vec<_> = targets.iter().filter(|t| t.kind == kind).collect();
                if section.is_empty() {
                    continue;
                }
                if wrote_section {
                    menu = menu.item(PopupMenuItem::separator());
                }
                wrote_section = true;
                menu = menu.item(control::menu_item(heading).disabled(true));
                for row in section {
                    let id = row.id.clone();
                    let label = format!("{} · {} · {}", row.name, row.meta, row.status);
                    let entity = entity.clone();
                    menu = menu.item(control::menu_item(label).on_click(move |_, window, cx| {
                        let id = id.clone();
                        let _ = entity.update(cx, |this, cx| {
                            create_rule(this, RuleAction::Proxy(id), window, cx);
                        });
                    }));
                }
            }
            menu
        })
}

fn create_actions(
    app: &ProxyFilterApp,
    modal: &ProcModalState,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let host_count = if modal.include_hosts {
        picked_hosts(modal).len()
    } else {
        0
    };
    let count = picked_apps(modal).len().max(host_count);
    let enabled = count > 0;
    let quick = |id: &'static str, label: &'static str, action: RuleAction| {
        Button::new(id)
            .text_label(label)
            .disabled(!enabled)
            .on_click(cx.listener(move |this, _, window, cx| {
                create_rule(this, action.clone(), window, cx);
            }))
    };
    h_flex()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(proxy_rule_picker(app, enabled, cx))
        .child(quick(
            "program-rule-direct",
            rtr::proc_create_direct(),
            RuleAction::Direct,
        ))
        .child(quick(
            "program-rule-block",
            rtr::proc_create_block(),
            RuleAction::Block,
        ))
        .child(
            Button::new("program-open-draft")
                .primary()
                .text_label(rtr::proc_open_draft(count))
                .disabled(!enabled)
                .on_click(cx.listener(|this, _, window, cx| {
                    open_draft(this, window, cx);
                })),
        )
}

/// Names, optional hosts, and optional destination ports seen in the snapshot.
fn terms(modal: &ProcModalState) -> (Vec<String>, Vec<String>, String) {
    let names = picked_apps(modal);
    let hosts = if modal.include_hosts {
        picked_hosts(modal)
    } else {
        Vec::new()
    };
    let ports = if modal.include_ports {
        let conn_ports = picked_conn_ports(modal);
        if conn_ports.is_empty() {
            ports_of(&modal.items, &modal.ticks)
        } else {
            conn_ports.join("; ")
        }
    } else {
        String::new()
    };
    (names, hosts, ports)
}

fn open_draft(app: &mut ProxyFilterApp, window: &mut Window, cx: &mut Context<ProxyFilterApp>) {
    let Some(modal) = app.proc_modal.take() else {
        return;
    };
    let (names, hosts, ports) = terms(&modal);
    if names.is_empty() && hosts.is_empty() {
        return;
    }
    let name = if !names.is_empty() {
        seed_name(&names)
    } else {
        seed_name(&hosts)
    };
    let action = default_proxy_target(app).map_or(RuleAction::Direct, RuleAction::Proxy);
    let seed = RuleSeed {
        name,
        apps: join_terms(&names),
        hosts: join_terms(&hosts),
        ports,
        protocol: TransportProtocol::Any,
        action,
        place: PlaceChoice::Top,
    };
    app.begin_rule_seed(seed, window, cx);
}

fn create_rule(
    app: &mut ProxyFilterApp,
    action: RuleAction,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let frame = app.frame();
    if !app.allows(frame) {
        return;
    }
    let Some(modal) = app.proc_modal.as_ref() else {
        return;
    };
    let (names, hosts, ports) = terms(modal);
    if names.is_empty() && hosts.is_empty() {
        return;
    }
    let processes = if names.is_empty() {
        Vec::new()
    } else {
        match split_terms(&join_terms(&names)) {
            Ok(list) => list,
            Err(_) => {
                app.error(ptr::invalid_app_condition());
                return;
            }
        }
    };
    let (domains, cidrs) = if hosts.is_empty() {
        (Vec::new(), Vec::new())
    } else {
        let mut d = Vec::new();
        let mut c = Vec::new();
        for h in &hosts {
            if h.parse::<std::net::IpAddr>().is_ok() || h.contains('/') {
                c.push(h.clone());
            } else {
                d.push(h.clone());
            }
        }
        (d, c)
    };
    let ports = split_terms(&ports).unwrap_or_default();
    let rule_id = fresh_id("rule");
    let mut cfg = app.core.config.read().clone();
    let priority = cfg
        .rules
        .iter()
        .map(|r| r.priority)
        .chain(cfg.default_rule_priority)
        .max()
        .map(|max_p| max_p.saturating_add(10))
        .unwrap_or(10);
    let rule_name = if !names.is_empty() {
        seed_name(&names)
    } else {
        seed_name(&hosts)
    };
    let match_any_host = !domains.is_empty() && !cidrs.is_empty();
    let rule = RoutingRule {
        id: rule_id.clone(),
        name: rule_name,
        enabled: true,
        priority,
        processes,
        domains,
        cidrs,
        ports,
        protocol: TransportProtocol::Any,
        action,
        via_nic: None,
        nic_missing_policy: Default::default(),
        udp_action: None,
        udp_egress: None,
        match_any_host,
        group: None,
        tags: vec![],
        hit_count: 0,
    };
    cfg.rules.insert(0, rule);
    sort_preserving_priorities(&mut cfg.rules);
    app.proc_modal = None;
    app.apply_async(
        frame,
        cfg,
        rule_editor::saved(),
        window,
        cx,
        move |app, ok, cx| {
            if ok {
                app.reveal_saved_rule(&rule_id, cx);
            }
        },
    );
}
