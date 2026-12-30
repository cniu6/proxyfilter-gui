//! Shared upstream picker displaying proxy groups (with strategy and live
//! resolution), multi-hop chains, and single nodes with protocol, TCP/UDP
//! capability pills, and probe status inside a bounded virtual list.
use crate::i18n::{nodes as n_tr, rules::editor as tr};
use crate::ui::components::hint;
use crate::ui::controls::{pick_list_height, PICK_ROW_H};
use crate::ui::rule_draft::{udp_fit, UdpFit};
use crate::ui::tokens::BODY;
use crate::ui::widgets::pill::{tag_pill, TagTone};
use crate::ui::ProxyFilterApp;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{button::Button, h_flex, theme::ActiveTheme, v_flex, Disableable};
use gpui_kit::*;
use proxyfilter_core::{
    preview_group_resolution_with_chains, AppConfig, ProxyGroupStrategy, TransportProtocol,
};
use std::rc::Rc;

/// Kind of selectable upstream entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TargetKind {
    Group,
    Chain,
    Node,
}

/// Whether an upstream entry can carry UDP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowFit {
    Node(UdpFit),
    Group(bool),
    Chain,
}

impl RowFit {
    pub(crate) fn pickable_udp(self) -> bool {
        matches!(
            self,
            Self::Node(UdpFit::Ready | UdpFit::Disabled) | Self::Group(true)
        )
    }

    pub(crate) fn udp_label(self, enabling: bool) -> &'static str {
        match self {
            Self::Node(UdpFit::Ready) | Self::Group(true) => "TCP+UDP",
            Self::Node(UdpFit::Disabled) if enabling => tr::udp_will_enable(),
            Self::Node(UdpFit::Disabled) => tr::udp_disabled(),
            Self::Node(UdpFit::Protocol) => tr::udp_unsupported_protocol(),
            Self::Node(UdpFit::Credentials) => tr::udp_bad_credentials(),
            Self::Group(false) => tr::udp_empty_group(),
            Self::Chain => tr::udp_unsupported_chain(),
        }
    }

    pub(crate) fn capability_tag(self, udp: bool, enabling: bool) -> &'static str {
        if udp {
            self.udp_label(enabling)
        } else if matches!(self, Self::Node(UdpFit::Ready) | Self::Group(true)) {
            "TCP+UDP"
        } else {
            "TCP"
        }
    }
}

/// Display fields only; raw upstream IDs never appear in labels.
#[derive(Debug, Clone)]
pub(crate) struct UpstreamRow {
    pub id: String,
    pub name: String,
    pub protocol: String,
    pub kind: TargetKind,
    pub fit: RowFit,
}

/// Collects proxy groups, multi-hop chains, and nodes in display order.
pub(crate) fn collect_rows(cfg: &AppConfig, include_groups: bool) -> Vec<UpstreamRow> {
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
                ProxyGroupStrategy::Random => n_tr::strat_random(),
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
            all.push(UpstreamRow {
                id: group.id.clone(),
                name: group.name.clone(),
                protocol: tr::group_kind_tag(strat),
                kind: TargetKind::Group,
                fit: RowFit::Group(udp_ok),
            });
        }
        // Chains carry TCP only.
        for chain in &cfg.proxy_chains {
            all.push(UpstreamRow {
                id: chain.id.clone(),
                name: chain.name.clone(),
                protocol: crate::i18n::chains::type_label(chain.hops.len()),
                kind: TargetKind::Chain,
                fit: RowFit::Chain,
            });
        }
    }
    for node in &cfg.proxies {
        all.push(UpstreamRow {
            id: node.id.clone(),
            name: node.name.clone(),
            protocol: node.protocol.label().to_owned(),
            kind: TargetKind::Node,
            fit: RowFit::Node(udp_fit(node)),
        });
    }
    all
}

/// Live probe latency or resolved member name for one upstream row.
pub(crate) fn row_status(app: &ProxyFilterApp, row: &UpstreamRow, udp: bool) -> String {
    match row.kind {
        TargetKind::Chain | TargetKind::Node => app
            .core
            .probe_status(&row.id)
            .unwrap_or_else(|| tr::unprobed().to_owned()),
        TargetKind::Group => {
            let cfg = app.core.config.read();
            let res = preview_group_resolution_with_chains(
                &row.id,
                if udp {
                    TransportProtocol::Udp
                } else {
                    TransportProtocol::Tcp
                },
                &cfg.proxies,
                &cfg.proxy_groups,
                &cfg.proxy_chains,
            );
            match res.resolved_node_id {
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
    }
}

/// Visual state for one upstream picker row button.
pub(crate) struct RowDisplay<'a> {
    pub tag: &'a str,
    pub tone: TagTone,
    pub status: String,
    pub selected: bool,
    pub disabled: bool,
}

/// Renders one upstream row button matching the rules editor's node picker.
pub(crate) fn row_button(id: String, row: &UpstreamRow, view: RowDisplay<'_>, cx: &App) -> Button {
    let a11y = format!(
        "{} · {} · {} · {}",
        row.name, row.protocol, view.tag, view.status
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
        .child(tag_pill(view.tag, view.tone, cx))
        .child(hint(view.status, cx));
    let mut button = Button::new(id)
        .w_full()
        .h(crate::ui::tokens::TABLE_ROW_H)
        .toggled(view.selected)
        .accessibility_label(a11y)
        .child(inner);
    if view.selected {
        let primary = cx.theme().primary;
        button = button.bg(primary.opacity(0.16)).border_color(primary);
    }
    if view.disabled {
        button = button.disabled(true);
    }
    button
}

/// Compact virtualized single-select upstream picker for Proxy Ports and Port Forwarding.
pub(crate) fn single_picker(
    id_prefix: &'static str,
    cfg: &AppConfig,
    selected_id: Option<&str>,
    udp_only: bool,
    scroll: &UniformListScrollHandle,
    on_pick: impl Fn(&mut ProxyFilterApp, String) + 'static,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let rows = Rc::new(collect_rows(cfg, true));
    let total = rows.len();
    if total == 0 {
        return v_flex().child(hint(tr::no_upstreams(), cx));
    }
    let selected = selected_id.map(str::to_owned);
    let on_pick = Rc::new(on_pick);
    let list = uniform_list(
        format!("{id_prefix}-list"),
        total,
        cx.processor(
            move |this: &mut ProxyFilterApp, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|i| rows.get(i))
                    .map(|row| {
                        let picked_now = selected.as_deref() == Some(row.id.as_str());
                        let tag = row.fit.capability_tag(udp_only, false);
                        let tone = if udp_only && !row.fit.pickable_udp() {
                            TagTone::Warning
                        } else if row.kind != TargetKind::Node {
                            TagTone::Accent
                        } else {
                            TagTone::Neutral
                        };
                        let status = row_status(this, row, udp_only);
                        let disabled = udp_only && !row.fit.pickable_udp();
                        let mut btn = row_button(
                            format!("{id_prefix}-{}", row.id),
                            row,
                            RowDisplay {
                                tag,
                                tone,
                                status,
                                selected: picked_now,
                                disabled,
                            },
                            cx,
                        );
                        if !disabled {
                            let row_id = row.id.clone();
                            let cb = Rc::clone(&on_pick);
                            btn = btn.on_click(cx.listener(move |this, _, _, cx| {
                                cb(this, row_id.clone());
                                cx.notify();
                            }));
                        }
                        div().h(PICK_ROW_H).py(px(2.)).child(btn).into_any_element()
                    })
                    .collect::<Vec<_>>()
            },
        ),
    )
    .track_scroll(scroll)
    .size_full();
    div()
        .relative()
        .w_full()
        .h(pick_list_height(total))
        .child(list)
        .vertical_scrollbar(scroll)
}
