//! Preview a proposed connection without touching hit counters or making network calls.
use crate::i18n::rule_editor as tr;
use crate::ui::tokens::BODY;
use crate::ui::widgets::control::ControlExt;
use crate::ui::{
    components::{card, section_header},
    fields::Field,
    ProxyFilterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::TransportProtocol;

/// Test inputs are independent of rule drafts and the active policy.
pub(in crate::ui) struct TestFlow {
    process: Field,
    target: Field,
    port: Field,
    protocol: TransportProtocol,
    pub(in crate::ui) result:
        Option<Result<super::decision::PreviewReport, crate::problem::Problem>>,
}

impl TestFlow {
    pub(in crate::ui) fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            process: Field::new("", tr::unknown_process_placeholder, window, cx),
            target: Field::new("", tr::target_placeholder, window, cx),
            port: Field::new_port("443", tr::port_placeholder, window, cx),
            protocol: TransportProtocol::Tcp,
            result: None,
        }
    }

    pub(in crate::ui) fn refresh_language(&self, window: &mut Window, cx: &mut App) {
        self.process.refresh(window, cx);
        self.target.refresh(window, cx);
        self.port.refresh(window, cx);
    }
}

pub(super) fn render(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    let test = &app.tester;
    card(cx)
        .child(section_header(
            tr::preview_title(),
            tr::preview_hint(),
            None,
            cx,
        ))
        .child(
            h_flex()
                .flex_wrap()
                .gap_2()
                .child(test.process.render(tr::process_path(), cx).min_w(px(160.)))
                .child(test.target.render(tr::target(), cx).min_w(px(160.)))
                .child(test.port.render(tr::target_port(), cx).min_w(px(96.))),
        )
        .child(
            h_flex()
                .flex_wrap()
                .gap_2()
                .items_center()
                .child(crate::ui::widgets::segmented::segmented(
                    "rule-test-proto",
                    &[
                        (TransportProtocol::Tcp, TransportProtocol::Tcp.label()),
                        (TransportProtocol::Udp, TransportProtocol::Udp.label()),
                    ],
                    test.protocol,
                    |this, p, _, _| {
                        this.tester.protocol = p;
                    },
                    cx,
                ))
                .child(
                    Button::new("test-route")
                        .primary()
                        .text_label(tr::run_preview())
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
        .when_some(test.result.as_ref(), |page, result| {
            let line = div().text_size(BODY);
            page.child(match result {
                Ok(report) => line.child(report.text.clone()),
                Err(problem) => line.text_color(cx.theme().danger).child(format!(
                    "{} · {}",
                    problem,
                    problem.code()
                )),
            })
        })
}
