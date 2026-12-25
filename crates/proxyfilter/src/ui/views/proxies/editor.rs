//! The selected adapter is retained when the picker is collapsed.
use crate::i18n::{common, nodes as tr, upstream_auth as auth_tr};
use crate::ui::tokens::CAPTION;
use crate::ui::widgets::control::{self, ControlExt};
use crate::ui::widgets::prose::prose;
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
    v_flex, IconName,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{ProxyProtocol, ShadowsocksCipher};

pub(super) fn render(app: &ProxyFilterApp, draft: &NodeDraft, cx: &Context<ProxyFilterApp>) -> Div {
    let protocols = [
        (ProxyProtocol::Socks5, "SOCKS5"),
        (ProxyProtocol::Socks4a, "SOCKS4a"),
        (ProxyProtocol::Http, "HTTP"),
        (ProxyProtocol::Https, "HTTPS"),
        (ProxyProtocol::Shadowsocks, "Shadowsocks"),
    ];
    let entity = cx.entity().downgrade();
    let current_cipher = draft.cipher;
    let close_btn = Button::new("close-node-editor")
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
        .child(crate::ui::widgets::segmented::segmented_wrap(
            "node-protocol",
            &protocols,
            draft.protocol,
            |this, p, window, cx| {
                if let Some(d) = &mut this.node {
                    d.set_protocol(p, window, cx);
                }
            },
            cx,
        ))
        .child(draft.name.render(tr::display_name(), cx))
        .child(draft.tags.render(tr::tags_label(), cx))
        .child(
            h_flex()
                .gap_3()
                .child(draft.host.render(common::hostname(), cx))
                .child(draft.port.render(common::port(), cx)),
        )
        .when(draft.protocol == ProxyProtocol::Shadowsocks, |view| {
            let handle = entity.clone();
            view.child(
                v_flex().gap_1().child(hint(auth_tr::cipher(), cx)).child(
                    control::picker("node-ss-cipher")
                        .text_label(current_cipher.name())
                        .picker_menu(move |mut menu, _, _| {
                            for cipher in ShadowsocksCipher::ALL {
                                let target = handle.clone();
                                menu = menu.item(
                                    control::menu_item(cipher.name())
                                        .checked(current_cipher == cipher)
                                        .on_click(move |_, _, cx| {
                                            let _ = target.update(cx, |this, cx| {
                                                if let Some(d) = &mut this.node {
                                                    d.cipher = cipher;
                                                }
                                                cx.notify();
                                            });
                                        }),
                                );
                            }
                            menu
                        }),
                ),
            )
        })
        .when(
            draft.protocol.supports_username() || draft.protocol.supports_password(),
            |view| {
                let user_label = if draft.protocol == ProxyProtocol::Socks4a {
                    auth_tr::userid()
                } else {
                    auth_tr::username()
                };
                let pass_label = if draft.protocol == ProxyProtocol::Shadowsocks {
                    auth_tr::secret_key()
                } else {
                    auth_tr::password()
                };
                view.child(
                    h_flex()
                        .gap_3()
                        .when(draft.protocol.supports_username(), |row| {
                            row.child(draft.username.render(user_label, cx))
                        })
                        .when(draft.protocol.supports_password(), |row| {
                            row.child(draft.password.render_secret(pass_label, cx))
                        }),
                )
                .child(hint(auth_tr::auth_hint_creds(), cx))
            },
        )
        .when(
            matches!(draft.protocol, ProxyProtocol::Http | ProxyProtocol::Https),
            |view| {
                view.child(setting_switch_row(
                    "node-tls",
                    auth_tr::tls_label(),
                    auth_tr::tls_hint(),
                    draft.protocol == ProxyProtocol::Https,
                    cx.listener(|this, value, _, cx| {
                        if let Some(d) = &mut this.node {
                            d.protocol = if *value {
                                ProxyProtocol::Https
                            } else {
                                d.tls_skip_verify = false;
                                ProxyProtocol::Http
                            };
                        }
                        cx.notify();
                    }),
                    cx,
                ))
            },
        )
        .when(draft.protocol == ProxyProtocol::Https, |view| {
            view.child(setting_switch_row(
                "node-tls-skip-verify",
                auth_tr::tls_skip_verify(),
                auth_tr::tls_skip_verify_warning(),
                draft.tls_skip_verify,
                cx.listener(|this, value, _, cx| {
                    if let Some(d) = &mut this.node {
                        d.tls_skip_verify = *value;
                    }
                    cx.notify();
                }),
                cx,
            ))
            .when(draft.tls_skip_verify, |view| {
                view.child(
                    div()
                        .text_size(CAPTION)
                        .text_color(cx.theme().warning)
                        .child(prose(auth_tr::tls_skip_verify_warning())),
                )
            })
        })
        .when(!draft.protocol.supports_mixed_udp(), |view| {
            view.child(hint(tr::tcp_only_node(), cx))
        })
        .when(draft.protocol.supports_mixed_udp(), |view| {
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
        .child(super::node_dns::render(draft, cx))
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
