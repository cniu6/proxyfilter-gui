use crate::format::format_bytes;
use crate::ui::ProxyFiterApp;
use crate::ui::components::{card, subcard};
use crate::ui::tokens::PROXY_CARD_WIDTH;
use gpui_kit::component::{
    Sizable, StyledExt,
    button::{Button, ButtonVariants},
    h_flex,
    tag::Tag,
    theme::ActiveTheme,
    v_flex,
};
use gpui_kit::*;
use proxyfiter_core::ProxyNode;

pub fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> impl IntoElement {
    let theme = cx.theme();
    let proxies = app.core.config.read().proxies.clone();

    let bar = subcard(cx)
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("支持 SOCKS5 (TCP+UDP)、HTTP/HTTPS、Shadowsocks 与自适应延迟优选组"),
        )
        .child(
            Button::new("btn-ping-all")
                .primary()
                .small()
                .label("刷新权重")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.ping_all_proxies();
                    cx.notify();
                })),
        );

    let cards = h_flex().gap_3().flex_wrap().children(proxies.into_iter().map(
        |node: ProxyNode| {
            let latency = node
                .latency_ms
                .map(|ms| format!("{ms} ms"))
                .unwrap_or_else(|| "--".to_string());
            card(cx)
                .w(PROXY_CARD_WIDTH)
                .gap_2()
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_sm()
                                .font_bold()
                                .text_color(theme.foreground)
                                .child(node.name),
                        )
                        .child(if node.healthy {
                            Tag::success().small().child(latency)
                        } else {
                            Tag::danger().small().child("离线")
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!(
                            "{} · {}:{}",
                            node.protocol.label(),
                            node.host,
                            node.port
                        )),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(if node.supports_udp {
                            Tag::info().small().outline().child("支持 UDP/QUIC")
                        } else {
                            Tag::warning().small().outline().child("仅 TCP")
                        })
                        .child(
                            Tag::secondary().small().outline().child(format!(
                                "↑{} / ↓{}",
                                format_bytes(node.tx_bytes),
                                format_bytes(node.rx_bytes)
                            )),
                        ),
                )
        },
    ));

    v_flex().gap_3().child(bar).child(cards)
}
