//! The selected adapter is retained when the picker is collapsed.
use super::egress;
use crate::i18n::{common, nodes as tr, upstream_auth as auth_tr};
use crate::ui::tokens::CAPTION;
use crate::ui::widgets::control::{self, ControlExt};
use crate::ui::widgets::prose::prose;
use crate::ui::widgets::suggest::{
    self, host_suggestions, port_suggestions, SavedNodeHint, Suggestion, SuggestionGroup,
};
use crate::ui::{
    components::{card, hint, section_header, setting_switch_row},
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
use std::rc::Rc;

pub(super) fn render(app: &ProxyFilterApp, draft: &NodeDraft, cx: &Context<ProxyFilterApp>) -> Div {
    let protocols = [
        (ProxyProtocol::Socks5, "SOCKS5"),
        (ProxyProtocol::Socks4a, "SOCKS4a"),
        (ProxyProtocol::Http, "HTTP"),
        (ProxyProtocol::Https, "HTTPS"),
        (ProxyProtocol::Shadowsocks, "Shadowsocks"),
        (ProxyProtocol::L2tp, "L2TP"),
        (ProxyProtocol::Pptp, "PPTP"),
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
    let saved_nodes = Rc::new(SavedNodeHint::from_proxies(&app.core.config.read().proxies));
    let editing_id = draft.editing_id().map(str::to_owned);
    let protocol = draft.protocol;
    let current_host = draft.host.text(cx);
    let port_entity = draft.port.entity();
    let app_for_pick = entity.clone();
    let nodes_for_host = Rc::clone(&saved_nodes);
    let nodes_for_port = saved_nodes;
    let host_field = suggest::field(
        &draft.host,
        common::hostname(),
        common::suggest_common_hosts(),
        move |query, typed| host_suggestions(query, typed, &nodes_for_host, editing_id.as_deref()),
        Some(
            move |item: &Suggestion, window: &mut Window, cx: &mut App| {
                if let Some(p) = item.paired_port {
                    let is_quick = item.group == SuggestionGroup::QuickFill;
                    let port_empty = port_entity.read(cx).value().trim().is_empty();
                    if is_quick || port_empty {
                        port_entity.update(cx, |s, cx| s.set_value(p.to_string(), window, cx));
                    }
                }
                if item.group == SuggestionGroup::QuickFill {
                    if let Some(proto) = item.paired_protocol {
                        let _ = app_for_pick.update(cx, |this, cx| {
                            if let Some(d) = &mut this.node {
                                d.set_protocol(proto, window, cx);
                            }
                            cx.notify();
                        });
                    }
                }
            },
        ),
        px(280.),
        cx,
    )
    .min_w(px(160.));
    let port_field = suggest::field(
        &draft.port,
        common::port(),
        common::suggest_common_ports(),
        move |query, typed| {
            port_suggestions(
                query,
                typed,
                Some(protocol),
                Some(current_host.as_str()),
                &nodes_for_port,
            )
        },
        None::<fn(&Suggestion, &mut Window, &mut App)>,
        px(240.),
        cx,
    )
    .min_w(px(100.));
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
        .when(draft.protocol.is_vpn(), |view| {
            view.child(hint(auth_tr::vpn_hint(), cx))
        })
        .child(draft.name.render(tr::display_name(), cx))
        .child(draft.tags.render(tr::tags_label(), cx))
        .child(
            h_flex()
                .flex_wrap()
                .gap_3()
                .child(host_field)
                .child(port_field),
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
                        .flex_wrap()
                        .gap_3()
                        .when(draft.protocol.supports_username(), |row| {
                            row.child(draft.username.render(user_label, cx).min_w(px(140.)))
                        })
                        .when(draft.protocol.supports_password(), |row| {
                            row.child(draft.password.render_secret(pass_label, cx).min_w(px(140.)))
                        }),
                )
                .child(hint(auth_tr::auth_hint_creds(), cx))
            },
        )
        .when(draft.protocol == ProxyProtocol::L2tp, |view| {
            view.child(draft.psk.render_secret(auth_tr::ipsec_psk(), cx))
        })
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
                                d.tls_fragment = false;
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
        .when(draft.protocol.supports_tls_fragment(), |view| {
            view.child(setting_switch_row(
                "node-tls-fragment",
                auth_tr::tls_fragment(),
                auth_tr::tls_fragment_hint(),
                draft.tls_fragment,
                cx.listener(|this, value, _, cx| {
                    if let Some(d) = &mut this.node {
                        d.tls_fragment = *value;
                    }
                    cx.notify();
                }),
                cx,
            ))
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
        .child(egress::field(
            app,
            "node-nic",
            draft.interface.as_deref(),
            |this, choice| {
                if let Some(d) = &mut this.node {
                    d.interface = choice;
                }
            },
            cx,
        ))
        .child(super::node_dns::render(app, draft, cx))
        .child(div().border_t_1().border_color(cx.theme().border))
        .child(
            h_flex()
                .flex_wrap()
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
