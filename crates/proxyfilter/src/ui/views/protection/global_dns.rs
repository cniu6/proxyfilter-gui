//! Global DNS card: the servers the built-in resolver forwards to and, when
//! switched on, the ones used in place of the system's.
use super::controls::toggle;
use super::fakeip::{label, parse_upstreams};
use crate::i18n::{common as common_tr, fakeip as tr, protection as common};
use crate::ui::components::{card, hint, horizontal_rule, section_header, setting_switch_row};
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::suggest::{self, dns_suggestions, DnsKind};
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, v_flex, Disableable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{parse_dns_upstream, DnsServerConfig, DnsUpstream};

/// Which message an unusable entry gets, if any.
fn problem(plain: &[String], doh: &[String], forced: bool) -> Option<&'static str> {
    let is_plain = |text: &String| matches!(parse_dns_upstream(text), Some(s @ DnsUpstream::Plain(_)) if s.is_usable());
    if !plain.iter().all(is_plain) {
        return Some(tr::invalid_server());
    }
    for text in doh {
        match parse_dns_upstream(text) {
            Some(server @ DnsUpstream::Https(_)) if server.is_usable() => {
                if (forced || plain.is_empty()) && server.ip().is_none() {
                    return Some(tr::doh_needs_ip());
                }
            }
            _ => return Some(tr::invalid_doh()),
        }
    }
    None
}

pub(super) fn render(
    app: &ProxyFilterApp,
    server: &DnsServerConfig,
    cx: &mut Context<ProxyFilterApp>,
) -> Div {
    let dirty = parse_upstreams(&app.fakeip_inputs.upstreams.text(cx)) != server.upstreams
        || (server.doh && parse_upstreams(&app.fakeip_inputs.doh.text(cx)) != server.doh_urls);
    let (reset_up, reset_doh) = (server.upstreams.join(", "), server.doh_urls.join(", "));
    let named_doh = server
        .doh_urls
        .iter()
        .any(|url| parse_dns_upstream(url).is_none_or(|s| s.ip().is_none()));
    card(cx)
        .gap_2()
        .child(section_header(tr::dns_title(), tr::dns_summary(), None, cx))
        .child(horizontal_rule(cx))
        .child(toggle(
            "sw-global-dns",
            tr::app_lookups(),
            tr::app_lookups_detail(),
            server.app_lookups,
            |cfg, on| cfg.dns_and_leak.server.app_lookups = on,
            cx,
        ))
        .child(toggle(
            "sw-doh",
            tr::doh(),
            tr::doh_detail(),
            server.doh,
            |cfg, on| cfg.dns_and_leak.server.doh = on,
            cx,
        ))
        .when(server.doh, |view| {
            view.child(setting_switch_row(
                "sw-doh-only",
                tr::doh_only(),
                tr::doh_only_detail(),
                server.doh_only,
                cx.listener(move |app, next: &bool, window, cx| {
                    let on = *next;
                    if on && named_doh {
                        app.error(tr::doh_needs_ip());
                    } else {
                        app.change_config(
                            common::saved(),
                            window,
                            cx,
                            move |cfg| cfg.dns_and_leak.server.doh_only = on,
                            |_, _, _| {},
                        );
                    }
                    cx.notify();
                }),
                cx,
            ))
        })
        .child(
            v_flex()
                .gap_1p5()
                .child(label(tr::upstreams(), cx))
                .child(
                    suggest::SuggestInput::input(
                        &app.fakeip_inputs.upstreams.entity(),
                        tr::upstreams_placeholder(),
                        |query, typed| dns_suggestions(query, typed, DnsKind::PlainOnly, &[], None),
                    )
                    .common_heading(common_tr::suggest_common_dns())
                    .min_popup_width(px(280.)),
                )
                .when(server.doh, |view| {
                    let prefer_ip = server.doh_only || server.upstreams.is_empty();
                    view.child(label(tr::doh_urls(), cx)).child(
                        suggest::SuggestInput::input(
                            &app.fakeip_inputs.doh.entity(),
                            tr::doh_urls_placeholder(),
                            move |query, typed| {
                                dns_suggestions(
                                    query,
                                    typed,
                                    DnsKind::DohOnly { prefer_ip },
                                    &[],
                                    None,
                                )
                            },
                        )
                        .common_heading(common_tr::suggest_common_doh())
                        .min_popup_width(px(320.)),
                    )
                })
                .child(
                    h_flex()
                        .gap_2()
                        .when(dirty, |row| {
                            row.child(
                                Button::new("revert-global-dns")
                                    .ghost()
                                    .text_label(common::discard())
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        let inputs = &app.fakeip_inputs;
                                        inputs.upstreams.set_text(reset_up.clone(), window, cx);
                                        inputs.doh.set_text(reset_doh.clone(), window, cx);
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(
                            Button::new("save-global-dns")
                                .text_label(common::save())
                                .disabled(!dirty)
                                .on_click(cx.listener(|app, _, window, cx| {
                                    let plain =
                                        parse_upstreams(&app.fakeip_inputs.upstreams.text(cx));
                                    let doh = parse_upstreams(&app.fakeip_inputs.doh.text(cx));
                                    let (on, forced) = {
                                        let cfg = app.core.config.read();
                                        let server = &cfg.dns_and_leak.server;
                                        (server.doh, server.doh && server.doh_only)
                                    };
                                    let checked: &[String] = if on { &doh } else { &[] };
                                    if on && doh.is_empty() {
                                        app.error(tr::invalid_doh());
                                        cx.notify();
                                        return;
                                    }
                                    if let Some(message) = problem(&plain, checked, forced) {
                                        app.error(message);
                                        cx.notify();
                                        return;
                                    }
                                    app.change_config(
                                        common::saved(),
                                        window,
                                        cx,
                                        move |cfg| {
                                            let server = &mut cfg.dns_and_leak.server;
                                            server.upstreams = plain;
                                            if on {
                                                server.doh_urls = doh;
                                            }
                                        },
                                        |_, _, _| {},
                                    );
                                })),
                        ),
                )
                .child(hint(tr::dns_hint(), cx)),
        )
}

#[cfg(test)]
mod tests {
    use super::problem;
    use crate::i18n::fakeip as tr;

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn entries_are_checked_by_kind() {
        let ip = list(&["https://1.1.1.1/dns-query"]);
        let named = list(&["https://dns.example/dns-query"]);
        assert_eq!(problem(&list(&["1.1.1.1:53"]), &ip, true), None);
        assert_eq!(problem(&list(&["1.1.1.1:53"]), &named, false), None);
        assert_eq!(problem(&[], &named, true), Some(tr::doh_needs_ip()));
        assert_eq!(problem(&ip, &[], false), Some(tr::invalid_server()));
        assert_eq!(
            problem(&[], &list(&["1.1.1.1"]), false),
            Some(tr::invalid_doh())
        );
    }

    #[test]
    fn repro_named_doh_requires_plain_bootstrap_even_when_not_forced() {
        let named = list(&["https://dns.example/dns-query"]);
        assert_eq!(problem(&[], &named, false), Some(tr::doh_needs_ip()));
    }
}
