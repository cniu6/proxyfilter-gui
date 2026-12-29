//! Non-modal floating popover for switching exit actions / proxy nodes inline.
//!
//! Shared by individual rule rows (including the built-in Default rule), the
//! detail panel's action and UDP override pills, group headers, and the batch
//! bar. Clicking outside or pressing `Esc` dismisses immediately without any
//! modal close button; selecting an option and clicking Confirm commits one
//! atomic config transaction.
use super::{batch, rows::ActionKind, screen::RulePopover};
use crate::i18n::{nodes as n_tr, rules as tr, rules::editor as e_tr};
use crate::ui::fields::Field;
use crate::ui::rule_draft::{udp_fit, udp_node_ok, UdpFit};
use crate::ui::tokens::{BADGE_TEXT, BODY, CAPTION, CONTROL_DENSE_H, CONTROL_H};
use crate::ui::widgets::control::{search_input, ControlExt};
use crate::ui::widgets::pill::{tag_pill, TagTone};
use crate::ui::widgets::prose::prose;
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::theme::ActiveTheme;
use gpui_kit::component::{h_flex, v_flex, Disableable, Icon, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{
    preview_group_resolution_with_chains, AppConfig, ProxyGroupStrategy, RuleAction,
    TransportProtocol,
};
use std::collections::HashSet;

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
    pub(super) search: Field,
    pub(super) choice: ActionChoice,
    pub(super) initial: ActionChoice,
    pub(super) clears_via_nic_on_non_proxy: bool,
    pub(super) has_udp_override: bool,
    pub(super) title: String,
    _sub: Subscription,
}

impl State {
    pub(super) fn refresh_language(&self, window: &mut Window, cx: &mut App) {
        self.search.refresh(window, cx);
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
    let search = Field::new("", tr::popover_search_target, window, cx);
    let entity = search.entity();
    let sub = cx.subscribe(
        &entity,
        |_, _, event: &gpui_kit::component::input::InputEvent, cx| {
            if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                cx.notify();
            }
        },
    );
    let (opened_revision, title, initial, clears_via_nic_on_non_proxy, has_udp_override) = {
        let (revision, cfg) = app.core.config_snapshot();
        let (title, initial, clears_via_nic_on_non_proxy, has_udp_override) = match &target {
            PopoverTarget::Default => {
                let init = match &cfg.default_action {
                    RuleAction::Direct | RuleAction::Block | RuleAction::Proxy(_) => {
                        ActionChoice::Action(cfg.default_action.clone())
                    }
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
                    RuleAction::Direct | RuleAction::Block | RuleAction::Proxy(_) => {
                        ActionChoice::Action(rule.action.clone())
                    }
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
                    Some(a @ (RuleAction::Direct | RuleAction::Block | RuleAction::Proxy(_))) => {
                        ActionChoice::Action(a.clone())
                    }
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
                            RuleAction::Direct | RuleAction::Block | RuleAction::Proxy(_)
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
                            RuleAction::Direct | RuleAction::Block | RuleAction::Proxy(_)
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
    app.rule_screen.popover = Some(RulePopover::Action(State {
        slot,
        target,
        opened_revision,
        search,
        choice: initial.clone(),
        initial,
        clears_via_nic_on_non_proxy,
        has_udp_override,
        title,
        _sub: sub,
    }));
    cx.notify();
}

pub(super) fn confirm(
    app: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    if app.rule.is_some() || app.active_tab != crate::ui::NavTab::Rules {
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
        panel_width(app),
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
        panel_width(app),
        cx,
    )
}

/// The picker grows with the window, so long node names have room.
fn panel_width(app: &ProxyFilterApp) -> Pixels {
    px((app.desk.view.0 * 0.3).clamp(340., 560.).floor())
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui::views::rules) enum TargetKind {
    Group,
    Chain,
    Node,
}

pub(in crate::ui::views::rules) struct TargetRow {
    pub(in crate::ui::views::rules) id: String,
    pub(in crate::ui::views::rules) name: String,
    pub(in crate::ui::views::rules) meta: String,
    pub(in crate::ui::views::rules) kind: TargetKind,
    udp_capable: bool,
    udp_eligible: bool,
    /// Why the row cannot be picked for UDP.
    udp_reason: Option<&'static str>,
    pub(in crate::ui::views::rules) status: String,
}

pub(in crate::ui::views::rules) fn collect_targets(
    app: &ProxyFilterApp,
    is_udp: bool,
    query: &str,
) -> Vec<TargetRow> {
    let cfg = app.core.config.read();
    let q = query.trim().to_lowercase();
    let matches_q = |name: &str, meta: &str, tags: &[String]| {
        if q.is_empty() {
            return true;
        }
        let mut hay = format!("{name} {meta}");
        for t in tags {
            hay.push(' ');
            hay.push_str(t);
        }
        hay.to_lowercase().contains(&q)
    };
    let mut rows = Vec::new();
    for g in &cfg.proxy_groups {
        let strat = match g.strategy {
            ProxyGroupStrategy::Manual => n_tr::strat_manual(),
            ProxyGroupStrategy::AutoFastest => n_tr::strat_auto(),
            ProxyGroupStrategy::Failover => n_tr::strat_failover(),
            ProxyGroupStrategy::LoadBalance => n_tr::strat_lb(),
            ProxyGroupStrategy::Random => n_tr::strat_random(),
        };
        let meta = e_tr::group_kind_tag(strat);
        if !matches_q(&g.name, &meta, &[]) {
            continue;
        }
        let res = preview_group_resolution_with_chains(
            &g.id,
            if is_udp {
                TransportProtocol::Udp
            } else {
                TransportProtocol::Tcp
            },
            &cfg.proxies,
            &cfg.proxy_groups,
            &cfg.proxy_chains,
        );
        let status = match res.resolved_node_id {
            Some(ref nid) => cfg
                .proxies
                .iter()
                .find(|n| n.id == *nid)
                .map(|n| n.name.clone())
                .or_else(|| {
                    cfg.proxy_chains
                        .iter()
                        .find(|c| c.id == *nid)
                        .map(|c| c.name.clone())
                })
                .unwrap_or_else(|| e_tr::unprobed().to_owned()),
            None if res.fallback_direct => n_tr::resolved_direct().to_owned(),
            None => n_tr::resolved_none().to_owned(),
        };
        let udp_ok = preview_group_resolution_with_chains(
            &g.id,
            TransportProtocol::Udp,
            &cfg.proxies,
            &cfg.proxy_groups,
            &cfg.proxy_chains,
        )
        .resolved_node_id
        .is_some();
        rows.push(TargetRow {
            id: g.id.clone(),
            name: g.name.clone(),
            meta,
            kind: TargetKind::Group,
            udp_capable: udp_ok,
            udp_eligible: udp_ok,
            udp_reason: (!udp_ok).then(e_tr::udp_empty_group),
            status,
        });
    }
    for c in &cfg.proxy_chains {
        let meta = crate::i18n::chains::type_label(c.hops.len());
        if !matches_q(&c.name, &meta, &[]) {
            continue;
        }
        rows.push(TargetRow {
            id: c.id.clone(),
            name: c.name.clone(),
            meta,
            kind: TargetKind::Chain,
            udp_capable: false,
            udp_eligible: false,
            udp_reason: Some(e_tr::udp_unsupported_chain()),
            status: app
                .core
                .probe_status(&c.id)
                .unwrap_or_else(|| e_tr::unprobed().to_owned()),
        });
    }
    for n in &cfg.proxies {
        let meta = n.protocol.label().to_owned();
        if !matches_q(&n.name, &meta, &n.tags) {
            continue;
        }
        rows.push(TargetRow {
            id: n.id.clone(),
            name: n.name.clone(),
            meta,
            kind: TargetKind::Node,
            udp_capable: n.supports_udp,
            udp_eligible: udp_node_ok(n),
            udp_reason: match udp_fit(n) {
                UdpFit::Ready => None,
                UdpFit::Disabled => Some(e_tr::udp_disabled()),
                UdpFit::Protocol => Some(e_tr::udp_unsupported_protocol()),
                UdpFit::Credentials => Some(e_tr::udp_bad_credentials()),
            },
            status: app
                .core
                .probe_status(&n.id)
                .unwrap_or_else(|| e_tr::unprobed().to_owned()),
        });
    }
    rows
}

fn choice_label(cfg: &AppConfig, choice: &ActionChoice) -> String {
    match choice {
        ActionChoice::KeepCurrent => tr::popover_keep_current().to_owned(),
        ActionChoice::FollowTcp => tr::popover_follow_tcp().to_owned(),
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
    let theme = cx.theme().clone();
    let is_udp = state.is_udp();
    let query = state.search.text(cx);
    let targets = collect_targets(app, is_udp, &query);
    let current_choice = state.choice.clone();
    let can_confirm = state.can_confirm();
    let preview = {
        let cfg = app.core.config.read();
        choice_label(&cfg, &current_choice)
    };
    let choice_non_proxy = match &current_choice {
        ActionChoice::Action(a) => !is_proxied(a),
        ActionChoice::FollowTcp => is_udp,
        ActionChoice::KeepCurrent => false,
    };
    let show_nic_warn = state.clears_via_nic_on_non_proxy && choice_non_proxy;
    let show_udp_note = state.has_udp_override && !is_udp;

    let quick_btn = |id: &'static str, label: &'static str, choice: ActionChoice| {
        let active = current_choice == choice;
        let e = entity.clone();
        let mut btn = Button::new(id).h(CONTROL_H);
        if active {
            btn = btn.primary().icon(AssetIcon::Check);
        }
        btn.text_label(label).on_click(move |_, _, cx| {
            let choice = choice.clone();
            let _ = e.update(cx, |this, cx| {
                if let Some(RulePopover::Action(s)) = &mut this.rule_screen.popover {
                    s.choice = choice;
                }
                cx.notify();
            });
        })
    };

    let mut quick_row = h_flex().items_center().gap_1p5().flex_wrap();
    if is_udp {
        quick_row = quick_row.child(quick_btn(
            "act-pop-follow-tcp",
            tr::popover_follow_tcp(),
            ActionChoice::FollowTcp,
        ));
    }
    quick_row = quick_row
        .child(quick_btn(
            "act-pop-direct",
            tr::direct(),
            ActionChoice::Action(RuleAction::Direct),
        ))
        .child(quick_btn(
            "act-pop-block",
            tr::block(),
            ActionChoice::Action(RuleAction::Block),
        ));

    let mut list = v_flex().gap_0p5().w_full();
    if targets.is_empty() {
        list = list.child(
            div()
                .py_3()
                .text_center()
                .text_size(CAPTION)
                .text_color(theme.muted_foreground)
                .child(tr::popover_no_targets()),
        );
    } else {
        for (kind, heading) in [
            (TargetKind::Group, tr::popover_section_groups()),
            (TargetKind::Chain, tr::popover_section_chains()),
            (TargetKind::Node, tr::popover_section_nodes()),
        ] {
            let section: Vec<&TargetRow> = targets.iter().filter(|r| r.kind == kind).collect();
            if section.is_empty() {
                continue;
            }
            list = list.child(
                div()
                    .px_1p5()
                    .pt_1p5()
                    .pb_0p5()
                    .text_size(BADGE_TEXT)
                    .font_medium()
                    .text_color(theme.muted_foreground)
                    .child(heading),
            );
            for row in section {
                let target_action = RuleAction::Proxy(row.id.clone());
                let picked = current_choice == ActionChoice::Action(target_action.clone());
                let disabled = is_udp && !row.udp_eligible;
                let e = entity.clone();
                let mut item = Button::new(format!("act-pop-item-{}", row.id))
                    .w_full()
                    .h(CONTROL_H)
                    .px_2()
                    .ghost()
                    .disabled(disabled)
                    .when(picked, |b| {
                        b.bg(theme.primary.opacity(0.14))
                            .border_1()
                            .border_color(theme.primary.opacity(0.6))
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .w(px(14.))
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(picked, |d| {
                                        d.child(
                                            Icon::new(AssetIcon::Check)
                                                .with_size(px(13.))
                                                .text_color(theme.primary),
                                        )
                                    }),
                            )
                            // The name is what the user picks by: it keeps its
                            // width and the protocol details shrink first.
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .max_w(panel_width(app) - px(140.))
                                    .truncate()
                                    .text_size(BODY)
                                    .when(picked, |d| d.font_medium())
                                    .child(row.name.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_right()
                                    .text_size(CAPTION)
                                    .text_color(theme.muted_foreground)
                                    .child(row.meta.clone()),
                            )
                            .child(tag_pill(
                                match row.udp_reason {
                                    Some(reason) if is_udp => reason,
                                    _ if row.udp_capable => "TCP+UDP",
                                    _ => "TCP",
                                },
                                if row.kind != TargetKind::Node {
                                    TagTone::Accent
                                } else {
                                    TagTone::Neutral
                                },
                                cx,
                            ))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .max_w(px(74.))
                                    .truncate()
                                    .text_size(CAPTION)
                                    .text_color(theme.muted_foreground)
                                    .child(row.status.clone()),
                            ),
                    )
                    .on_click(move |event: &ClickEvent, window, cx| {
                        let action = target_action.clone();
                        let submit_now = event.click_count() == 2;
                        let _ = e.update(cx, |this, cx| {
                            if let Some(RulePopover::Action(s)) = &mut this.rule_screen.popover {
                                s.choice = ActionChoice::Action(action);
                            }
                            if submit_now {
                                confirm(this, window, cx);
                            } else {
                                cx.notify();
                            }
                        });
                    });
                if picked {
                    item = item.toggled(true);
                }
                list = list.child(item);
            }
        }
    }

    let confirm_entity = entity.clone();
    let enter_entity = entity;
    let mut panel = v_flex()
        .w_full()
        .gap_2()
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "enter" && !event.keystroke.modifiers.shift {
                let _ = enter_entity.update(cx, |this, cx| {
                    confirm(this, window, cx);
                });
                cx.stop_propagation();
            }
        })
        .child(
            v_flex()
                .gap_0p5()
                .child(
                    div()
                        .text_size(BODY)
                        .font_semibold()
                        .truncate()
                        .child(state.title.clone()),
                )
                .child(
                    div()
                        .text_size(CAPTION)
                        .text_color(theme.muted_foreground)
                        .child(prose(tr::popover_hint())),
                ),
        )
        .child(search_input(
            &state.search.entity(),
            tr::popover_search_target(),
        ))
        .child(quick_row)
        .child(div().h(px(1.)).w_full().bg(theme.border))
        .child(
            div()
                .max_h(px(236.))
                .w_full()
                .overflow_y_scrollbar()
                .child(list),
        );

    if show_nic_warn {
        panel = panel.child(
            div()
                .text_size(CAPTION)
                .text_color(theme.warning)
                .child(prose(tr::popover_via_nic_cleared())),
        );
    }
    if show_udp_note {
        panel = panel.child(
            div()
                .text_size(CAPTION)
                .text_color(theme.muted_foreground)
                .child(tr::popover_keep_udp_override()),
        );
    }
    panel = panel.child(
        h_flex()
            .pt_1()
            .border_t_1()
            .border_color(theme.border)
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(CAPTION)
                    .text_color(theme.muted_foreground)
                    .child(tr::popover_selected_preview(&preview)),
            )
            .child(
                Button::new("act-pop-confirm")
                    .primary()
                    .text_label(tr::popover_confirm())
                    .disabled(!can_confirm)
                    .on_click(move |_, window, cx| {
                        let _ = confirm_entity.update(cx, |this, cx| {
                            confirm(this, window, cx);
                        });
                    }),
            ),
    );
    Some(panel)
}
