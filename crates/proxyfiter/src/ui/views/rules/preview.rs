//! Preview a proposed connection without touching hit counters or making network calls.
use crate::ui::{
    components::{card, section_header},
    fields::choice,
    ProxyFiterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::TransportProtocol;
pub(super) fn render(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Div {
    let test = &app.tester;
    card(cx)
        .child(section_header(
            "规则试算",
            "使用已保存的规则。不解析域名，不执行转发或防护检查。",
            None,
            cx,
        ))
        .child(
            h_flex()
                .gap_2()
                .child(test.process.render("进程名或路径", cx))
                .child(test.target.render("目标地址", cx))
                .child(test.port.render("目标端口", cx)),
        )
        .child(
            h_flex()
                .gap_2()
                .children(
                    [TransportProtocol::Tcp, TransportProtocol::Udp]
                        .into_iter()
                        .enumerate()
                        .map(|(i, p)| {
                            choice(("test-proto", i), p.label(), test.protocol == p).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.tester.protocol = p;
                                    cx.notify();
                                }),
                            )
                        }),
                )
                .child(
                    Button::new("test-route")
                        .primary()
                        .small()
                        .label("试算匹配")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.preview_rule(cx);
                            cx.notify();
                        })),
                ),
        )
        .when_some(test.result.clone(), |page, result| {
            page.child(div().text_sm().child(result))
        })
}
