//! Non-modal floating popover for switching exit actions / proxy nodes inline.
//!
//! Shared by individual rule rows (including the built-in Default rule), the
//! detail panel's action and UDP override pills, group headers, and the batch
//! bar. Clicking outside or pressing `Esc` dismisses immediately without any
//! modal close button; selecting an option and clicking Confirm commits one
//! atomic config transaction.
use super::{batch, rows::ActionKind, screen::RulePopover};
use crate::i18n::rules as tr;
use crate::ui::tokens::{BADGE_TEXT, CAPTION, CONTROL_DENSE_H, CONTROL_H};
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::prose::prose;
use crate::ui::widgets::upstream_picker::{self, collect_rows, Panel, PanelState};
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::theme::ActiveTheme;
use gpui_kit::component::{h_flex, Disableable, Icon, Sizable, StyledExt};
use gpui_kit::*;
use proxyfilter_core::{AppConfig, RuleAction};
use std::collections::HashSet;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PopoverTarget {
    Rule(String),
    Default,
    RuleUdp(String),
    Group {
        header_ix: usize,
        name: String,
        ids: Vec<String>,
    },
    Selection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PopoverSlot {
    Row,
    Detail,
    Group,
    Batch,
}

impl PopoverSlot {
    fn key(self) -> &'static str {
        match self {
            Self::Row => "row",
            Self::Detail => "detail",
            Self::Group => "group",
            Self::Batch => "batch",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ActionChoice {
    KeepCurrent,
    FollowTcp,
    Action(RuleAction),
}

pub(super) struct State {
    pub(super) slot: PopoverSlot,
    pub(super) target: PopoverTarget,
    pub(super) opened_revision: u64,
    pub(super) panel: PanelState,
    pub(super) choice: ActionChoice,
    pub(super) initial: ActionChoice,
    pub(super) clears_via_nic_on_non_proxy: bool,
    pub(super) has_udp_override: bool,
    pub(super) picking_nic: bool,
    pub(super) title: String,
}

impl State {
    pub(super) fn refresh_language(&self, window: &mut Window, cx: &mut App) {
        self.panel.refresh_language(window, cx);
    }

    /// Whether this popover can come back after a visit to the node page: a
    /// batch one cannot, its ticked rows were let go.
    pub(super) fn rebase(&mut self, revision: u64) -> bool {
        self.opened_revision = revision;
        !matches!(self.target, PopoverTarget::Selection)
    }

    fn is_udp(&self) -> bool {
        matches!(self.target, PopoverTarget::RuleUdp(_))
    }

    fn can_confirm(&self) -> bool {
        match &self.target {
            PopoverTarget::Group { .. } | PopoverTarget::Selection => {
                !matches!(self.choice, ActionChoice::KeepCurrent)
            }
            PopoverTarget::Rule(_) | PopoverTarget::Default | PopoverTarget::RuleUdp(_) => {
                self.choice != self.initial && !matches!(self.choice, ActionChoice::KeepCurrent)
            }
        }
    }
}

fn is_proxied(action: &RuleAction) -> bool {
    matches!(
        action,
        RuleAction::Proxy(_) | RuleAction::AdaptiveGroup { .. }
    )
}

fn common_action(cfg: &AppConfig, ids: &[String]) -> Option<RuleAction> {
    let set: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let mut first: Option<&RuleAction> = None;
    for rule in &cfg.rules {
        if !set.contains(rule.id.as_str()) {
            continue;
        }
        match first {
            None => first = Some(&rule.action),
            Some(prev) if prev == &rule.action => {}
            Some(_) => return None,
        }
    }
    first.cloned()
}

pub(super) fn open(
    app: &mut ProxyFilterApp,
    slot: PopoverSlot,
    target: PopoverTarget,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    app.ensure_interfaces_loaded(cx);
    let panel = PanelState::new(window, cx);
    let (opened_revision, title, initial, clears_via_nic_on_non_proxy, has_udp_override) = {
        let (revision, cfg) = app.core.config_snapshot();
        let (title, initial, clears_via_nic_on_non_proxy, has_udp_override) = match &target {
            PopoverTarget::Default => {
                let init = match &cfg.default_action {
                    RuleAction::Direct
                    | RuleAction::Block
                    | RuleAction::Proxy(_)
                    | RuleAction::DirectNic(_) => ActionChoice::Action(cfg.default_action.clone()),
                    _ => ActionChoice::KeepCurrent,
                };
                (
                    crate::i18n::rules::list::default_rule_title().to_owned(),
                    init,
                    false,
                    false,
                )
            }
            PopoverTarget::Rule(id) => {
                let Some(rule) = cfg.rules.iter().find(|r| &r.id == id) else {
                    return;
                };
                let init = match &rule.action {
                    RuleAction::Direct
                    | RuleAction::Block
                    | RuleAction::Proxy(_)
                    | RuleAction::DirectNic(_) => ActionChoice::Action(rule.action.clone()),
                    _ => ActionChoice::KeepCurrent,
                };
                let clears_nic =
                    rule.via_nic.is_some() && !rule.udp_action.as_ref().is_some_and(is_proxied);
                (
                    rule.name.clone(),
                    init,
                    clears_nic,
                    rule.udp_action.is_some(),
                )
            }
            PopoverTarget::RuleUdp(id) => {
                let Some(rule) = cfg.rules.iter().find(|r| &r.id == id) else {
                    return;
                };
                let init = match &rule.udp_action {
                    None => ActionChoice::FollowTcp,
                    Some(
                        a @ (RuleAction::Direct
                        | RuleAction::Block
                        | RuleAction::Proxy(_)
                        | RuleAction::DirectNic(_)),
                    ) => ActionChoice::Action(a.clone()),
                    Some(_) => ActionChoice::KeepCurrent,
                };
                let clears_nic = rule.via_nic.is_some() && !is_proxied(&rule.action);
                (tr::popover_title_udp(&rule.name), init, clears_nic, false)
            }
            PopoverTarget::Group { name, ids, .. } => {
                let init = common_action(&cfg, ids)
                    .filter(|a| {
                        matches!(
                            a,
                            RuleAction::Direct
                                | RuleAction::Block
                                | RuleAction::Proxy(_)
                                | RuleAction::DirectNic(_)
                        )
                    })
                    .map(ActionChoice::Action)
                    .unwrap_or(ActionChoice::KeepCurrent);
                let set: HashSet<&str> = ids.iter().map(String::as_str).collect();
                let any_nic = cfg.rules.iter().any(|r| {
                    set.contains(r.id.as_str())
                        && r.via_nic.is_some()
                        && !r.udp_action.as_ref().is_some_and(is_proxied)
                });
                let any_udp = cfg
                    .rules
                    .iter()
                    .any(|r| set.contains(r.id.as_str()) && r.udp_action.is_some());
                (
                    tr::popover_title_group(name, ids.len()),
                    init,
                    any_nic,
                    any_udp,
                )
            }
            PopoverTarget::Selection => {
                let ids = app.rule_batch.selected_ids();
                if ids.is_empty() {
                    return;
                }
                let init = common_action(&cfg, &ids)
                    .filter(|a| {
                        matches!(
                            a,
                            RuleAction::Direct
                                | RuleAction::Block
                                | RuleAction::Proxy(_)
                                | RuleAction::DirectNic(_)
                        )
                    })
                    .map(ActionChoice::Action)
                    .unwrap_or(ActionChoice::KeepCurrent);
                let set: HashSet<&str> = ids.iter().map(String::as_str).collect();
                let any_nic = cfg.rules.iter().any(|r| {
                    set.contains(r.id.as_str())
                        && r.via_nic.is_some()
                        && !r.udp_action.as_ref().is_some_and(is_proxied)
                });
                let any_udp = cfg
                    .rules
                    .iter()
                    .any(|r| set.contains(r.id.as_str()) && r.udp_action.is_some());
                (
                    tr::popover_title_selection(ids.len()),
                    init,
                    any_nic,
                    any_udp,
                )
            }
        };
        (
            revision,
            title,
            initial,
            clears_via_nic_on_non_proxy,
            has_udp_override,
        )
    };
    let picking_nic = matches!(&initial, ActionChoice::Action(RuleAction::DirectNic(_)));
    app.rule_screen.popover = Some(RulePopover::Action(State {
        slot,
        target,
        opened_revision,
        panel,
        choice: initial.clone(),
        initial,
        clears_via_nic_on_non_proxy,
        has_udp_override,
        picking_nic,
        title,
    }));
    cx.notify();
}

pub(super) fn confirm(
    app: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    if app.active_tab != crate::ui::NavTab::Rules || !app.give_up_untouched_rule(cx) {
        app.rule_screen.popover = None;
        cx.notify();
        return;
    }
    let Some(RulePopover::Action(state)) = &app.rule_screen.popover else {
        return;
    };
    if !state.can_confirm() {
        return;
    }
    let target = state.target.clone();
    let choice = state.choice.clone();
    let opened_revision = state.opened_revision;
    let frame = app.frame();
    if !app.allows(frame) {
        return;
    }
    if matches!(target, PopoverTarget::Group { .. })
        && app.core.config_revision() != opened_revision
    {
        app.rule_screen.popover = None;
        cx.notify();
        return;
    }
    let selection_ids = if matches!(target, PopoverTarget::Selection) {
        let rev = app.rule_revision();
        if rev != opened_revision {
            app.rule_screen.popover = None;
            cx.notify();
            return;
        }
        let rows = super::list::visible(app, cx);
        app.rule_batch
            .retain_visible(&super::batch_bar::visible_ids(&rows));
        app.rule_batch.selected_ids()
    } else {
        Vec::new()
    };
    let batch_rev = app.rule_batch.revision;
    let mut candidate = app.core.config.read().clone();
    let (changed, keep_selection) = match (&target, choice) {
        (PopoverTarget::Default, ActionChoice::Action(action)) => {
            if candidate.default_action == action {
                (0, false)
            } else {
                candidate.default_action = action;
                (1, false)
            }
        }
        (PopoverTarget::Rule(id), ActionChoice::Action(action)) => (
            batch::apply_action(&mut candidate, std::slice::from_ref(id), &action),
            false,
        ),
        (PopoverTarget::RuleUdp(id), ActionChoice::FollowTcp) => (
            batch::apply_udp_action(&mut candidate, std::slice::from_ref(id), None).0,
            false,
        ),
        (PopoverTarget::RuleUdp(id), ActionChoice::Action(action)) => (
            batch::apply_udp_action(&mut candidate, std::slice::from_ref(id), Some(&action)).0,
            false,
        ),
        (PopoverTarget::Group { ids, .. }, ActionChoice::Action(action)) => {
            (batch::apply_action(&mut candidate, ids, &action), true)
        }
        (PopoverTarget::Selection, ActionChoice::Action(action)) => (
            batch::apply_action(&mut candidate, &selection_ids, &action),
            true,
        ),
        _ => (0, false),
    };
    app.rule_screen.popover = None;
    if changed == 0 {
        cx.notify();
        return;
    }
    let msg = if matches!(
        target,
        PopoverTarget::Group { .. } | PopoverTarget::Selection
    ) {
        tr::batch_action_updated()
    } else {
        tr::updated()
    };
    app.apply_async(frame, candidate, msg, window, cx, move |app, ok, cx| {
        if ok && keep_selection && app.rule_batch.revision == batch_rev {
            app.rule_batch.revision = app.core.config_revision();
            app.sync_rule_selection(cx);
        }
    });
    cx.notify();
}

#[allow(clippy::too_many_arguments)]
pub(super) fn pill_trigger(
    app: &ProxyFilterApp,
    element_id: impl Into<ElementId>,
    kind: ActionKind,
    label: String,
    tooltip: &'static str,
    slot: PopoverSlot,
    target: PopoverTarget,
    disabled: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let theme = cx.theme();
    let accent = match kind {
        ActionKind::Direct => theme.success,
        ActionKind::Block => theme.danger,
        ActionKind::Proxy => theme.link,
        ActionKind::DirectNic => theme.chart_2,
        ActionKind::Adaptive => theme.warning,
    };
    let dark = theme.is_dark();
    let is_open = matches!(
        &app.rule_screen.popover,
        Some(RulePopover::Action(s)) if s.slot == slot && s.target == target
    );
    let trigger = Button::new(element_id)
        .dense()
        .ghost()
        .h(CONTROL_DENSE_H)
        .px_1p5()
        .rounded(px(4.))
        .border_1()
        .border_color(accent.opacity(if is_open { 0.85 } else { 0.42 }))
        .bg(crate::ui::palette::status_tint(accent, dark))
        .text_color(theme.foreground)
        .max_w_full()
        .min_w_0()
        // Buttons never shrink by default; a long node name must, to get its
        // ellipsis instead of being cut off by the column.
        .flex_shrink(1.)
        .disabled(disabled)
        .tooltip(tooltip)
        .accessibility_label(format!("{label} · {tooltip}"))
        .child(
            h_flex()
                .min_w_0()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(BADGE_TEXT)
                        .font_medium()
                        .child(label),
                )
                .child(
                    Icon::new(AssetIcon::ChevronDown)
                        .with_size(px(11.))
                        .text_color(theme.muted_foreground)
                        .flex_shrink_0(),
                ),
        );
    wrap_popover(
        is_open,
        disabled,
        slot,
        target,
        trigger,
        upstream_picker::panel_width(app),
        cx,
    )
}

pub(super) fn button_trigger(
    app: &ProxyFilterApp,
    trigger: Button,
    slot: PopoverSlot,
    target: PopoverTarget,
    disabled: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let is_open = matches!(
        &app.rule_screen.popover,
        Some(RulePopover::Action(s)) if s.slot == slot && s.target == target
    );
    wrap_popover(
        is_open,
        disabled,
        slot,
        target,
        trigger,
        upstream_picker::panel_width(app),
        cx,
    )
}

fn wrap_popover(
    is_open: bool,
    disabled: bool,
    slot: PopoverSlot,
    target: PopoverTarget,
    trigger: Button,
    width: Pixels,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    if disabled {
        return div().min_w_0().max_w_full().child(trigger);
    }
    let sk = slot.key();
    let popover_id = match &target {
        PopoverTarget::Rule(id) => format!("act-pop-{sk}-rule-{id}"),
        PopoverTarget::Default => format!("act-pop-{sk}-default"),
        PopoverTarget::RuleUdp(id) => format!("act-pop-{sk}-udp-{id}"),
        PopoverTarget::Group {
            header_ix, name, ..
        } => format!("act-pop-{sk}-grp-{header_ix}-{name}"),
        PopoverTarget::Selection => format!("act-pop-{sk}-sel"),
    };
    let entity = cx.entity().downgrade();
    let change_target = target.clone();
    let change_entity = entity.clone();
    let content_entity = entity;
    let anchor = match &target {
        PopoverTarget::Group { .. } => Anchor::TopRight,
        _ => Anchor::TopLeft,
    };
    div().min_w_0().max_w_full().child(
        Popover::new(popover_id)
            .anchor(anchor)
            .offset(px(4.))
            .overlay_closable(true)
            .open(is_open)
            .p_2p5()
            .w(width)
            .trigger(trigger)
            .on_open_change(move |open, window, cx| {
                let target = change_target.clone();
                let _ = change_entity.update(cx, |app, cx| {
                    if *open {
                        open_inner(app, slot, target, window, cx);
                    } else if matches!(
                        &app.rule_screen.popover,
                        Some(RulePopover::Action(s)) if s.slot == slot && s.target == target
                    ) {
                        app.rule_screen.popover = None;
                        cx.notify();
                    }
                });
            })
            .content(move |_, _, cx| {
                let entity = content_entity.clone();
                let Some(panel) = entity
                    .read_with(cx, |app, cx| render_panel(app, entity.clone(), cx))
                    .ok()
                    .flatten()
                else {
                    return div().into_any_element();
                };
                panel.into_any_element()
            }),
    )
}

fn open_inner(
    app: &mut ProxyFilterApp,
    slot: PopoverSlot,
    target: PopoverTarget,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    open(app, slot, target, window, cx);
}

fn choice_label(
    cfg: &AppConfig,
    choice: &ActionChoice,
    adapters: &[proxyfilter_core::NetworkInterfaceInfo],
) -> String {
    match choice {
        ActionChoice::KeepCurrent => tr::popover_keep_current().to_owned(),
        ActionChoice::FollowTcp => tr::popover_follow_tcp().to_owned(),
        ActionChoice::Action(RuleAction::DirectNic(id)) => {
            let names = super::rows::all_nic_names(adapters);
            match crate::ui::widgets::egress_picker::nic_set_name(id, |m| names.get(m).cloned()) {
                Some(name) => tr::list::nic_pill(name),
                None => crate::i18n::rule_editor::adapter_direct().to_owned(),
            }
        }
        ActionChoice::Action(action) => {
            super::rows::describe_action_with_groups(
                action,
                &cfg.proxies,
                &cfg.proxy_groups,
                &cfg.proxy_chains,
            )
            .1
        }
    }
}

fn render_panel(app: &ProxyFilterApp, entity: WeakEntity<ProxyFilterApp>, cx: &App) -> Option<Div> {
    let RulePopover::Action(state) = app.rule_screen.popover.as_ref()? else {
        return None;
    };
    let theme = cx.theme();
    let is_udp = state.is_udp();
    let picking_nic = state.picking_nic;
    let current_choice = state.choice.clone();
    let can_confirm = state.can_confirm();
    let (rows, preview) = {
        let cfg = app.core.config.read();
        (
            collect_rows(&cfg),
            choice_label(&cfg, &current_choice, app.adapters()),
        )
    };
    let choice_non_proxy = match &current_choice {
        ActionChoice::Action(a) => !is_proxied(a),
        ActionChoice::FollowTcp => is_udp,
        ActionChoice::KeepCurrent => false,
    };

    let quick_btn = |id: &'static str, label: &'static str, choice: ActionChoice| {
        let active = !picking_nic && current_choice == choice;
        let e = entity.clone();
        let mut btn = Button::new(id).h(CONTROL_H);
        if active {
            btn = btn.primary().icon(AssetIcon::Check);
        }
        btn.text_label(label)
            .on_click(move |_, _, cx| {
                let choice = choice.clone();
                let _ = e.update(cx, |this, cx| {
                    if let Some(RulePopover::Action(s)) = &mut this.rule_screen.popover {
                        s.picking_nic = false;
                        s.choice = choice;
                    }
                    cx.notify();
                });
            })
            .into_any_element()
    };

    let nic_active = picking_nic
        || matches!(
            &current_choice,
            ActionChoice::Action(RuleAction::DirectNic(_))
        );
    let nic_e = entity.clone();
    let mut nic_btn = Button::new("act-pop-direct-nic").h(CONTROL_H);
    if nic_active {
        nic_btn = nic_btn.primary().icon(AssetIcon::EthernetPort);
    } else {
        nic_btn = nic_btn.icon(AssetIcon::EthernetPort);
    }
    let nic_btn = nic_btn
        .text_label(tr::direct_nic())
        .on_click(move |_, _, cx| {
            let _ = nic_e.update(cx, |this, cx| {
                this.ensure_interfaces_loaded(cx);
                if let Some(RulePopover::Action(s)) = &mut this.rule_screen.popover {
                    s.picking_nic = true;
                }
                cx.notify();
            });
        })
        .into_any_element();

    let mut panel = Panel::new(
        rows,
        Rc::new(|this, row, double, window, cx| {
            if let Some(RulePopover::Action(s)) = &mut this.rule_screen.popover {
                s.picking_nic = false;
                s.choice = ActionChoice::Action(RuleAction::Proxy(row.id.clone()));
            }
            if double {
                confirm(this, window, cx);
            } else {
                cx.notify();
            }
        }),
    );
    panel.title = Some(state.title.clone().into());
    panel.hint = Some(tr::popover_hint().into());
    panel.udp = is_udp;
    if let ActionChoice::Action(RuleAction::Proxy(id)) = &current_choice {
        panel.selected = vec![id.clone()];
    }
    if is_udp {
        panel.quick.push(quick_btn(
            "act-pop-follow-tcp",
            tr::popover_follow_tcp(),
            ActionChoice::FollowTcp,
        ));
    }
    panel.quick.push(quick_btn(
        "act-pop-direct",
        tr::direct(),
        ActionChoice::Action(RuleAction::Direct),
    ));
    panel.quick.push(nic_btn);
    panel.quick.push(quick_btn(
        "act-pop-block",
        tr::block(),
        ActionChoice::Action(RuleAction::Block),
    ));
    if nic_active {
        let selected_nic = match &current_choice {
            ActionChoice::Action(RuleAction::DirectNic(id)) => Some(id.as_str()),
            _ => None,
        };
        let refresh_e = entity.clone();
        let header = h_flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .text_size(CAPTION)
                    .text_color(theme.muted_foreground)
                    .child(tr::detail_pick_nic()),
            )
            .child(
                Button::new("act-pop-refresh-nic")
                    .dense()
                    .ghost()
                    .icon(AssetIcon::RefreshCw)
                    .tooltip(tr::detail_refresh_nic())
                    .on_click(move |_, window, cx| {
                        let _ = refresh_e.update(cx, |this, cx| {
                            this.refresh_interfaces(window, cx);
                        });
                    }),
            );
        let mut grid = h_flex().w_full().flex_wrap().gap_1p5();
        for (ix, nic) in app.adapters().iter().enumerate() {
            let active = selected_nic == Some(nic.id.as_str());
            let name = if nic.friendly_name.is_empty() {
                nic.name.clone()
            } else {
                nic.friendly_name.clone()
            };
            let label = match (nic.is_up, nic.ipv4.first()) {
                (true, Some(ip)) => format!("{name} ({ip})"),
                (false, _) => format!("{name} · {}", tr::nic_offline()),
                _ => name,
            };
            let id = nic.id.clone();
            let pick_e = entity.clone();
            let mut btn = Button::new(SharedString::from(format!("act-pop-nic-{ix}")))
                .dense()
                .disabled(!nic.is_up);
            if active {
                btn = btn.primary().icon(AssetIcon::Check);
            }
            grid = grid.child(btn.text_label(label).on_click(move |_, _, cx| {
                let id = id.clone();
                let _ = pick_e.update(cx, |this, cx| {
                    if let Some(RulePopover::Action(s)) = &mut this.rule_screen.popover {
                        s.picking_nic = true;
                        s.choice = ActionChoice::Action(RuleAction::DirectNic(id));
                    }
                    cx.notify();
                });
            }));
        }
        panel.notes.push(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(header)
                .child(if app.adapters().is_empty() {
                    div()
                        .text_size(CAPTION)
                        .text_color(theme.muted_foreground)
                        .child(tr::detail_no_nic_info())
                } else {
                    grid
                })
                .into_any_element(),
        );
    }
    if state.clears_via_nic_on_non_proxy && choice_non_proxy {
        panel.notes.push(
            div()
                .text_size(CAPTION)
                .text_color(theme.warning)
                .child(prose(tr::popover_via_nic_cleared()))
                .into_any_element(),
        );
    }
    if state.has_udp_override && !is_udp {
        panel.notes.push(
            div()
                .text_size(CAPTION)
                .text_color(theme.muted_foreground)
                .child(tr::popover_keep_udp_override())
                .into_any_element(),
        );
    }
    panel.summary = Some(tr::popover_selected_preview(&preview).into());
    let confirm_entity = entity.clone();
    panel.action = Some(
        Button::new("act-pop-confirm")
            .primary()
            .text_label(tr::popover_confirm())
            .disabled(!can_confirm)
            .on_click(move |_, window, cx| {
                let _ = confirm_entity.update(cx, |this, cx| {
                    confirm(this, window, cx);
                });
            })
            .into_any_element(),
    );
    panel.on_submit = Some(Rc::new(confirm));
    Some(upstream_picker::render_panel(
        app,
        &entity,
        &state.panel,
        panel,
        cx,
    ))
}
