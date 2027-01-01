//! Read-only live detail cards inside the right-hand rule sidebar:
//! - Bound NIC card (friendly name, online/offline, IPv4/IPv6, refresh, inline
//!   `nic_missing_policy` segmented control).
//! - Proxy target card (node/group/chain summary, cached TCP/UDP probe status,
//!   cached exit IP + flag/region, 1-click probe, and jump-to-node-page button).
use super::super::rows::RuleRow;
use crate::i18n::{nodes as n_tr, rules as tr};
use crate::ui::components::hint;
use crate::ui::tokens::{BODY, CAPTION, ROW_RADIUS};
use crate::ui::views::ip_places;
use crate::ui::views::proxies::describe_udp_probe;
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::pill::{tag_pill, TagTone};
use crate::ui::widgets::segmented::segmented;
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    tooltip::Tooltip,
    v_flex, Disableable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{
    nic_members, preview_group_resolution_with_chains, NicMissingPolicy, TransportProtocol,
};
use std::net::IpAddr;

/// Render the bound NIC detail card when the rule binds a physical adapter.
pub(super) fn nic_card(
    app: &ProxyFilterApp,
    row: &RuleRow,
    locked: bool,
    cx: &Context<ProxyFilterApp>,
) -> Option<Div> {
    let nic_raw = row.action.nic_id.as_deref()?;
    let theme = cx.theme();
    let member = nic_members(nic_raw).into_iter().next();
    let info = member.and_then(|id| app.adapters().iter().find(|n| n.id == id));

    let display_name = info
        .map(|n| {
            if n.friendly_name.is_empty() {
                n.name.clone()
            } else {
                n.friendly_name.clone()
            }
        })
        .or_else(|| row.action.nic_label.clone())
        .unwrap_or_else(|| tr::select_adapter().to_owned());

    let mut card = v_flex()
        .rounded(ROW_RADIUS)
        .border_1()
        .border_color(theme.border)
        .bg(theme.background.opacity(0.45))
        .p_2p5()
        .gap_1p5()
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_size(CAPTION)
                        .text_color(theme.muted_foreground)
                        .child(tr::detail_nic_card()),
                )
                .child(
                    Button::new("detail-refresh-nic")
                        .dense()
                        .ghost()
                        .icon(AssetIcon::RefreshCw)
                        .tooltip(tr::detail_refresh_nic())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.refresh_interfaces(window, cx);
                        })),
                ),
        )
        .child(
            h_flex()
                .items_center()
                .gap_1p5()
                .flex_wrap()
                .child(
                    div()
                        .text_size(BODY)
                        .font_semibold()
                        .truncate()
                        .child(display_name),
                )
                .when_some(info, |h, n| {
                    h.child(tag_pill(
                        if n.is_up {
                            n_tr::online()
                        } else {
                            tr::nic_offline()
                        },
                        if n.is_up {
                            TagTone::Success
                        } else {
                            TagTone::Warning
                        },
                        cx,
                    ))
                }),
        );

    if let Some(n) = info {
        if !n.ipv4.is_empty() {
            card = card.child(hint(format!("IPv4 · {}", n.ipv4.join(", ")), cx));
        }
        if !n.ipv6.is_empty() {
            card = card.child(hint(format!("IPv6 · {}", n.ipv6.join(", ")), cx));
        }
    } else {
        card = card.child(hint(tr::detail_no_nic_info(), cx));
    }

    if !row.is_default {
        let rid = row.id.clone();
        card = card
            .child(
                div()
                    .text_size(CAPTION)
                    .text_color(theme.muted_foreground)
                    .child(tr::nic_missing_policy()),
            )
            .child(segmented(
                "detail-nic-missing",
                &[
                    (
                        NicMissingPolicy::FallbackDirect,
                        tr::nic_fallback_on_missing(),
                    ),
                    (NicMissingPolicy::Block, tr::nic_block_on_missing()),
                ],
                row.action.nic_missing_policy,
                move |this, policy, window, cx| {
                    if locked {
                        return;
                    }
                    let id = rid.clone();
                    this.change_config(
                        tr::updated(),
                        window,
                        cx,
                        move |cfg| {
                            if let Some(rule) = cfg.rules.iter_mut().find(|r| r.id == id) {
                                rule.nic_missing_policy = policy;
                            }
                        },
                        |_, _, _| {},
                    );
                    cx.notify();
                },
                cx,
            ));
    }

    Some(card)
}

/// Render the cached proxy node / group / chain card when `Proxy(id)` is active.
pub(super) fn proxy_card(
    app: &ProxyFilterApp,
    row: &RuleRow,
    cx: &Context<ProxyFilterApp>,
) -> Option<Div> {
    let target_id = row.action.proxy_id.as_deref()?;
    let theme = cx.theme();
    let cfg = app.core.config.read();

    let (title, subtitle, probe_target, probe_ids, tcp_badge) =
        if let Some(node) = cfg.proxies.iter().find(|n| n.id == target_id) {
            let host = proxyfilter_core::bare_ip_host(&node.host);
            let endpoint = if host.contains(':') {
                format!("[{host}]:{}", node.port)
            } else {
                format!("{host}:{}", node.port)
            };
            let badge = match (node.healthy, node.latency_ms) {
                (true, Some(ms)) => (n_tr::measured(ms), TagTone::Success),
                (true, None) => (n_tr::online().to_owned(), TagTone::Success),
                (false, Some(_)) => (n_tr::unavailable().to_owned(), TagTone::Danger),
                (false, None) => (n_tr::not_probed().to_owned(), TagTone::Neutral),
            };
            (
                node.name.clone(),
                format!("{} · {endpoint}", node.protocol.label()),
                Some(node.id.clone()),
                vec![node.id.clone()],
                badge,
            )
        } else if let Some(group) = cfg.proxy_groups.iter().find(|g| g.id == target_id) {
            let res = preview_group_resolution_with_chains(
                &group.id,
                TransportProtocol::Tcp,
                &cfg.proxies,
                &cfg.proxy_groups,
                &cfg.proxy_chains,
            );
            let resolved = res
                .resolved_node_id
                .as_deref()
                .and_then(|id| cfg.proxies.iter().find(|n| n.id == id))
                .map(|n| n.name.clone())
                .unwrap_or_else(|| {
                    if res.fallback_direct {
                        n_tr::resolved_direct().to_owned()
                    } else {
                        n_tr::resolved_none().to_owned()
                    }
                });
            let badge = match (res.healthy, res.latency_ms) {
                (true, Some(ms)) => (n_tr::measured(ms), TagTone::Success),
                (true, None) => (n_tr::online().to_owned(), TagTone::Success),
                _ => (n_tr::not_probed().to_owned(), TagTone::Neutral),
            };
            let ids: Vec<String> = group
                .members
                .iter()
                .filter(|id| cfg.proxies.iter().any(|n| &n.id == *id))
                .cloned()
                .collect();
            (
                group.name.clone(),
                format!("{} · {resolved}", n_tr::member_count(group.members.len())),
                res.resolved_node_id.clone(),
                ids,
                badge,
            )
        } else {
            let chain = cfg.proxy_chains.iter().find(|c| c.id == target_id)?;
            let badge = match (chain.healthy, chain.latency_ms) {
                (true, Some(ms)) => (n_tr::measured(ms), TagTone::Success),
                (true, None) => (n_tr::online().to_owned(), TagTone::Success),
                (false, Some(_)) => (n_tr::unavailable().to_owned(), TagTone::Danger),
                (false, None) => (n_tr::not_probed().to_owned(), TagTone::Neutral),
            };
            let hops = chain.hops.len();
            (
                chain.name.clone(),
                crate::i18n::chains::type_label(hops),
                None,
                vec![chain.id.clone()],
                badge,
            )
        };
    drop(cfg);

    let udp_state = probe_target
        .as_deref()
        .and_then(|id| app.core.udp_probe_state(id));
    let exit_info = probe_target.as_deref().map(|id| app.core.node_ips(id));
    let exit_ip = exit_info.and_then(|info| info.v4.map(IpAddr::V4).or(info.v6.map(IpAddr::V6)));
    let exit_place = exit_ip.and_then(|ip| app.core.known_place(ip));

    let visit_id = target_id.to_owned();
    let probe_ids_btn = probe_ids.clone();
    let can_probe = !probe_ids_btn.is_empty();

    let mut card = v_flex()
        .rounded(ROW_RADIUS)
        .border_1()
        .border_color(theme.border)
        .bg(theme.background.opacity(0.45))
        .p_2p5()
        .gap_1p5()
        .child(
            div()
                .text_size(CAPTION)
                .text_color(theme.muted_foreground)
                .child(tr::detail_target_card()),
        )
        .child(
            v_flex()
                .gap_0p5()
                .child(
                    div()
                        .text_size(BODY)
                        .font_semibold()
                        .truncate()
                        .child(title),
                )
                .child(hint(subtitle, cx).truncate()),
        )
        .child(
            h_flex()
                .items_center()
                .gap_1p5()
                .flex_wrap()
                .child(tag_pill(tcp_badge.0, tcp_badge.1, cx))
                .when_some(udp_state, |h, state| {
                    let (label, tip, tone) = describe_udp_probe(state);
                    let pill = tag_pill(label, tone, cx);
                    h.child(match tip {
                        Some(tip) => div()
                            .id("detail-udp-tip")
                            .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
                            .child(pill)
                            .into_any_element(),
                        None => div().child(pill).into_any_element(),
                    })
                }),
        );

    if let Some(ip) = exit_ip {
        let mut ip_row = h_flex().items_center().gap_1p5().flex_wrap();
        ip_row = ip_row.child(hint(ip.to_string(), cx));
        if let Some(place) = exit_place {
            ip_row = ip_row.child(ip_places::line(&place, cx));
        }
        card = card.child(ip_row);
    }

    card = card.child(
        h_flex()
            .items_center()
            .gap_1p5()
            .flex_wrap()
            .child(
                Button::new("detail-probe-node")
                    .dense()
                    .icon(AssetIcon::Activity)
                    .text_label(tr::detail_probe_node())
                    .disabled(!can_probe)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let _ = this.core.probe_all_nodes(&probe_ids_btn);
                        let _ = this.core.probe_nodes_udp(&probe_ids_btn);
                        cx.notify();
                    })),
            )
            .child(
                Button::new("detail-visit-node")
                    .dense()
                    .icon(AssetIcon::ExternalLink)
                    .text_label(tr::detail_open_node())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.visit_upstream(Some(visit_id.clone()), window, cx);
                    })),
            ),
    );

    Some(card)
}
