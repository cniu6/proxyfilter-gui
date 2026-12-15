//! Upstream proxy nodes and logical proxy groups treated seamlessly as selectable targets.
mod editor;
pub(in crate::ui) mod group_editor;

use crate::format::format_bytes;
use crate::i18n::{common, connections as conn_tr, nodes as tr};
use crate::ui::{
    components::{card, hint, section_header},
    controls::{deletion, pager, PAGE_SIZE},
    fields::choice,
    node_draft::{GroupDraft, NodeDraft},
    palette,
    tokens::{CAPTION, SECTION_TITLE, TABLE_TEXT},
    widgets::{data_table, pill::semantic_badge},
    Confirm, ProxyFilterApp, ProxyKindFilter,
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

const COL_PROTO: Pixels = px(162.);
const COL_STATUS: Pixels = px(106.);
const COL_TRAFFIC: Pixels = px(114.);
const COL_ACTIONS: Pixels = px(178.);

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

    let mut page = v_flex().gap_2p5().child(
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
            }),
    );

    if show_groups && !all_groups.is_empty() {
        let mut group_table = data_table::table_card(cx).child(
            data_table::table_header(cx)
                .child(div().flex_1().min_w_0().child(tr::filter_groups()))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(CAPTION)
                        .font_normal()
                        .child(all_groups.len().to_string()),
                ),
        );
        for (i, grp) in all_groups.iter().enumerate() {
            group_table = group_table.child(group_row(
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
        page = page.child(group_table);
    }

    if show_nodes && !paged_nodes.is_empty() {
        let node_header = data_table::table_header(cx)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .truncate()
                    .child(tr::filter_nodes()),
            )
            .child(
                div()
                    .w(COL_PROTO)
                    .flex_shrink_0()
                    .overflow_hidden()
                    .truncate()
                    .child(common::protocol()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .truncate()
                    .child(conn_tr::target()),
            )
            .child(
                div()
                    .w(COL_STATUS)
                    .flex_shrink_0()
                    .overflow_hidden()
                    .truncate()
                    .child(conn_tr::result()),
            )
            .child(
                div()
                    .w(COL_TRAFFIC)
                    .flex_shrink_0()
                    .text_right()
                    .overflow_hidden()
                    .truncate()
                    .child(conn_tr::traffic()),
            )
            .child(div().w(COL_ACTIONS).flex_shrink_0());
        let mut node_table = data_table::table_card(cx).child(node_header);
        for (i, node) in paged_nodes.iter().enumerate() {
            let member_groups: Vec<String> = all_groups
                .iter()
                .filter(|g| g.members.contains(&node.id))
                .map(|g| g.name.clone())
                .collect();
            node_table = node_table.child(node_row(app, i, node, &member_groups, &nic_labels, cx));
        }
        if total_nodes > PAGE_SIZE {
            node_table = node_table.child(data_table::table_footer(cx).child(pager(
                "nodes",
                total_nodes,
                app.node_page,
                |app, i| app.node_page = i,
                cx,
            )));
        }
        page = page.child(node_table);
    }

    page
}

#[allow(clippy::too_many_arguments)]
fn group_row(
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

    let hover_bg = theme.secondary_hover;
    let border = theme.border;
    let rail_accent = active_color;
    h_flex()
        .w_full()
        .min_w_0()
        .items_stretch()
        .gap_2()
        .px_3()
        .py_2()
        .when(index > 0, |r| r.border_t_1().border_color(border))
        .when(index % 2 == 1, |r| r.bg(data_table::zebra_bg(cx)))
        .hover(move |s| s.bg(hover_bg))
        .child(data_table::row_rail(true, rail_accent))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1p5()
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .flex_wrap()
                                .min_w_0()
                                .child(
                                    Icon::new(AssetIcon::Layers)
                                        .with_size(px(14.))
                                        .text_color(theme.primary),
                                )
                                .child(
                                    div()
                                        .text_size(SECTION_TITLE)
                                        .font_semibold()
                                        .child(grp.name.clone()),
                                )
                                .child(semantic_badge(
                                    group_editor::strategy_label(grp.strategy),
                                    strat_color,
                                    cx,
                                ))
                                .child(semantic_badge(active_text, active_color, cx))
                                .when(grp.strategy == ProxyGroupStrategy::AutoFastest, |r| {
                                    r.child(semantic_badge(
                                        format!(
                                            "±{} · ≤{}",
                                            tr::latency_ms(grp.tolerance_ms),
                                            tr::latency_ms(grp.max_latency_ms)
                                        ),
                                        theme.muted_foreground,
                                        cx,
                                    ))
                                })
                                .when(grp.strategy == ProxyGroupStrategy::Failover, |r| {
                                    r.child(semantic_badge(
                                        format!("≤{}", tr::latency_ms(grp.max_latency_ms)),
                                        theme.muted_foreground,
                                        cx,
                                    ))
                                })
                                .child(hint(tr::member_count(grp.members.len()), cx))
                                .when_some(nic_note, |r, name| {
                                    r.child(semantic_badge(name, theme.muted_foreground, cx))
                                }),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    Button::new(("probe-grp", index))
                                        .xsmall()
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
                                        .xsmall()
                                        .outline()
                                        .icon(AssetIcon::SquarePen)
                                        .label(common::edit())
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.interfaces = None;
                                            this.group = Some(GroupDraft::new(
                                                Some(grp_clone.clone()),
                                                window,
                                                cx,
                                            ));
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
                }),
        )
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
    let theme = cx.theme().clone();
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
    let hover_bg = theme.secondary_hover;

    h_flex()
        .w_full()
        .min_w_0()
        .h(px(36.))
        .items_center()
        .gap_2()
        .px_3()
        .text_size(TABLE_TEXT)
        .when(index > 0, |r| r.border_t_1().border_color(theme.border))
        .when(index % 2 == 1, |r| r.bg(data_table::zebra_bg(cx)))
        .hover(move |s| s.bg(hover_bg))
        .child(data_table::row_rail(
            node.healthy || node.latency_ms.is_some(),
            health_color,
        ))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_1p5()
                .overflow_hidden()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_medium()
                        .text_color(theme.foreground)
                        .child(node.name.clone()),
                )
                .when_some(nic_label, |row, label| {
                    row.child(semantic_badge(label, theme.link, cx))
                })
                .when(!member_groups.is_empty(), |row| {
                    row.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(CAPTION)
                            .text_color(theme.muted_foreground)
                            .child(member_groups.join(", ")),
                    )
                }),
        )
        .child(
            h_flex()
                .w(COL_PROTO)
                .flex_shrink_0()
                .overflow_hidden()
                .items_center()
                .child(semantic_badge(protocol, proto_color, cx).max_w_full()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .truncate()
                .text_ellipsis_middle()
                .text_size(CAPTION)
                .text_color(theme.muted_foreground)
                .child(address),
        )
        .child(
            h_flex()
                .w(COL_STATUS)
                .flex_shrink_0()
                .overflow_hidden()
                .items_center()
                .child(semantic_badge(probe, health_color, cx).max_w_full()),
        )
        .child(
            div()
                .w(COL_TRAFFIC)
                .flex_shrink_0()
                .overflow_hidden()
                .text_right()
                .text_size(CAPTION)
                .text_color(theme.muted_foreground)
                .truncate()
                .child(format!(
                    "↑{} ↓{}",
                    format_bytes(node.tx_bytes),
                    format_bytes(node.rx_bytes)
                )),
        )
        .child(
            h_flex()
                .w(COL_ACTIONS)
                .flex_shrink_0()
                .justify_end()
                .gap_1()
                .items_center()
                .child(
                    Button::new(("probe", index))
                        .xsmall()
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
                        .xsmall()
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
