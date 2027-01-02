//! Editor for a logical `ProxyGroup`: strategy, member order, latency bounds and NIC.
use super::egress;
use crate::i18n::{common, nodes as tr};
use crate::ui::tokens::{BODY, CAPTION};
use crate::ui::widgets::upstream_picker::{self, collect_rows, Panel};
use crate::ui::widgets::{control::ControlExt, reorder};
use crate::ui::{
    components::{card, hint, section_header, setting_switch_row},
    fields::choice,
    node_draft::GroupDraft,
    ProxyFilterApp,
};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, IconName, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::ProxyGroupStrategy;
use std::collections::HashMap;
use std::rc::Rc;

pub(super) fn strategy_label(strategy: ProxyGroupStrategy) -> &'static str {
    match strategy {
        ProxyGroupStrategy::Manual => tr::strat_manual(),
        ProxyGroupStrategy::AutoFastest => tr::strat_auto(),
        ProxyGroupStrategy::Failover => tr::strat_failover(),
        ProxyGroupStrategy::LoadBalance => tr::strat_lb(),
        ProxyGroupStrategy::Random => tr::strat_random(),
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
        ProxyGroupStrategy::Random,
    ];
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
            let m_act = mid.clone();
            let m_del = mid.clone();
            let drag_label: SharedString = label.clone().into();
            let row = h_flex()
                .id(("grp-member", idx))
                .cursor_grab()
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
                        .child(reorder::grip(cx))
                        .child(
                            div()
                                .text_size(CAPTION)
                                .font_medium()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("#{}", idx + 1)),
                        )
                        .child(div().min_w_0().text_size(BODY).truncate().child(label)),
                )
                .child(reorder::shield(
                    h_flex()
                        .items_center()
                        .gap_1()
                        .child(
                            choice(("grp-def", idx), tr::set_active(), is_default, cx).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    if let Some(g) = &mut this.group {
                                        g.selected_member = Some(m_act.clone());
                                    }
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            Button::new(("grp-rm", idx))
                                .dense()
                                .ghost()
                                .icon(IconName::Close)
                                .tooltip(common::remove())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(g) = &mut this.group {
                                        g.members.retain(|x| x != &m_del);
                                        if g.selected_member.as_deref() == Some(m_del.as_str()) {
                                            g.selected_member = g.members.first().cloned();
                                        }
                                    }
                                    cx.notify();
                                })),
                        ),
                ));
            let row = reorder::attach(
                row,
                reorder::DragItem {
                    scope: "group-members",
                    from: idx,
                    label: drag_label,
                    width: px(320.),
                },
                cx,
                |this: &mut ProxyFilterApp, from, to, cx| {
                    if let Some(g) = &mut this.group {
                        reorder::move_item(&mut g.members, from, to);
                    }
                    cx.notify();
                },
            );
            selected_list = selected_list.child(row);
        }
    }

    let members = member_select(app, draft, cx);

    let close_btn = Button::new("close-group-editor")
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
                .flex_wrap()
                .gap_3()
                .child(draft.name.render(tr::group_name(), cx).min_w(px(160.)))
                .child(draft.notes.render(tr::group_notes(), cx).min_w(px(160.))),
        )
        .child(
            v_flex()
                .gap_1()
                .child(hint(tr::strategy(), cx))
                .child(crate::ui::widgets::segmented::segmented_wrap(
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
                ))
                .child(hint(tr::strategy_help(), cx)),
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
                .when(draft.members.len() > 1, |c| {
                    c.child(reorder::reorder_hint(common::drag_reorder(), cx))
                })
                .child(selected_list)
                .child(hint(tr::available_members(), cx))
                .child(members),
        )
        .child(
            h_flex()
                .flex_wrap()
                .gap_3()
                .child(
                    draft
                        .max_latency
                        .render(tr::max_latency(), cx)
                        .min_w(px(140.)),
                )
                .child(
                    draft
                        .tolerance
                        .render(tr::tolerance_ms(), cx)
                        .min_w(px(140.)),
                ),
        )
        .child(hint(tr::latency_help(), cx))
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
        .child(egress::field(
            app,
            "grp-nic",
            draft.interface.as_deref(),
            |this, choice| {
                if let Some(g) = &mut this.group {
                    g.interface = choice;
                }
            },
            cx,
        ))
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

/// Members are added and removed in the shared node dropdown.
fn member_select(app: &ProxyFilterApp, draft: &GroupDraft, cx: &Context<ProxyFilterApp>) -> Div {
    let trigger = Button::new("group-members-select")
        .dropdown_caret(true)
        .text_label(format!(
            "{} · {}",
            crate::i18n::nodes::picker_choose_members(),
            tr::selected_count(draft.members.len())
        ));
    let dropdown = upstream_picker::dropdown(
        app,
        "group-members",
        trigger,
        false,
        |app, _, _| {
            let editing = app
                .group
                .as_ref()
                .and_then(|g| g.original.as_ref())
                .map(|g| g.id.clone());
            let mut rows = collect_rows(&app.core.config.read());
            // A group cannot hold itself.
            rows.retain(|row| Some(&row.id) != editing.as_ref());
            let mut panel = Panel::new(
                rows,
                Rc::new(|this, row, _, _, cx| {
                    if let Some(group) = &mut this.group {
                        toggle_member(&mut group.members, &mut group.selected_member, &row.id);
                    }
                    cx.notify();
                }),
            );
            panel.multi = true;
            if let Some(group) = &app.group {
                panel.selected = group.members.clone();
            }
            panel
        },
        cx,
    );
    h_flex().child(dropdown)
}

/// Add or remove one member, keeping an active member chosen while any is left.
fn toggle_member(members: &mut Vec<String>, active: &mut Option<String>, id: &str) {
    if let Some(at) = members.iter().position(|m| m == id) {
        members.remove(at);
        if active.as_deref() == Some(id) {
            *active = members.first().cloned();
        }
    } else {
        members.push(id.to_owned());
        if active.is_none() {
            *active = Some(id.to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::toggle_member;

    #[test]
    fn the_first_member_becomes_active_and_removing_it_hands_on() {
        let (mut members, mut active) = (Vec::new(), None);
        toggle_member(&mut members, &mut active, "a");
        toggle_member(&mut members, &mut active, "b");
        assert_eq!(active.as_deref(), Some("a"));
        toggle_member(&mut members, &mut active, "a");
        assert_eq!((members.len(), active.as_deref()), (1, Some("b")));
        toggle_member(&mut members, &mut active, "b");
        assert_eq!((members.len(), active), (0, None));
    }
}
