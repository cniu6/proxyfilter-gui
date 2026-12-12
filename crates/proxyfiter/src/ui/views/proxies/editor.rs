//! The selected adapter is retained when the picker is collapsed.
use crate::ui::{
    components::{card, hint, section_header, setting_switch_row},
    controls::interface_toggle,
    fields::choice,
    node_draft::NodeDraft,
    ProxyFiterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::ProxyProtocol;
pub(super) fn render(app: &ProxyFiterApp, draft: &NodeDraft, cx: &Context<ProxyFiterApp>) -> Div {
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
                .child(interface_toggle(app, cx))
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
            let label = if app.interfaces.is_empty() {
                "已指定网卡 · 不可用时连接失败".to_owned()
            } else {
                format!("绑定接口 {id} · 不可用时连接失败")
            };
            page.child(hint(label, cx))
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
