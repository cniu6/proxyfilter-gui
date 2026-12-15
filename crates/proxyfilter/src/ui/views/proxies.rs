//! Upstream proxy nodes and logical proxy groups treated seamlessly as selectable targets.
mod editor;
pub(in crate::ui) mod group_editor;

use crate::format::format_bytes;
use crate::i18n::{common, nodes as tr};
use crate::ui::{
    components::{card, hint, section_header, subcard_hover},
    controls::{deletion, pager, PAGE_SIZE},
    fields::choice,
    node_draft::{GroupDraft, NodeDraft},
    palette, Confirm, ProxyFilterApp, ProxyKindFilter,
};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, Icon, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{
    preview_group_resolution, ProxyGroup, ProxyGroupStrategy, ProxyNode, ProxyProtocol,
    TransportProtocol,
};
use std::collections::HashMap;

pub(crate) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    if let Some(draft) = &app.node {
        return editor::render(app, draft, cx);
    }
    if let Some(draft) = &app.group {
        return group_editor::render(app, draft, cx);
    }

    let (all_nodes, all_groups, nic_labels) = {
        let cfg = app.core.config.read();
        let nic_map: HashMap<String, String> = app
            .interfaces
            .as_deref()
            .map(|list| {
                list.iter()
                    .map(|n| {
                        let label = if n.friendly_name.is_empty() {
                            n.name.clone()
                        } else {
                            n.friendly_name.clone()
                        };
                        (n.id.clone(), label)
                    })
                    .collect()
            })
            .unwrap_or_default();
        (cfg.proxies.clone(), cfg.proxy_groups.clone(), nic_map)
    };
    let node_map: HashMap<&str, &ProxyNode> =
        all_nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let group_map: HashMap<&str, &ProxyGroup> =
        all_groups.iter().map(|g| (g.id.as_str(), g)).collect();

    let total_nodes = all_nodes.len();
    let healthy_nodes = all_nodes.iter().filter(|n| n.healthy).count();
    let total_groups = all_groups.len();
    let total_tx: u64 = all_nodes.iter().map(|n| n.tx_bytes).sum();
    let total_rx: u64 = all_nodes.iter().map(|n| n.rx_bytes).sum();

    let header_actions = h_flex()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(
            Button::new("probe-all-nodes")
                .small()
                .outline()
                .icon(AssetIcon::Activity)
                .label(tr::probe_all())
                .on_click(cx.listener(|this, _, _, cx| {
                    match this.core.probe_all_nodes(&[]) {
                        Ok(n) => this.message(tr::probe_all_started(n)),
                        Err(err) => this.problem(&err),
                    }
                    cx.notify();
                })),
        )
        .child(
            Button::new("new-proxy-group")
                .small()
                .outline()
                .icon(AssetIcon::Layers)
                .label(tr::add_group())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.interfaces = None;
                    this.group = Some(GroupDraft::new(None, window, cx));
                    this.confirm = None;
                    cx.notify();
                })),
        )
        .child(
            Button::new("new-node")
                .primary()
                .small()
                .icon(IconName::Plus)
                .label(tr::add_node())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.interfaces = None;
                    this.node = Some(NodeDraft::new(None, window, cx));
                    this.confirm = None;
                    cx.notify();
                })),
        );

    let filter_bar = h_flex()
        .items_center()
        .justify_between()
        .gap_2()
        .flex_wrap()
        .child(crate::ui::widgets::segmented::segmented(
            "proxy-kind-filter",
            &[
                (ProxyKindFilter::All, tr::filter_all()),
                (ProxyKindFilter::Groups, tr::filter_groups()),
                (ProxyKindFilter::Nodes, tr::filter_nodes()),
            ],
            app.proxy_filter,
            |this, f, _, _| {
                this.proxy_filter = f;
                this.node_page = 0;
                this.confirm = None;
            },
            cx,
        ))
        .child(hint(
            tr::summary_strip(
                total_nodes,
                healthy_nodes,
                total_groups,
                format_bytes(total_tx),
                format_bytes(total_rx),
            ),
            cx,
        ));

    let show_groups = matches!(
        app.proxy_filter,
        ProxyKindFilter::All | ProxyKindFilter::Groups
    );
    let show_nodes = matches!(
        app.proxy_filter,
        ProxyKindFilter::All | ProxyKindFilter::Nodes
    );
    let paged_nodes: Vec<ProxyNode> = if show_nodes {
        all_nodes
            .iter()
            .skip(app.node_page * PAGE_SIZE)
            .take(PAGE_SIZE)
            .cloned()
            .collect()
    } else {
        Vec::new()
    };

    let empty = (if show_groups { total_groups } else { 0 })
        + (if show_nodes { total_nodes } else { 0 })
        == 0;

    let mut page = v_flex().gap_2().child(
        card(cx)
            .child(section_header(
                tr::upstreams(),
                tr::upstream_hint(),
                Some(header_actions.into_any_element()),
                cx,
            ))
            .child(filter_bar)
            .when(empty, |p| {
                p.child(hint(
                    if total_nodes == 0 && total_groups == 0 {
                        tr::no_nodes()
                    } else {
                        tr::no_groups_or_nodes()
                    },
                    cx,
                ))
            })
            .when(show_nodes && total_nodes > PAGE_SIZE, |p| {
                p.child(pager(
                    "nodes",
                    total_nodes,
                    app.node_page,
                    |app, i| app.node_page = i,
                    cx,
                ))
            }),
    );

    if show_groups {
        for (i, grp) in all_groups.iter().enumerate() {
            page = page.child(group_card(
                app,
                i,
                grp,
                &all_nodes,
                &all_groups,
                &node_map,
                &group_map,
                &nic_labels,
                cx,
            ));
        }
    }

    if show_nodes {
        for (i, node) in paged_nodes.iter().enumerate() {
            let member_groups: Vec<String> = all_groups
                .iter()
                .filter(|g| g.members.contains(&node.id))
                .map(|g| g.name.clone())
                .collect();
            page = page.child(node_row(app, i, node, &member_groups, &nic_labels, cx));
        }
    }

    page
}

#[allow(clippy::too_many_arguments)]
fn group_card(
    app: &ProxyFilterApp,
    index: usize,
    grp: &ProxyGroup,
    all_nodes: &[ProxyNode],
    all_groups: &[ProxyGroup],
    node_map: &HashMap<&str, &ProxyNode>,
    group_map: &HashMap<&str, &ProxyGroup>,
    nic_labels: &HashMap<String, String>,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let theme = cx.theme();
    let resolution =
        preview_group_resolution(&grp.id, TransportProtocol::Tcp, all_nodes, all_groups);
    let active_text = if let Some(rid) = &resolution.resolved_node_id {
        let name = node_map
            .get(rid.as_str())
            .map(|n| n.name.as_str())
            .unwrap_or(rid.as_str());
        if let Some(ms) = resolution.latency_ms {
            format!("{} ({})", tr::active_member(name), tr::latency_ms(ms))
        } else {
            tr::active_member(name)
        }
    } else if resolution.fallback_direct {
        tr::resolved_direct().to_owned()
    } else {
        tr::resolved_none().to_owned()
    };
    let active_color = if resolution.resolved_node_id.is_some() {
        if resolution.healthy {
            palette::metric_colors(cx).down
        } else {
            theme.link
        }
    } else if resolution.fallback_direct {
        theme.warning
    } else {
        theme.danger
    };
    let strat_color = theme.primary;
    let member_ids_for_probe: Vec<String> = grp
        .members
        .iter()
        .filter(|id| node_map.contains_key(id.as_str()))
        .cloned()
        .collect();
    let manual_mode = grp.strategy == ProxyGroupStrategy::Manual;
    let grp_clone = grp.clone();
    let delete = deletion(
        app,
        Confirm::DeleteGroup(grp.id.clone()),
        10_000 + index,
        cx,
    );

    let member_items: Vec<(String, String)> = grp
        .members
        .iter()
        .take(10)
        .map(|mid| {
            let m_label = if let Some(node) = node_map.get(mid.as_str()) {
                match (node.healthy, node.latency_ms) {
                    (true, Some(ms)) => format!("{} · {}ms", node.name, ms),
                    _ => node.name.clone(),
                }
            } else if let Some(sub) = group_map.get(mid.as_str()) {
                sub.name.clone()
            } else {
                mid.clone()
            };
            (mid.clone(), m_label)
        })
        .collect();

    let chips = if manual_mode && !member_items.is_empty() {
        let selected_member = grp
            .selected_member
            .clone()
            .or_else(|| resolution.resolved_node_id.clone())
            .unwrap_or_default();
        let gid = grp.id.clone();
        crate::ui::widgets::segmented::segmented_wrap(
            format!("grp-members-{}", grp.id),
            &member_items,
            selected_member,
            move |this, target_mid, window, cx| {
                this.select_group_member(gid.clone(), target_mid, window, cx);
            },
            cx,
        )
    } else {
        let mut row = h_flex().gap_1p5().flex_wrap().items_center();
        for (m_idx, (mid, m_label)) in member_items.into_iter().enumerate() {
            let is_active = resolution.resolved_node_id.as_deref() == Some(mid.as_str());
            row = row.child(choice(
                ("grp-chip", index * 100 + m_idx),
                m_label,
                is_active,
                cx,
            ));
        }
        row
    };

    let nic_note = grp
        .bind_nic_id
        .as_ref()
        .and_then(|id| nic_labels.get(id).cloned());

    subcard_hover(cx)
        .flex_col()
        .items_stretch()
        .gap_2()
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .gap_2()
                .flex_wrap()
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .flex_wrap()
                        .min_w_0()
                        .child(
                            Icon::new(AssetIcon::Layers)
                                .with_size(px(15.))
                                .text_color(theme.primary),
                        )
                        .child(div().text_sm().font_semibold().child(grp.name.clone()))
                        .child(tag_badge(
                            group_editor::strategy_label(grp.strategy),
                            strat_color,
                            theme.is_dark(),
                        ))
                        .child(tag_badge(active_text, active_color, theme.is_dark()))
                        .when(grp.strategy == ProxyGroupStrategy::AutoFastest, |r| {
                            r.child(tag_badge(
                                format!(
                                    "±{} · ≤{}",
                                    tr::latency_ms(grp.tolerance_ms),
                                    tr::latency_ms(grp.max_latency_ms)
                                ),
                                theme.muted_foreground,
                                theme.is_dark(),
                            ))
                        })
                        .when(grp.strategy == ProxyGroupStrategy::Failover, |r| {
                            r.child(tag_badge(
                                format!("≤{}", tr::latency_ms(grp.max_latency_ms)),
                                theme.muted_foreground,
                                theme.is_dark(),
                            ))
                        })
                        .child(hint(tr::member_count(grp.members.len()), cx))
                        .when_some(nic_note, |r, name| {
                            r.child(tag_badge(name, theme.muted_foreground, theme.is_dark()))
                        }),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap_1()
                        .child(
                            Button::new(("probe-grp", index))
                                .small()
                                .outline()
                                .icon(AssetIcon::Activity)
                                .label(tr::probe_group())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    match this.core.probe_all_nodes(&member_ids_for_probe) {
                                        Ok(n) => this.message(tr::probe_all_started(n)),
                                        Err(err) => this.problem(&err),
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new(("edit-grp", index))
                                .small()
                                .outline()
                                .icon(AssetIcon::SquarePen)
                                .label(common::edit())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.interfaces = None;
                                    this.group =
                                        Some(GroupDraft::new(Some(grp_clone.clone()), window, cx));
                                    this.confirm = None;
                                    cx.notify();
                                })),
                        )
                        .child(delete),
                ),
        )
        .child(chips)
        .when(!grp.notes.is_empty(), |card| {
            card.child(hint(grp.notes.clone(), cx))
        })
}

fn tag_badge(text: impl Into<SharedString>, color: Hsla, dark: bool) -> Div {
    h_flex()
        .px_1p5()
        .py_0p5()
        .rounded(px(4.))
        .bg(palette::status_tint(color, dark))
        .text_color(color)
        .text_size(px(11.))
        .font_medium()
        .child(text.into())
}

fn node_row(
    app: &ProxyFilterApp,
    index: usize,
    node: &ProxyNode,
    member_groups: &[String],
    nic_labels: &HashMap<String, String>,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let id = node.id.clone();
    let delete = deletion(app, Confirm::DeleteNode(id.clone()), index, cx);
    let address = if node.host.contains(':') {
        format!("[{}]:{}", node.host, node.port)
    } else {
        format!("{}:{}", node.host, node.port)
    };
    let protocol = match node.protocol {
        ProxyProtocol::Socks5 if node.supports_udp => tr::socks_udp(),
        ProxyProtocol::Socks5 => tr::socks_tcp(),
        ProxyProtocol::Http => tr::http_tcp(),
        _ => tr::unsupported(),
    };
    let probe = app
        .core
        .probe_status(&id)
        .unwrap_or_else(|| tr::not_probed().to_owned());
    let theme = cx.theme();
    let proto_color = match node.protocol {
        ProxyProtocol::Socks5 => palette::metric_colors(cx).down,
        ProxyProtocol::Http => palette::metric_colors(cx).up,
        _ => theme.muted_foreground,
    };
    let health_color = if node.healthy {
        palette::metric_colors(cx).down
    } else if node.latency_ms.is_some() {
        theme.danger
    } else {
        theme.muted_foreground
    };
    let nic_label = node
        .bind_nic_id
        .as_ref()
        .and_then(|nic_id| nic_labels.get(nic_id).cloned());
    let node_clone = node.clone();

    subcard_hover(cx)
        .when(app.compact, |row| row.flex_col().items_start())
        .child(
            v_flex()
                .when(app.compact, |info| info.w_full())
                .when(!app.compact, |info| info.flex_1())
                .min_w_0()
                .gap_1()
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .flex_wrap()
                        .child(div().text_sm().font_medium().child(node.name.clone()))
                        .child(tag_badge(protocol, proto_color, theme.is_dark()))
                        .child(tag_badge(probe, health_color, theme.is_dark()))
                        .when_some(nic_label, |row, label| {
                            row.child(tag_badge(label, theme.link, theme.is_dark()))
                        }),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap_3()
                        .flex_wrap()
                        .child(hint(address, cx))
                        .child(hint(
                            tr::traffic_line(
                                format_bytes(node.tx_bytes),
                                format_bytes(node.rx_bytes),
                            ),
                            cx,
                        ))
                        .when(!member_groups.is_empty(), |row| {
                            row.child(hint(tr::used_in_groups(member_groups.join(", ")), cx))
                        }),
                ),
        )
        .child(
            h_flex()
                .gap_1()
                .flex_wrap()
                .items_center()
                .child(
                    Button::new(("probe", index))
                        .small()
                        .outline()
                        .icon(AssetIcon::Activity)
                        .label(tr::probe())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.report(this.core.probe_node(&id), tr::probe_requested());
                            cx.notify();
                        })),
                )
                .child(
                    Button::new(("edit-node", index))
                        .small()
                        .outline()
                        .icon(AssetIcon::SquarePen)
                        .label(common::edit())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.interfaces = None;
                            this.node = Some(NodeDraft::new(Some(node_clone.clone()), window, cx));
                            this.confirm = None;
                            cx.notify();
                        })),
                )
                .child(delete),
        )
}
