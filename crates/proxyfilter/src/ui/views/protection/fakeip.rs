//! Built-in DNS / FakeIP card for the protection page.
use super::controls::{dropdown, toggle};
use crate::i18n::{fakeip as tr, protection as common};
use crate::ui::components::{card, hint, horizontal_rule, section_header};
use crate::ui::widgets::control::{self, ControlExt};
use crate::ui::{tokens, ProxyFilterApp};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, Disableable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{DnsServerConfig, DnsServerMode};

/// Split a comma/whitespace separated resolver list, dropping blanks.
pub(super) fn parse_upstreams(text: &str) -> Vec<String> {
    text.split([',', ';', ' ', '\n', '\t'])
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Parse the listener port strictly (`0..=65535`); blank or non-numeric input is rejected.
pub(super) fn parse_listen_port(text: &str) -> Option<u16> {
    text.trim().parse::<u16>().ok()
}

fn label(text: &'static str, cx: &App) -> Div {
    div()
        .text_size(tokens::BODY)
        .font_medium()
        .text_color(cx.theme().foreground)
        .child(text)
}

pub(super) fn render(
    app: &ProxyFilterApp,
    server: &DnsServerConfig,
    cx: &mut Context<ProxyFilterApp>,
) -> Div {
    let sep = || horizontal_rule(cx);
    let dirty = {
        let (pool, upstreams, port) = (
            app.fakeip_inputs.pool.text(cx),
            app.fakeip_inputs.upstreams.text(cx),
            app.fakeip_inputs.port.text(cx),
        );
        pool.trim() != server.fake_ip_pool_v4
            || parse_upstreams(&upstreams) != server.upstreams
            || port.trim() != server.listen_port.to_string()
    };
    let (reset_pool, reset_up, reset_port) = (
        server.fake_ip_pool_v4.clone(),
        server.upstreams.join(", "),
        server.listen_port.to_string(),
    );
    card(cx)
        .gap_2()
        .child(section_header(tr::title(), tr::summary(), None, cx))
        .child(sep())
        .child(toggle(
            "sw-builtin-dns",
            tr::enabled(),
            tr::enabled_detail(),
            server.enabled,
            |cfg, on| cfg.dns_and_leak.server.enabled = on,
            cx,
        ))
        .child(dropdown(
            "builtin-dns-mode",
            tr::mode(),
            server.mode,
            [
                (DnsServerMode::FakeIp, tr::mode_fake()),
                (DnsServerMode::Normal, tr::mode_normal()),
            ],
            |cfg, value| cfg.dns_and_leak.server.mode = value,
            cx,
        ))
        .child(sep())
        .child(
            v_flex()
                .gap_1p5()
                .child(label(tr::pool(), cx))
                .child(control::input(
                    &app.fakeip_inputs.pool.entity(),
                    tr::pool_placeholder(),
                ))
                .child(label(tr::upstreams(), cx))
                .child(control::input(
                    &app.fakeip_inputs.upstreams.entity(),
                    tr::upstreams_placeholder(),
                ))
                .child(label(tr::listen_port(), cx))
                .child(control::input(
                    &app.fakeip_inputs.port.entity(),
                    tr::listen_port_placeholder(),
                ))
                .child(
                    h_flex()
                        .gap_2()
                        .when(dirty, |row| {
                            row.child(
                                Button::new("revert-builtin-dns")
                                    .ghost()
                                    .text_label(common::discard())
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        let inputs = &app.fakeip_inputs;
                                        inputs.pool.set_text(reset_pool.clone(), window, cx);
                                        inputs.upstreams.set_text(reset_up.clone(), window, cx);
                                        inputs.port.set_text(reset_port.clone(), window, cx);
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(
                            Button::new("save-builtin-dns")
                                .text_label(common::save())
                                .disabled(!dirty)
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    let pool = app.fakeip_inputs.pool.text(cx).trim().to_owned();
                                    let upstreams =
                                        parse_upstreams(&app.fakeip_inputs.upstreams.text(cx));
                                    let port_text = app.fakeip_inputs.port.text(cx);
                                    let Some(port) = parse_listen_port(&port_text) else {
                                        app.error(tr::invalid_port());
                                        cx.notify();
                                        return;
                                    };
                                    app.change_config(
                                        common::saved(),
                                        window,
                                        cx,
                                        move |cfg| {
                                            let server = &mut cfg.dns_and_leak.server;
                                            server.fake_ip_pool_v4 = pool.clone();
                                            server.upstreams = upstreams.clone();
                                            server.listen_port = port;
                                        },
                                        |_, _, _| {},
                                    );
                                })),
                        ),
                )
                .child(hint(tr::apply_hint(), cx)),
        )
        .child(hint(tr::how_to(), cx))
        .child(sep())
        .child(stats(cx))
}

fn stats(cx: &App) -> Div {
    let body = match proxyfilter_engine::dns::current() {
        None => v_flex().child(hint(tr::stats_idle(), cx)),
        Some(service) => {
            let s = service.stats();
            v_flex().gap_1().children(
                [
                    tr::stat_queries(s.queries),
                    tr::stat_fake(s.fake_answers),
                    tr::stat_forwarded(s.forwarded),
                    tr::stat_mappings(s.pool.mappings, s.pool.capacity),
                    tr::stat_closed(s.fail_closed),
                    tr::stat_errors(s.upstream_errors),
                ]
                .into_iter()
                .map(|line| {
                    div()
                        .text_size(tokens::BODY)
                        .text_color(cx.theme().muted_foreground)
                        .child(line)
                }),
            )
        }
    };
    v_flex()
        .gap_1p5()
        .child(label(tr::stats_title(), cx))
        .child(body)
}

#[cfg(test)]
mod tests {
    use super::{parse_listen_port, parse_upstreams};

    #[test]
    fn upstream_lists_split_on_common_separators() {
        assert_eq!(
            parse_upstreams(" 1.1.1.1,8.8.8.8:53 ; [2606:4700::1111]\n9.9.9.9 "),
            vec!["1.1.1.1", "8.8.8.8:53", "[2606:4700::1111]", "9.9.9.9"]
        );
        assert!(parse_upstreams(" , ; ").is_empty());
    }

    #[test]
    fn listen_port_validation_rejects_blank_or_out_of_range() {
        assert_eq!(parse_listen_port("0"), Some(0));
        assert_eq!(parse_listen_port(" 5300 "), Some(5300));
        assert_eq!(parse_listen_port("65535"), Some(65535));
        assert_eq!(parse_listen_port(""), None);
        assert_eq!(parse_listen_port("abc"), None);
        assert_eq!(parse_listen_port("65536"), None);
        assert_eq!(parse_listen_port("-1"), None);
    }
}
