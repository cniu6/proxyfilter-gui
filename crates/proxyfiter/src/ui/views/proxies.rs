//! Upstream choices are explicit. A TCP probe is not an end-to-end proxy test.
mod editor;
use crate::i18n::{common, nodes as tr};
use crate::ui::{
    components::{card, hint, section_header, subcard},
    controls::{deletion, pager, PAGE_SIZE},
    node_draft::NodeDraft,
    Confirm, ProxyFiterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, v_flex, IconName, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::{ProxyNode, ProxyProtocol};

pub(crate) fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> Div {
    if let Some(draft) = &app.node {
        return editor::render(app, draft, cx);
    }
    let (count, nodes) = {
        let cfg = app.core.config.read();
        (
            cfg.proxies.len(),
            cfg.proxies
                .iter()
                .skip(app.node_page * PAGE_SIZE)
                .take(PAGE_SIZE)
                .cloned()
                .collect::<Vec<_>>(),
        )
    };
    let add = Button::new("new-node")
        .primary()
        .small()
        .icon(IconName::Plus)
        .label(tr::add_node())
        .on_click(cx.listener(|this, _, window, cx| {
            this.interfaces = None;
            this.node = Some(NodeDraft::new(None, window, cx));
            this.confirm = None;
            cx.notify();
        }));
    v_flex()
        .gap_2()
        .child(
            card(cx)
                .child(section_header(
                    tr::upstreams(),
                    tr::upstream_hint(),
                    Some(add.into_any_element()),
                    cx,
                ))
                .when(count == 0, |page| page.child(hint(tr::no_nodes(), cx)))
                .when(count > PAGE_SIZE, |page| {
                    page.child(pager(
                        "nodes",
                        count,
                        app.node_page,
                        |app, i| app.node_page = i,
                        cx,
                    ))
                }),
        )
        .children(
            nodes
                .into_iter()
                .enumerate()
                .map(|(i, node)| row(app, i, node, cx)),
        )
}

fn row(app: &ProxyFiterApp, index: usize, node: ProxyNode, cx: &Context<ProxyFiterApp>) -> Div {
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
    subcard(cx)
        .when(app.compact, |row| row.flex_col().items_start())
        .child(
            v_flex()
                .when(app.compact, |info| info.w_full())
                .when(!app.compact, |info| info.flex_1())
                .min_w_0()
                .gap_1()
                .child(div().text_sm().child(node.name.clone()))
                .child(hint(format!("{address} · {protocol}"), cx))
                .child(hint(probe, cx)),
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
                        .label(common::edit())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.interfaces = None;
                            this.node = Some(NodeDraft::new(Some(node.clone()), window, cx));
                            this.confirm = None;
                            cx.notify();
                        })),
                )
                .child(delete),
        )
}
