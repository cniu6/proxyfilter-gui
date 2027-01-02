//! Editor for a `ProxyChain`: name, notes and the ordered hops from entry to
//! exit. Hops are picked from nodes and groups; chains and groups that hold a
//! chain are not offered, because a chain may not nest another chain.
//! The hops are drawn as the path traffic takes, from this machine to the site.
use crate::i18n::{chains as tr, common};
use crate::ui::tokens::SUBCARD_RADIUS;
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::upstream_picker::{self, collect_rows, Panel, TargetKind, UpstreamRow};
use crate::ui::{
    chain_draft::ChainDraft,
    components::{card, hint, section_header},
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
use proxyfilter_core::{ProxyChain, ProxyGroup, ProxyNode, MAX_CHAIN_HOPS};
use std::collections::HashSet;
use std::rc::Rc;

#[path = "chain_editor/path.rs"]
mod path;
#[path = "chain_editor/reach.rs"]
mod reach;

/// Why a hop would keep the chain from connecting, in words for the editor.
fn hop_warning(
    id: &str,
    nodes: &[ProxyNode],
    groups: &[ProxyGroup],
    chains: &[ProxyChain],
) -> Option<String> {
    if let Some(node) = nodes.iter().find(|n| n.id == id) {
        let usable = node.protocol.supports_mixed_tcp() && node.auth_issue().is_none();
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
    let close_btn = Button::new("close-chain-editor")
        .ghost()
        .icon(IconName::Close)
        .accessibility_label(common::close())
        .tooltip(common::close())
        .on_click(cx.listener(|this, _, _, cx| {
            this.request_close_chain_editor(cx);
        }));
    let cfg = Lists {
        nodes: &nodes,
        groups: &groups,
        chains: &chains,
    };
    card(cx)
        .child(section_header(
            tr::editor_title(),
            tr::editor_hint(),
            Some(close_btn.into_any_element()),
            cx,
        ))
        .child(
            h_flex()
                .flex_wrap()
                .gap_3()
                .child(draft.name.render(tr::name(), cx).min_w(px(160.)))
                .child(draft.notes.render(tr::notes(), cx).min_w(px(160.))),
        )
        .child(
            h_flex()
                .flex_wrap()
                .items_start()
                .gap_3()
                .child(path::render(app, draft, &cfg, cx))
                .child(palette(app, draft, cx)),
        )
        .child(div().border_t_1().border_color(cx.theme().border))
        .child(
            h_flex()
                .flex_wrap()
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

/// The nodes, groups and chains the editor reads.
struct Lists<'a> {
    nodes: &'a [ProxyNode],
    groups: &'a [ProxyGroup],
    chains: &'a [ProxyChain],
}

/// A titled box inside the editor.
fn panel(title: &'static str, cx: &App) -> Div {
    v_flex()
        .min_w_0()
        .gap_2()
        .p_2p5()
        .rounded(SUBCARD_RADIUS)
        .bg(cx.theme().secondary)
        .border_1()
        .border_color(cx.theme().border)
        .child(hint(title, cx).font_medium())
}

/// What can still be added as a hop, this machine's own ports first. A group
/// that holds a chain and a hop already on the path are not offered.
fn offered(app: &ProxyFilterApp) -> Vec<(Option<reach::Reach>, UpstreamRow)> {
    let Some(draft) = &app.chain else {
        return Vec::new();
    };
    // A copy, so no lock is held while the core is asked for addresses.
    let config = app.core.config.read().clone();
    let cfg = Lists {
        nodes: &config.proxies,
        groups: &config.proxy_groups,
        chains: &config.proxy_chains,
    };
    let mut rows: Vec<_> = collect_rows(&config)
        .into_iter()
        .filter(|row| !draft.hops.contains(&row.id))
        .filter(|row| match row.kind {
            TargetKind::Node => true,
            TargetKind::Group => !holds_chain(&row.id, cfg.groups, cfg.chains, &mut HashSet::new()),
            TargetKind::Chain => false,
        })
        .map(|row| (reach::of_hop(app, &row.id, &cfg), row))
        .collect();
    // Stable, so each reach keeps the list's order.
    rows.sort_by_key(|(reach, _)| reach.unwrap_or(reach::Reach::Public));
    rows
}

/// A local or LAN port goes to the front of the path, because only the first
/// hop can be dialed there; a second one cannot also be first.
fn add_hop(app: &mut ProxyFilterApp, id: &str) {
    let front = {
        let config = app.core.config.read().clone();
        let cfg = Lists {
            nodes: &config.proxies,
            groups: &config.proxy_groups,
            chains: &config.proxy_chains,
        };
        let near =
            |id: &str| reach::of_hop(app, id, &cfg).is_some_and(|r| r != reach::Reach::Public);
        near(id)
            && !app
                .chain
                .as_ref()
                .and_then(|c| c.hops.first())
                .is_some_and(|first| near(first))
    };
    if let Some(chain) = &mut app.chain {
        if front {
            chain.add_front(id);
        } else {
            chain.toggle(id);
        }
    }
}

fn palette(app: &ProxyFilterApp, draft: &ChainDraft, cx: &Context<ProxyFilterApp>) -> Div {
    let full = draft.hops.len() >= MAX_CHAIN_HOPS;
    let empty = offered(app).is_empty();
    let trigger = Button::new("chain-add-hop")
        .primary()
        .dropdown_caret(true)
        .icon(AssetIcon::Plus)
        .text_label(crate::i18n::nodes::picker_add_hop());
    let dropdown = upstream_picker::dropdown(
        app,
        "chain-hop",
        trigger,
        full,
        |app, _, _| {
            let mut extra = std::collections::HashMap::new();
            let mut rows = Vec::new();
            for (reach, row) in offered(app) {
                if let Some(reach) = reach.filter(|r| *r != reach::Reach::Public) {
                    extra.insert(row.id.clone(), path::reach_label(reach).into());
                }
                rows.push(row);
            }
            let mut panel = Panel::new(
                rows,
                Rc::new(|this, row, _, _, cx| {
                    this.upstream_menu = None;
                    add_hop(this, &row.id);
                    cx.notify();
                }),
            );
            panel.extra = extra;
            panel
        },
        cx,
    );
    panel(tr::available(), cx)
        .flex_1()
        .min_w(px(220.))
        .when(empty, |p| p.child(hint(tr::all_added(), cx)))
        .when(full, |p| p.child(hint(tr::length_error(), cx)))
        .child(h_flex().child(dropdown))
}

#[cfg(test)]
mod tests {
    use super::{holds_chain, hop_warning};
    use proxyfilter_core::{ProxyChain, ProxyGroup, ProxyNode, ProxyProtocol};
    use std::collections::HashSet;

    #[test]
    fn warnings_name_hops_that_stop_the_chain() {
        let node = |id: &str, name: &str, protocol, username: Option<&str>| ProxyNode {
            ipsec_psk: None,
            id: id.into(),
            name: name.into(),
            protocol,
            host: "127.0.0.1".into(),
            port: 1080,
            username: username.map(Into::into),
            password: None,
            cipher: None,
            tls_skip_verify: false,
            tls_fragment: false,
            supports_udp: false,
            bind_nic_id: None,
            dns: Vec::new(),
            tags: vec![],
            latency_ms: None,
            healthy: false,
        };
        let plain = node("a", "Plain", ProxyProtocol::Socks5, Some("u"));
        let mut invalid = node("b", "Invalid", ProxyProtocol::Shadowsocks, None);
        invalid.cipher = None;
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
        let nodes = [plain, invalid];
        let groups = [outer, inner];
        let chains = [chain];
        assert!(hop_warning("a", &nodes, &groups, &chains).is_none());
        assert!(hop_warning("b", &nodes, &groups, &chains)
            .unwrap()
            .contains("Invalid"));
        assert!(hop_warning("g2", &nodes, &groups, &chains)
            .unwrap()
            .contains("Outer"));
        assert!(holds_chain("g2", &groups, &chains, &mut HashSet::new()));
        assert!(!holds_chain("a", &groups, &chains, &mut HashSet::new()));
    }
}
