//! The selected adapter is retained when the picker is collapsed.
use crate::i18n::{common, nodes as tr};
use crate::ui::widgets::control::ControlExt;
use crate::ui::{
    components::{card, hint, section_header, setting_switch_row},
    controls::interface_toggle,
    fields::choice,
    node_draft::NodeDraft,
    ProxyFilterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    IconName,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::ProxyProtocol;
pub(super) fn render(app: &ProxyFilterApp, draft: &NodeDraft, cx: &Context<ProxyFilterApp>) -> Div {
    let protocols = [
        (ProxyProtocol::Socks5, "SOCKS5"),
        (ProxyProtocol::Http, "HTTP CONNECT"),
    ];
    let close_btn = Button::new("close-node-editor")
        .dense()
        .ghost()
        .icon(IconName::Close)
        .accessibility_label(common::close())
        .tooltip(common::close())
        .on_click(cx.listener(|this, _, _, cx| {
            this.request_close_node_editor(cx);
        }));
    card(cx)
        .child(section_header(
            tr::editor(),
            tr::trust_hint(),
            Some(close_btn.into_any_element()),
            cx,
        ))
        .child(crate::ui::widgets::segmented::segmented(
            "node-protocol",
            &protocols,
            draft.protocol,
            |this, p, _, _| {
                if let Some(d) = &mut this.node {
                    d.protocol = p;
                }
            },
            cx,
        ))
        .child(draft.name.render(tr::display_name(), cx))
        .child(
            h_flex()
                .gap_3()
                .child(draft.host.render(common::hostname(), cx))
                .child(draft.port.render(common::port(), cx)),
        )
        .when(draft.protocol == ProxyProtocol::Socks5, |view| {
            view.child(setting_switch_row(
                "udp-node",
                tr::supports_udp(),
                tr::udp_hint(),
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
                        tr::system_route(),
                        draft.interface.is_none(),
                        cx,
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
                    app.adapters()
                        .iter()
                        .filter(|nic| nic.is_up)
                        .enumerate()
                        .map(|(i, nic)| {
                            let id = nic.id.clone();
                            choice(
                                ("node-nic", i),
                                nic.friendly_name.clone(),
                                draft.interface.as_ref() == Some(&id),
                                cx,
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
            let label = app.interface_label(id, tr::system_route());
            page.child(hint(label, cx))
        })
        .child(div().border_t_1().border_color(cx.theme().border))
        .child(
            h_flex()
                .items_center()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("cancel-node")
                        .text_label(common::cancel())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.request_close_node_editor(cx);
                        })),
                )
                .child(
                    Button::new("save-node")
                        .primary()
                        .text_label(tr::save_node())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.save_node(window, cx);
                            cx.notify();
                        })),
                ),
        )
}
