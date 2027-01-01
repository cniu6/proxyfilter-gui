//! Preview a proposed connection without touching hit counters or making network calls.
use crate::i18n::{common, rule_editor as tr};
use crate::ui::tokens::BODY;
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::suggest::{
    self, host_suggestions, port_suggestions, SavedNodeHint, Suggestion, SuggestionGroup,
};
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
use std::rc::Rc;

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
            target: Field::new_host("", tr::target_placeholder, window, cx),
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

    pub(in crate::ui) fn prefill(
        &mut self,
        process: &str,
        target: &str,
        port: &str,
        protocol: TransportProtocol,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.process.set_text(process, window, cx);
        self.target.set_text(target, window, cx);
        self.port.set_text(port, window, cx);
        self.protocol = if protocol == TransportProtocol::Any {
            TransportProtocol::Tcp
        } else {
            protocol
        };
        self.result = None;
    }
}

pub(super) fn render(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    let test = &app.tester;
    let saved_nodes = Rc::new(SavedNodeHint::from_proxies(&app.core.config.read().proxies));
    let nodes_for_host = Rc::clone(&saved_nodes);
    let nodes_for_port = saved_nodes;
    let current_host = test.target.text(cx);
    let port_entity = test.port.entity();
    let target_field = suggest::field(
        &test.target,
        tr::target(),
        common::suggest_common_hosts(),
        move |query, typed| host_suggestions(query, typed, &nodes_for_host, None),
        Some(
            move |item: &Suggestion, window: &mut Window, cx: &mut App| {
                if let Some(p) = item.paired_port {
                    let is_quick = item.group == SuggestionGroup::QuickFill;
                    let empty = port_entity.read(cx).value().trim().is_empty();
                    if is_quick || empty {
                        port_entity.update(cx, |s, cx| s.set_value(p.to_string(), window, cx));
                    }
                }
            },
        ),
        px(280.),
        cx,
    )
    .min_w(px(160.));
    let port_field = suggest::field(
        &test.port,
        tr::target_port(),
        common::suggest_common_ports(),
        move |query, typed| {
            port_suggestions(
                query,
                typed,
                None,
                Some(current_host.as_str()),
                &nodes_for_port,
            )
        },
        None::<fn(&Suggestion, &mut Window, &mut App)>,
        px(240.),
        cx,
    )
    .min_w(px(96.));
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
                .child(target_field)
                .child(port_field),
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
