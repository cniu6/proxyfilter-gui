//! The footer: what is ticked and what to do with it.
use super::select::{ports_of, seed_name};
use super::{ProcModalState, ProcModalTarget};
use crate::i18n::rules::{pickers as ptr, programs as tr};
use crate::i18n::{common, rule_editor, rules as rtr};
use crate::ui::components::hint;
use crate::ui::fields::fresh_id;
use crate::ui::rule_draft::{join_terms, split_terms, PlaceChoice, RuleSeed};
use crate::ui::widgets::control::ControlExt;
use crate::ui::{app_icons, tokens, ProxyFilterApp};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    h_flex,
    theme::ActiveTheme,
    v_flex, Disableable, Icon, IconName, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{sort_preserving_priorities, RoutingRule, RuleAction, TransportProtocol};

/// Ticked programs shown by name; the rest are counted.
const SHOWN: usize = 8;

fn default_proxy_target(app: &ProxyFilterApp) -> Option<String> {
    let cfg = app.core.config.read();
    cfg.proxy_groups
        .first()
        .map(|g| g.id.clone())
        .or_else(|| cfg.proxies.first().map(|n| n.id.clone()))
}

/// The selection spans tabs, so it is spelled out where it always shows.
fn ticked(modal: &ProcModalState, cx: &Context<ProxyFilterApp>) -> Div {
    let theme = cx.theme();
    let items = modal.ticks.items();
    let mut line = h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap_1p5()
        .flex_wrap();
    if items.is_empty() {
        return line.child(hint(tr::none_ticked(), cx));
    }
    line = line.child(
        div()
            .text_size(tokens::CAPTION)
            .text_color(theme.muted_foreground)
            .child(tr::ticked(items.len())),
    );
    for (ix, program) in items.iter().take(SHOWN).enumerate() {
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
    line.when(items.len() > SHOWN, |line| {
        line.child(hint(tr::more_ticked(items.len() - SHOWN), cx))
    })
    .child(
        Button::new("program-clear-ticks")
            .dense()
            .ghost()
            .text_label(rtr::proc_clear_sel())
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(modal) = &mut this.proc_modal {
                    modal.ticks.clear();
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
    let left = h_flex()
        .items_center()
        .gap_3()
        .flex_wrap()
        .child(hint(summary, cx))
        .when(modal.target == ProcModalTarget::QuickCreate, |row| {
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
        ProcModalTarget::DraftApps => draft_actions(modal, cx),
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

fn draft_actions(modal: &ProcModalState, cx: &Context<ProxyFilterApp>) -> Div {
    let count = modal.ticks.names().len();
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
                .text_label(ptr::added_apps(count))
                .disabled(count == 0)
                .on_click(cx.listener(|this, _, window, cx| {
                    add_to_draft(this, window, cx);
                })),
        )
}

fn add_to_draft(app: &mut ProxyFilterApp, window: &mut Window, cx: &mut Context<ProxyFilterApp>) {
    let Some(names) = app.proc_modal.take().map(|modal| modal.ticks.names()) else {
        return;
    };
    let added = app
        .rule
        .as_ref()
        .is_none_or(|draft| draft.apps.append_terms(&names, window, cx));
    if added {
        app.message(ptr::appended_processes(names.len()));
    } else {
        app.error(ptr::invalid_app_condition());
    }
    cx.notify();
}

fn create_actions(
    app: &ProxyFilterApp,
    modal: &ProcModalState,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let count = modal.ticks.len();
    let quick = |id: &'static str, label: &'static str, action: Option<RuleAction>| {
        Button::new(id)
            .text_label(label)
            .disabled(count == 0 || action.is_none())
            .when(action.is_none(), |b| b.tooltip(rtr::proxy_node_missing()))
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(action) = action.clone() {
                    create_rule(this, action, window, cx);
                }
            }))
    };
    h_flex()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(quick(
            "program-rule-proxy",
            rtr::proc_create_proxy(),
            default_proxy_target(app).map(RuleAction::Proxy),
        ))
        .child(quick(
            "program-rule-direct",
            rtr::proc_create_direct(),
            Some(RuleAction::Direct),
        ))
        .child(quick(
            "program-rule-block",
            rtr::proc_create_block(),
            Some(RuleAction::Block),
        ))
        .child(
            Button::new("program-open-draft")
                .primary()
                .text_label(rtr::proc_open_draft(count))
                .disabled(count == 0)
                .on_click(cx.listener(|this, _, window, cx| {
                    open_draft(this, window, cx);
                })),
        )
}

/// Names and, when asked for, the destination ports seen in the snapshot.
fn terms(modal: &ProcModalState) -> (Vec<String>, String) {
    let ports = if modal.include_ports {
        ports_of(&modal.items, &modal.ticks)
    } else {
        String::new()
    };
    (modal.ticks.names(), ports)
}

fn open_draft(app: &mut ProxyFilterApp, window: &mut Window, cx: &mut Context<ProxyFilterApp>) {
    let Some(modal) = app.proc_modal.take() else {
        return;
    };
    let (names, ports) = terms(&modal);
    if names.is_empty() {
        return;
    }
    let action = default_proxy_target(app).map_or(RuleAction::Direct, RuleAction::Proxy);
    let seed = RuleSeed {
        name: seed_name(&names),
        apps: join_terms(&names),
        hosts: String::new(),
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
    let (names, ports) = terms(modal);
    if names.is_empty() {
        return;
    }
    let processes = match split_terms(&join_terms(&names)) {
        Ok(list) if !list.is_empty() => list,
        _ => {
            app.error(ptr::invalid_app_condition());
            return;
        }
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
    let rule = RoutingRule {
        id: rule_id.clone(),
        name: seed_name(&names),
        enabled: true,
        priority,
        processes,
        domains: Vec::new(),
        cidrs: Vec::new(),
        ports,
        protocol: TransportProtocol::Any,
        action,
        via_nic: None,
        nic_missing_policy: Default::default(),
        udp_action: None,
        udp_egress: None,
        match_any_host: false,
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
