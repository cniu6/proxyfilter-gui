//! Proxy-node pickers shared by the TCP action and the optional UDP split.
//! UDP candidates are limited to unauthenticated SOCKS5 upstreams with UDP
//! enabled; ineligible rows render disabled and the reason shows once.
use crate::i18n::{nodes as n_tr, rules::editor as tr};
use crate::ui::tokens::BODY;
use crate::ui::{
    components::hint,
    controls::{pick_list_height, PICK_ROW_H},
    rule_draft::{udp_node_ok, ActionDraft, RuleDraft, Slot},
    widgets::pill::{tag_pill, TagTone},
    ProxyFilterApp,
};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{button::Button, h_flex, theme::ActiveTheme, v_flex, Disableable};
use gpui_kit::*;
use proxyfilter_core::{
    preview_group_resolution_with_chains, ProxyGroupStrategy, TransportProtocol,
};

/// Which action selector a picker edits; UDP rows filter by engine support.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Side {
    Tcp,
    Udp,
}

impl Side {
    pub(super) fn slot(self) -> Slot {
        match self {
            Self::Tcp => Slot::Action,
            Self::Udp => Slot::UdpAction,
        }
    }

    pub(super) fn is_udp(self) -> bool {
        self == Self::Udp
    }

    /// Element-id fragment; the TCP and UDP pickers render side by side.
    fn key(self) -> &'static str {
        match self {
            Self::Tcp => "tcp",
            Self::Udp => "udp",
        }
    }
}

/// `None` only for the optional UDP split while it is disabled; renderers
/// skip that side and click handlers ignore the event instead of panicking.
pub(super) fn form(draft: &mut RuleDraft, side: Side) -> Option<&mut ActionDraft> {
    match side {
        Side::Tcp => Some(&mut draft.action),
        Side::Udp => draft.udp.as_mut(),
    }
}

pub(super) fn form_ref(draft: &RuleDraft, side: Side) -> Option<&ActionDraft> {
    match side {
        Side::Tcp => Some(&draft.action),
        Side::Udp => draft.udp.as_ref(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TargetKind {
    Group,
    Chain,
    Node,
}

/// Display fields only; node ids never reach a label.
struct NodeRow {
    id: String,
    name: String,
    protocol: String,
    kind: TargetKind,
    udp_capable: bool,
    udp_eligible: bool,
}

fn node_rows(app: &ProxyFilterApp, include_groups: bool) -> Vec<NodeRow> {
    let cfg = app.core.config.read();
    let mut all = Vec::with_capacity(
        cfg.proxies.len()
            + if include_groups {
                cfg.proxy_groups.len() + cfg.proxy_chains.len()
            } else {
                0
            },
    );
    if include_groups {
        for group in &cfg.proxy_groups {
            let strat = match group.strategy {
                ProxyGroupStrategy::Manual => n_tr::strat_manual(),
                ProxyGroupStrategy::AutoFastest => n_tr::strat_auto(),
                ProxyGroupStrategy::Failover => n_tr::strat_failover(),
                ProxyGroupStrategy::LoadBalance => n_tr::strat_lb(),
            };
            let udp_ok = preview_group_resolution_with_chains(
                &group.id,
                TransportProtocol::Udp,
                &cfg.proxies,
                &cfg.proxy_groups,
                &cfg.proxy_chains,
            )
            .resolved_node_id
            .is_some();
            all.push(NodeRow {
                id: group.id.clone(),
                name: group.name.clone(),
                protocol: tr::group_kind_tag(strat),
                kind: TargetKind::Group,
                udp_capable: udp_ok,
                udp_eligible: udp_ok,
            });
        }
    }
    if include_groups {
        // Chains carry TCP only, so they are never offered for the UDP split.
        for chain in &cfg.proxy_chains {
            all.push(NodeRow {
                id: chain.id.clone(),
                name: chain.name.clone(),
                protocol: crate::i18n::chains::type_label(chain.hops.len()),
                kind: TargetKind::Chain,
                udp_capable: false,
                udp_eligible: false,
            });
        }
    }
    for node in &cfg.proxies {
        all.push(NodeRow {
            id: node.id.clone(),
            name: node.name.clone(),
            protocol: node.protocol.label().to_owned(),
            kind: TargetKind::Node,
            udp_capable: node.supports_udp,
            udp_eligible: udp_node_ok(node),
        });
    }
    all
}

fn picked(form: &ActionDraft, row: &NodeRow, multi: bool) -> bool {
    if multi {
        form.adaptive.candidates.iter().any(|id| id == &row.id)
    } else {
        form.node.as_deref() == Some(row.id.as_str())
    }
}

fn node_button(
    app: &ProxyFilterApp,
    side: Side,
    row: &NodeRow,
    multi: bool,
    picked_now: bool,
    cx: &Context<ProxyFilterApp>,
) -> Button {
    let id = row.id.clone();
    let status = match row.kind {
        TargetKind::Chain => app
            .core
            .probe_status(&row.id)
            .unwrap_or_else(|| tr::unprobed().to_owned()),
        TargetKind::Group => {
            let cfg = app.core.config.read();
            let res = preview_group_resolution_with_chains(
                &row.id,
                if side.is_udp() {
                    TransportProtocol::Udp
                } else {
                    TransportProtocol::Tcp
                },
                &cfg.proxies,
                &cfg.proxy_groups,
                &cfg.proxy_chains,
            );
            match res.resolved_node_id {
                // A group may resolve to one of its chains as well as a node.
                Some(nid) => cfg
                    .proxies
                    .iter()
                    .find(|n| n.id == nid)
                    .map(|n| n.name.clone())
                    .or_else(|| {
                        cfg.proxy_chains
                            .iter()
                            .find(|c| c.id == nid)
                            .map(|c| c.name.clone())
                    })
                    .unwrap_or_else(|| tr::unprobed().to_owned()),
                None if res.fallback_direct => n_tr::resolved_direct().to_owned(),
                None => n_tr::resolved_none().to_owned(),
            }
        }
        TargetKind::Node => app
            .core
            .probe_status(&row.id)
            .unwrap_or_else(|| tr::unprobed().to_owned()),
    };
    let a11y = format!(
        "{} · {} · {} · {status}",
        row.name,
        row.protocol,
        if row.udp_capable { "TCP+UDP" } else { "TCP" },
    );
    let inner = h_flex()
        .w_full()
        .items_center()
        .gap_2()
        .min_w_0()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(BODY)
                .truncate()
                .child(row.name.clone()),
        )
        .child(hint(row.protocol.clone(), cx))
        .child(tag_pill(
            if row.udp_capable { "TCP+UDP" } else { "TCP" },
            if row.kind != TargetKind::Node {
                TagTone::Accent
            } else {
                TagTone::Neutral
            },
            cx,
        ))
        .child(hint(status, cx));
    let mut button = Button::new(format!("node-row-{}-{}", side.key(), row.id))
        .w_full()
        .h(crate::ui::tokens::TABLE_ROW_H)
        .toggled(picked_now)
        .accessibility_label(a11y)
        .child(inner);
    if picked_now {
        let primary = cx.theme().primary;
        button = button.bg(primary.opacity(0.16)).border_color(primary);
    }
    if side.is_udp() && !row.udp_eligible {
        return button.disabled(true);
    }
    button.on_click(cx.listener(move |this, _, _, cx| {
        if let Some(draft) = this.rule.as_mut() {
            if let Some(form) = form(draft, side) {
                if multi {
                    let candidates = &mut form.adaptive.candidates;
                    if let Some(at) = candidates.iter().position(|c| c == &id) {
                        candidates.remove(at);
                    } else {
                        candidates.push(id.clone());
                    }
                } else {
                    form.node = Some(id.clone());
                }
                draft.touch_action();
            }
        }
        cx.notify();
    }))
}

pub(super) fn node_list(
    app: &ProxyFilterApp,
    draft: &RuleDraft,
    side: Side,
    multi: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let Some(form) = form_ref(draft, side) else {
        return v_flex();
    };
    let rows = std::rc::Rc::new(node_rows(app, !multi));
    let total = rows.len();
    let mut body = v_flex().gap_1();
    if side.is_udp() {
        body = body.child(hint(tr::udp_node_hint(), cx));
    }
    if total == 0 {
        return body.child(hint(tr::no_upstreams(), cx));
    }
    // Virtual list: only rows inside the bounded viewport are built, and the
    // selection lives in the draft by node id, never by row index.
    let list_id = match side {
        Side::Tcp => "node-list-tcp",
        Side::Udp => "node-list-udp",
    };
    let list = uniform_list(
        list_id,
        total,
        cx.processor(
            move |this: &mut ProxyFilterApp, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|i| rows.get(i))
                    .map(|row| {
                        let now = this
                            .rule
                            .as_ref()
                            .and_then(|d| form_ref(d, side))
                            .is_some_and(|f| picked(f, row, multi));
                        div()
                            .h(PICK_ROW_H)
                            .py(px(2.))
                            .child(node_button(this, side, row, multi, now, cx))
                            .into_any_element()
                    })
                    .collect::<Vec<_>>()
            },
        ),
    )
    .track_scroll(&form.scroll)
    .size_full();
    body.child(
        div()
            .relative()
            .w_full()
            .h(pick_list_height(total))
            .child(list)
            .vertical_scrollbar(&form.scroll),
    )
}
/// Single-select proxy node list for one action kind.
pub(super) fn proxy_picker(
    app: &ProxyFilterApp,
    draft: &RuleDraft,
    side: Side,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let title = if side.is_udp() {
        tr::udp_upstream_nodes()
    } else {
        tr::proxy_nodes()
    };
    v_flex()
        .gap_1()
        .child(hint(title, cx))
        .child(node_list(app, draft, side, false, cx))
}
