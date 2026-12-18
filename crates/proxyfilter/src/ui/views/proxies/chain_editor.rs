//! Editor for a `ProxyChain`: name, notes and the ordered hops from entry to
//! exit. Hops are picked from nodes and groups; chains and groups that hold a
//! chain are not offered, because a chain may not nest another chain.
use crate::i18n::{chains as tr, common};
use crate::ui::tokens::{BODY, CAPTION};
use crate::ui::widgets::control::ControlExt;
use crate::ui::{
    chain_draft::ChainDraft,
    components::{card, hint, section_header},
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
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{ProxyChain, ProxyGroup, ProxyNode, ProxyProtocol, MAX_CHAIN_HOPS};
use std::collections::HashSet;

/// Why a hop would keep the chain from connecting, in words for the editor.
fn hop_warning(
    id: &str,
    nodes: &[ProxyNode],
    groups: &[ProxyGroup],
    chains: &[ProxyChain],
) -> Option<String> {
    if let Some(node) = nodes.iter().find(|n| n.id == id) {
        let usable = node.username.is_none()
            && node.password.is_none()
            && matches!(node.protocol, ProxyProtocol::Http | ProxyProtocol::Socks5);
        return (!usable).then(|| tr::hop_warning(&node.name));
    }
    let group = groups.iter().find(|g| g.id == id)?;
    holds_chain(id, groups, chains, &mut HashSet::new()).then(|| tr::group_warning(&group.name))
}

/// Whether a group reaches a chain through its members, at any depth.
fn holds_chain(
    id: &str,
    groups: &[ProxyGroup],
    chains: &[ProxyChain],
    seen: &mut HashSet<String>,
) -> bool {
    if chains.iter().any(|c| c.id == id) {
        return true;
    }
    let Some(group) = groups.iter().find(|g| g.id == id) else {
        return false;
    };
    seen.insert(id.to_owned())
        && group
            .members
            .iter()
            .any(|m| holds_chain(m, groups, chains, seen))
}

pub(super) fn render(
    app: &ProxyFilterApp,
    draft: &ChainDraft,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let (nodes, groups, chains) = {
        let cfg = app.core.config.read();
        (
            cfg.proxies.clone(),
            cfg.proxy_groups.clone(),
            cfg.proxy_chains.clone(),
        )
    };
    let label = |id: &str| {
        nodes
            .iter()
            .find(|n| n.id == id)
            .map(|n| n.name.clone())
            .or_else(|| groups.iter().find(|g| g.id == id).map(|g| g.name.clone()))
            .unwrap_or_else(|| id.to_owned())
    };

    let total = draft.hops.len();
    let mut hop_list = v_flex().gap_1p5();
    if total == 0 {
        hop_list = hop_list.child(hint(tr::hops_empty(), cx));
    }
    for (idx, hop) in draft.hops.iter().enumerate() {
        let role = if idx == 0 {
            Some(tr::entry())
        } else if idx + 1 == total {
            Some(tr::exit())
        } else {
            None
        };
        let warning = hop_warning(hop, &nodes, &groups, &chains);
        let hop_id = hop.clone();
        let row = h_flex()
            .items_center()
            .justify_between()
            .gap_2()
            .px_2p5()
            .py_1p5()
            .rounded(px(6.))
            .bg(cx.theme().background)
            .border_1()
            .border_color(if warning.is_some() {
                cx.theme().warning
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
                    .child(div().text_size(BODY).truncate().child(label(hop)))
                    .when_some(role, |c, role| {
                        c.child(
                            div()
                                .text_size(CAPTION)
                                .text_color(cx.theme().primary)
                                .child(role),
                        )
                    }),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_1()
                    .child(
                        Button::new(("chain-up", idx))
                            .dense()
                            .ghost()
                            .icon(IconName::ArrowUp)
                            .disabled(idx == 0)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(c) = &mut this.chain {
                                    c.shift(idx, true);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(("chain-dn", idx))
                            .dense()
                            .ghost()
                            .icon(IconName::ArrowDown)
                            .disabled(idx + 1 >= total)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(c) = &mut this.chain {
                                    c.shift(idx, false);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(("chain-rm", idx))
                            .dense()
                            .ghost()
                            .icon(IconName::Close)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(c) = &mut this.chain {
                                    c.toggle(&hop_id);
                                }
                                cx.notify();
                            })),
                    ),
            );
        hop_list = hop_list.child(row);
        if let Some(text) = warning {
            hop_list = hop_list.child(
                div()
                    .text_size(CAPTION)
                    .text_color(cx.theme().warning)
                    .child(text),
            );
        }
    }

    let full = total >= MAX_CHAIN_HOPS;
    let pickable = nodes
        .iter()
        .map(|n| (n.id.clone(), n.name.clone()))
        .chain(
            groups
                .iter()
                .filter(|g| !holds_chain(&g.id, &groups, &chains, &mut HashSet::new()))
                .map(|g| (g.id.clone(), g.name.clone())),
        );
    let mut available = h_flex().gap_2().flex_wrap();
    for (i, (id, name)) in pickable.enumerate() {
        let checked = draft.hops.contains(&id);
        available = available.child(
            Checkbox::new(("chain-pick", i))
                .checked(checked)
                .disabled(full && !checked)
                .label(name)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(c) = &mut this.chain {
                        c.toggle(&id);
                    }
                    cx.notify();
                })),
        );
    }

    let close_btn = Button::new("close-chain-editor")
        .dense()
        .ghost()
        .icon(IconName::Close)
        .accessibility_label(common::close())
        .tooltip(common::close())
        .on_click(cx.listener(|this, _, _, cx| {
            this.request_close_chain_editor(cx);
        }));
    card(cx)
        .child(section_header(
            tr::editor_title(),
            tr::editor_hint(),
            Some(close_btn.into_any_element()),
            cx,
        ))
        .child(
            h_flex()
                .gap_3()
                .child(draft.name.render(tr::name(), cx))
                .child(draft.notes.render(tr::notes(), cx)),
        )
        .child(
            v_flex()
                .gap_2()
                .p_2p5()
                .rounded(px(8.))
                .bg(cx.theme().secondary)
                .border_1()
                .border_color(cx.theme().border)
                .child(hint(tr::hops(), cx).font_medium())
                .child(hop_list)
                .child(hint(tr::available(), cx))
                .child(available),
        )
        .child(div().border_t_1().border_color(cx.theme().border))
        .child(
            h_flex()
                .items_center()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("cancel-chain")
                        .text_label(common::cancel())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.request_close_chain_editor(cx);
                        })),
                )
                .child(
                    Button::new("save-chain")
                        .primary()
                        .icon(AssetIcon::Check)
                        .text_label(tr::save())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.save_chain(window, cx);
                            cx.notify();
                        })),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::{holds_chain, hop_warning};
    use proxyfilter_core::{ProxyChain, ProxyGroup, ProxyNode, ProxyProtocol};
    use std::collections::HashSet;

    #[test]
    fn warnings_name_hops_that_stop_the_chain() {
        let node = |id: &str, name: &str, protocol, username: Option<&str>| ProxyNode {
            id: id.into(),
            name: name.into(),
            protocol,
            host: "127.0.0.1".into(),
            port: 1080,
            username: username.map(Into::into),
            password: None,
            supports_udp: false,
            bind_nic_id: None,
            latency_ms: None,
            healthy: false,
        };
        let plain = node("a", "Plain", ProxyProtocol::Socks5, None);
        let locked = node("b", "Locked", ProxyProtocol::Http, Some("u"));
        let chain = ProxyChain {
            id: "c".into(),
            hops: vec!["a".into(), "b".into()],
            ..Default::default()
        };
        let outer = ProxyGroup {
            id: "g2".into(),
            name: "Outer".into(),
            members: vec!["g1".into()],
            ..Default::default()
        };
        let inner = ProxyGroup {
            id: "g1".into(),
            name: "Inner".into(),
            members: vec!["c".into()],
            ..Default::default()
        };
        let nodes = [plain, locked];
        let groups = [outer, inner];
        let chains = [chain];
        assert!(hop_warning("a", &nodes, &groups, &chains).is_none());
        assert!(hop_warning("b", &nodes, &groups, &chains)
            .unwrap()
            .contains("Locked"));
        assert!(hop_warning("g2", &nodes, &groups, &chains)
            .unwrap()
            .contains("Outer"));
        assert!(holds_chain("g2", &groups, &chains, &mut HashSet::new()));
        assert!(!holds_chain("a", &groups, &chains, &mut HashSet::new()));
    }
}
