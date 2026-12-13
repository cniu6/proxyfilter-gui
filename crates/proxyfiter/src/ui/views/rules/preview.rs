//! Preview a proposed connection without touching hit counters or making network calls.
use crate::ui::{
    components::{card, section_header},
    fields::{choice, Field},
    ProxyFiterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::TransportProtocol;

/// Test inputs are independent of rule drafts and the active policy.
pub(in crate::ui) struct TestFlow {
    process: Field,
    target: Field,
    port: Field,
    protocol: TransportProtocol,
    pub(in crate::ui) result: Option<Result<super::decision::PreviewReport, String>>,
}

impl TestFlow {
    pub(in crate::ui) fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            process: Field::new("", "留空模拟未识别进程", window, cx),
            target: Field::new("", "域名或 IP", window, cx),
            port: Field::new("443", "1–65535", window, cx),
            protocol: TransportProtocol::Tcp,
            result: None,
        }
    }
}

pub(super) fn render(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Div {
    let test = &app.tester;
    card(cx)
        .child(section_header(
            "规则试算",
            "仅匹配已保存的规则，不计命中，不解析域名或执行转发、防护检查。",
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
                            let form = &mut this.tester;
                            form.result = Some(super::decision::preview(
                                &form.process.text(cx),
                                &form.target.text(cx),
                                &form.port.text(cx),
                                form.protocol,
                                |query| this.core.rule_engine.preview(query),
                            ));
                            cx.notify();
                        })),
                ),
        )
        .when_some(test.result.clone(), |page, result| {
            let line = div().text_sm();
            page.child(match result {
                Ok(report) => line.child(report.text),
                Err(message) => line.text_color(cx.theme().danger).child(message),
            })
        })
}
