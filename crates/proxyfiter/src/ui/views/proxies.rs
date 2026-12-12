//! Upstream choices are explicit. A TCP probe is not an end-to-end proxy test.
use crate::ui::{
    components::{card, hint, section_header, setting_switch_row, subcard},
    controls::{deletion, pager, PAGE_SIZE},
    fields::choice,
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
        return editor(app, draft, cx);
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
        .label("添加节点")
        .on_click(cx.listener(|this, _, window, cx| {
            this.node = Some(NodeDraft::new(None, window, cx));
            this.confirm = None;
            cx.notify();
        }));
    v_flex()
        .gap_2()
        .child(
            card(cx)
                .child(section_header(
                    "上游代理",
                    "支持无认证 SOCKS5 和 HTTP CONNECT。TCP 探测只检查节点端口。",
                    Some(add.into_any_element()),
                    cx,
                ))
                .when(count == 0, |page| {
                    page.child(hint(
                        "尚未配置节点。先添加上游，再为应用或目标选择分流规则。",
                        cx,
                    ))
                })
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
        ProxyProtocol::Socks5 if node.supports_udp => "SOCKS5 · TCP + UDP",
        ProxyProtocol::Socks5 => "SOCKS5 · TCP",
        ProxyProtocol::Http => "HTTP CONNECT",
        _ => "当前不支持的协议",
    };
    let probe = app
        .core
        .probe_status(&id)
        .unwrap_or_else(|| "尚未探测".to_owned());
    subcard(cx)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(div().text_sm().child(node.name.clone()))
                .child(hint(format!("{address} · {protocol}"), cx))
                .child(hint(probe, cx)),
        )
        .child(
            h_flex()
                .gap_1()
                .items_center()
                .child(
                    Button::new(("probe", index))
                        .small()
                        .outline()
                        .label("探测")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.report(this.core.probe_node(&id), "已请求 TCP 可达性探测");
                            cx.notify();
                        })),
                )
                .child(
                    Button::new(("edit-node", index))
                        .small()
                        .outline()
                        .label("编辑")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.node = Some(NodeDraft::new(Some(node.clone()), window, cx));
                            this.confirm = None;
                            cx.notify();
                        })),
                )
                .child(delete),
        )
}

fn editor(app: &ProxyFiterApp, draft: &NodeDraft, cx: &Context<ProxyFiterApp>) -> Div {
    let protocols = [
        (ProxyProtocol::Socks5, "SOCKS5"),
        (ProxyProtocol::Http, "HTTP CONNECT"),
    ];
    card(cx)
        .child(section_header(
            "节点编辑",
            "保存不会发起探测；请仅添加你信任的代理。",
            None,
            cx,
        ))
        .child(
            h_flex()
                .gap_2()
                .children(protocols.into_iter().enumerate().map(|(i, (p, label))| {
                    choice(("node-protocol", i), label, draft.protocol == p).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if let Some(d) = &mut this.node {
                                d.protocol = p;
                            }
                            cx.notify();
                        },
                    ))
                })),
        )
        .child(draft.name.render("显示名称", cx))
        .child(
            h_flex()
                .gap_3()
                .child(draft.host.render("主机", cx))
                .child(draft.port.render("端口", cx)),
        )
        .when(draft.protocol == ProxyProtocol::Socks5, |view| {
            view.child(setting_switch_row(
                "udp-node",
                "节点支持 UDP",
                "还需上游支持 UDP ASSOCIATE，并满足高级防护中的 UDP 策略。",
                draft.udp,
                cx.listener(|this, value, _, cx| {
                    if let Some(d) = &mut this.node {
                        d.udp = *value;
                    }
                    cx.notify();
                }),
                cx,
            ))
        })
        .child(
            h_flex()
                .gap_2()
                .flex_wrap()
                .child(
                    choice(
                        "node-default-interface",
                        "系统出口",
                        draft.interface.is_none(),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(d) = &mut this.node {
                            d.interface = None;
                        }
                        cx.notify();
                    })),
                )
                .children(
                    app.interfaces
                        .iter()
                        .filter(|nic| nic.is_up)
                        .enumerate()
                        .map(|(i, nic)| {
                            let id = nic.id.clone();
                            choice(
                                ("node-nic", i),
                                nic.friendly_name.clone(),
                                draft.interface.as_ref() == Some(&id),
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if let Some(d) = &mut this.node {
                                        d.interface = Some(id.clone());
                                    }
                                    cx.notify();
                                },
                            ))
                        }),
                ),
        )
        .when_some(draft.interface.as_ref(), |page, id| {
            page.child(hint(format!("绑定接口 {id} · 不可用时连接失败"), cx))
        })
        .child(
            h_flex()
                .gap_2()
                .child(
                    Button::new("save-node")
                        .primary()
                        .small()
                        .label("保存节点")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.save_node(cx);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("cancel-node")
                        .outline()
                        .small()
                        .label("放弃编辑")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.node = None;
                            cx.notify();
                        })),
                ),
        )
}
