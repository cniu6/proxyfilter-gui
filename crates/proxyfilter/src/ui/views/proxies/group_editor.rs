//! Editor for a logical `ProxyGroup`: strategy, member order, latency bounds and NIC.
use crate::i18n::{common, nodes as tr};
use crate::ui::tokens::{BODY, CAPTION};
use crate::ui::widgets::control::ControlExt;
use crate::ui::{
    components::{card, hint, section_header, setting_switch_row},
    controls::interface_toggle,
    fields::choice,
    node_draft::GroupDraft,
    ProxyFilterApp,
};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    h_flex,
    theme::ActiveTheme,
    v_flex, Disableable, IconName, StyledExt,
};
use gpui_kit::*;
use proxyfilter_core::ProxyGroupStrategy;
use std::collections::HashMap;

pub(super) fn strategy_label(strategy: ProxyGroupStrategy) -> &'static str {
    match strategy {
        ProxyGroupStrategy::Manual => tr::strat_manual(),
        ProxyGroupStrategy::AutoFastest => tr::strat_auto(),
        ProxyGroupStrategy::Failover => tr::strat_failover(),
        ProxyGroupStrategy::LoadBalance => tr::strat_lb(),
    }
}

pub(super) fn render(
    app: &ProxyFilterApp,
    draft: &GroupDraft,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let strategies = [
        ProxyGroupStrategy::Manual,
        ProxyGroupStrategy::AutoFastest,
        ProxyGroupStrategy::Failover,
        ProxyGroupStrategy::LoadBalance,
    ];
    let editing_id = draft.original.as_ref().map(|g| g.id.clone());
    let (nodes, groups, chains) = {
        let cfg = app.core.config.read();
        (
            cfg.proxies.clone(),
            cfg.proxy_groups.clone(),
            cfg.proxy_chains.clone(),
        )
    };
    let name_map: HashMap<&str, (&str, Option<u32>, bool, bool)> = nodes
        .iter()
        .map(|n| {
            (
                n.id.as_str(),
                (n.name.as_str(), n.latency_ms, n.healthy, false),
            )
        })
        .chain(
            groups
                .iter()
                .map(|g| (g.id.as_str(), (g.name.as_str(), None, true, true))),
        )
        .chain(chains.iter().map(|c| {
            (
                c.id.as_str(),
                (c.name.as_str(), c.latency_ms, c.healthy, false),
            )
        }))
        .collect();

    let mut selected_list = v_flex().gap_1p5();
    if draft.members.is_empty() {
        selected_list = selected_list.child(hint(tr::selected_members_empty(), cx));
    } else {
        let total = draft.members.len();
        for (idx, mid) in draft.members.iter().enumerate() {
            let label = name_map
                .get(mid.as_str())
                .map(|(n, ms, healthy, _)| {
                    if let Some(v) = ms {
                        if *healthy {
                            format!("{n} · {v} ms")
                        } else {
                            n.to_string()
                        }
                    } else {
                        n.to_string()
                    }
                })
                .unwrap_or_else(|| mid.clone());
            let is_default = draft.selected_member.as_deref() == Some(mid.as_str());
            let m_up = mid.clone();
            let m_down = mid.clone();
            let m_act = mid.clone();
            let m_del = mid.clone();
            selected_list = selected_list.child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_2p5()
                    .py_1p5()
                    .rounded(px(6.))
                    .bg(cx.theme().background)
                    .border_1()
                    .border_color(if is_default {
                        cx.theme().primary
                    } else {
                        cx.theme().border
                    })
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(CAPTION)
                                    .font_medium()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("#{}", idx + 1)),
                            )
                            .child(div().text_size(BODY).truncate().child(label)),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .child(
                                choice(("grp-def", idx), tr::set_active(), is_default, cx)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(g) = &mut this.group {
                                            g.selected_member = Some(m_act.clone());
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(("grp-up", idx))
                                    .dense()
                                    .ghost()
                                    .icon(IconName::ArrowUp)
                                    .disabled(idx == 0)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(g) = &mut this.group {
                                            if let Some(p) =
                                                g.members.iter().position(|x| x == &m_up)
                                            {
                                                if p > 0 {
                                                    g.members.swap(p, p - 1);
                                                }
                                            }
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(("grp-dn", idx))
                                    .dense()
                                    .ghost()
                                    .icon(IconName::ArrowDown)
                                    .disabled(idx + 1 >= total)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(g) = &mut this.group {
                                            if let Some(p) =
                                                g.members.iter().position(|x| x == &m_down)
                                            {
                                                if p + 1 < g.members.len() {
                                                    g.members.swap(p, p + 1);
                                                }
                                            }
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(("grp-rm", idx))
                                    .dense()
                                    .ghost()
                                    .icon(IconName::Close)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(g) = &mut this.group {
                                            g.members.retain(|x| x != &m_del);
                                            if g.selected_member.as_deref() == Some(m_del.as_str())
                                            {
                                                g.selected_member = g.members.first().cloned();
                                            }
                                        }
                                        cx.notify();
                                    })),
                            ),
                    ),
            );
        }
    }

    let mut available_grid = h_flex().gap_2().flex_wrap();
    for (i, n) in nodes.iter().enumerate() {
        let nid = n.id.clone();
        let checked = draft.members.contains(&nid);
        let suffix = if n.healthy {
            n.latency_ms
                .map(|v| format!(" · {v} ms"))
                .unwrap_or_default()
        } else {
            String::new()
        };
        available_grid = available_grid.child(
            Checkbox::new(("grp-pick-node", i))
                .checked(checked)
                .label(format!("{}{}", n.name, suffix))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(g) = &mut this.group {
                        if let Some(pos) = g.members.iter().position(|x| x == &nid) {
                            g.members.remove(pos);
                            if g.selected_member.as_deref() == Some(nid.as_str()) {
                                g.selected_member = g.members.first().cloned();
                            }
                        } else {
                            g.members.push(nid.clone());
                            if g.selected_member.is_none() {
                                g.selected_member = Some(nid.clone());
                            }
                        }
                    }
                    cx.notify();
                })),
        );
    }
    for (i, g) in groups.iter().enumerate() {
        if editing_id.as_deref() == Some(g.id.as_str()) {
            continue;
        }
        let gid = g.id.clone();
        let checked = draft.members.contains(&gid);
        available_grid = available_grid.child(
            Checkbox::new(("grp-pick-sub", i))
                .checked(checked)
                .label(format!("{} ({})", g.name, strategy_label(g.strategy)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(grp) = &mut this.group {
                        if let Some(pos) = grp.members.iter().position(|x| x == &gid) {
                            grp.members.remove(pos);
                        } else {
                            grp.members.push(gid.clone());
                        }
                    }
                    cx.notify();
                })),
        );
    }

    for (i, chain) in chains.iter().enumerate() {
        let cid = chain.id.clone();
        let checked = draft.members.contains(&cid);
        available_grid = available_grid.child(
            Checkbox::new(("grp-pick-chain", i))
                .checked(checked)
                .label(crate::i18n::chains::badge(&chain.name))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(grp) = &mut this.group {
                        if let Some(pos) = grp.members.iter().position(|x| x == &cid) {
                            grp.members.remove(pos);
                        } else {
                            grp.members.push(cid.clone());
                        }
                    }
                    cx.notify();
                })),
        );
    }

    let close_btn = Button::new("close-group-editor")
        .dense()
        .ghost()
        .icon(IconName::Close)
        .accessibility_label(common::close())
        .tooltip(common::close())
        .on_click(cx.listener(|this, _, _, cx| {
            this.request_close_group_editor(cx);
        }));
    card(cx)
        .child(section_header(
            tr::group_editor(),
            tr::group_hint(),
            Some(close_btn.into_any_element()),
            cx,
        ))
        .child(
            h_flex()
                .gap_3()
                .child(draft.name.render(tr::group_name(), cx))
                .child(draft.notes.render(tr::group_notes(), cx)),
        )
        .child(
            v_flex().gap_1().child(hint(tr::strategy(), cx)).child(
                crate::ui::widgets::segmented::segmented_wrap(
                    "grp-strategy",
                    &strategies
                        .into_iter()
                        .map(|strat| (strat, strategy_label(strat)))
                        .collect::<Vec<_>>(),
                    draft.strategy,
                    |this, strat, _, _| {
                        if let Some(g) = &mut this.group {
                            g.strategy = strat;
                        }
                    },
                    cx,
                ),
            ),
        )
        .child(
            v_flex()
                .gap_2()
                .p_2p5()
                .rounded(px(8.))
                .bg(cx.theme().secondary)
                .border_1()
                .border_color(cx.theme().border)
                .child(hint(tr::members(), cx).font_medium())
                .child(selected_list)
                .child(hint(tr::available_members(), cx))
                .child(available_grid),
        )
        .child(
            h_flex()
                .gap_3()
                .child(draft.max_latency.render(tr::max_latency(), cx))
                .child(draft.tolerance.render(tr::tolerance_ms(), cx)),
        )
        .child(setting_switch_row(
            "grp-fallback-direct",
            tr::fallback_direct(),
            tr::fallback_hint(),
            draft.fallback_direct,
            cx.listener(|this, value, _, cx| {
                if let Some(g) = &mut this.group {
                    g.fallback_direct = *value;
                }
                cx.notify();
            }),
            cx,
        ))
        .child(
            h_flex()
                .gap_2()
                .flex_wrap()
                .child(
                    choice(
                        "grp-default-nic",
                        tr::system_route(),
                        draft.interface.is_none(),
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(g) = &mut this.group {
                            g.interface = None;
                        }
                        cx.notify();
                    })),
                )
                .child(interface_toggle(app, cx))
                .children(
                    app.adapters()
                        .iter()
                        .filter(|nic| nic.is_up)
                        .enumerate()
                        .map(|(i, nic)| {
                            let id = nic.id.clone();
                            choice(
                                ("grp-nic", i),
                                nic.friendly_name.clone(),
                                draft.interface.as_ref() == Some(&id),
                                cx,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if let Some(g) = &mut this.group {
                                        g.interface = Some(id.clone());
                                    }
                                    cx.notify();
                                },
                            ))
                        }),
                ),
        )
        .child(div().border_t_1().border_color(cx.theme().border))
        .child(
            h_flex()
                .items_center()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("cancel-group")
                        .text_label(common::cancel())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.request_close_group_editor(cx);
                        })),
                )
                .child(
                    Button::new("save-group")
                        .primary()
                        .icon(AssetIcon::Check)
                        .text_label(tr::save_group())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.save_group(window, cx);
                            cx.notify();
                        })),
                ),
        )
}
