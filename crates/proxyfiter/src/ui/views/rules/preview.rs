//! Preview a proposed connection without touching hit counters or making network calls.
use crate::i18n::rule_editor as tr;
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
    pub(in crate::ui) result:
        Option<Result<super::decision::PreviewReport, crate::problem::Problem>>,
}

impl TestFlow {
    pub(in crate::ui) fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            process: Field::new("", tr::unknown_process_placeholder, window, cx),
            target: Field::new("", tr::target_placeholder, window, cx),
            port: Field::new("443", tr::port_placeholder, window, cx),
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

pub(super) fn render(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Div {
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
                .gap_2()
                .child(test.process.render(tr::process_path(), cx))
                .child(test.target.render(tr::target(), cx))
                .child(test.port.render(tr::target_port(), cx)),
        )
        .child(
            h_flex()
                .gap_2()
                .children(
                    [TransportProtocol::Tcp, TransportProtocol::Udp]
                        .into_iter()
                        .enumerate()
                        .map(|(i, p)| {
                            choice(("test-proto", i), p.label(), test.protocol == p, cx).on_click(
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
                        .label(tr::run_preview())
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
            let line = div().text_sm();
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
