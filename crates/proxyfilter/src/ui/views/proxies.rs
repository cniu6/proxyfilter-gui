//! Upstream proxy nodes and logical proxy groups: one toolbar card and one
//! dense, virtual table (`table.rs`) shaped by `rows.rs`. Node and group
//! editors replace the table while open.
mod chain_editor;
mod editor;
pub(in crate::ui) mod group_editor;
mod rows;
mod table;

use crate::i18n::nodes as tr;
use crate::ui::widgets::control::ControlExt;
use crate::ui::{
    chain_draft::ChainDraft,
    components::{card, section_header},
    node_draft::{GroupDraft, NodeDraft},
    ProxyFilterApp, ProxyKindFilter,
};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, v_flex, Disableable, IconName,
};
use gpui_kit::*;

pub(crate) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    if let Some(draft) = &app.node {
        return editor::render(app, draft, cx);
    }
    if let Some(draft) = &app.group {
        return group_editor::render(app, draft, cx);
    }
    if let Some(draft) = &app.chain {
        return chain_editor::render(app, draft, cx);
    }

    let has_nodes = !app.core.config.read().proxies.is_empty();
    let header_actions = h_flex()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(
            Button::new("probe-all-nodes")
                .icon(AssetIcon::Activity)
                .text_label(tr::probe_all())
                .disabled(!has_nodes)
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
                .icon(AssetIcon::Layers)
                .text_label(tr::add_group())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.interfaces = None;
                    this.group = Some(GroupDraft::new(None, window, cx));
                    this.confirm = None;
                    cx.notify();
                })),
        )
        .child(
            Button::new("new-proxy-chain")
                .icon(AssetIcon::Link)
                .text_label(crate::i18n::chains::add_chain())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.interfaces = None;
                    this.chain = Some(ChainDraft::new(None, window, cx));
                    this.confirm = None;
                    cx.notify();
                })),
        )
        .child(
            Button::new("new-node")
                .primary()
                .icon(IconName::Plus)
                .text_label(tr::add_node())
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
                (
                    ProxyKindFilter::Chains,
                    crate::i18n::chains::filter_chains(),
                ),
                (ProxyKindFilter::Nodes, tr::filter_nodes()),
            ],
            app.proxy_filter,
            |this, f, _, _| {
                this.proxy_filter = f;
                this.proxy_scroll.scroll_to_item(0, ScrollStrategy::Top);
                this.confirm = None;
            },
            cx,
        ));

    let rows = table::visible(app);
    v_flex()
        .flex_1()
        .min_h_0()
        .gap_2p5()
        .child(
            card(cx)
                .child(section_header(
                    tr::upstreams(),
                    tr::upstream_hint(),
                    Some(header_actions.into_any_element()),
                    cx,
                ))
                .child(filter_bar),
        )
        .child(table::render(app, &rows, cx))
}
