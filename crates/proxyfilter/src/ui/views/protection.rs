//! Mixed settings have a smaller scope than OS-wide traffic control.
mod controls;
mod fakeip;
mod global_dns;
mod strict;

use self::controls::{choices, dropdown, toggle};
use crate::i18n::protection as tr;
use crate::ui::components::{card, hint, horizontal_rule, section_header};
use crate::ui::widgets::control::{self, ControlExt};
use crate::ui::widgets::pill::semantic_badge;
use crate::ui::{tokens, ProxyFilterApp};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, Disableable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{
    AdvancedProtectionConfig, DnsAndLeakConfig, Ipv6LeakPolicy, QuicFallbackPolicy, UdpPolicy,
};

/// Show Mixed-only policy and session diagnostics separately from saved OS preferences.
pub fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> impl IntoElement {
    // Build from one profile without cloning potentially large imported lists. No
    // listener borrows this guard; release it before querying the running core.
    let (left, right, global_dns, builtin_dns) = {
        let cfg = app.core.config.read();
        (
            detection(app, &cfg.advanced_protection, &cfg.dns_and_leak, cx),
            routing(&cfg.advanced_protection, &cfg.dns_and_leak, cx),
            global_dns::render(app, &cfg.dns_and_leak.server, cx),
            fakeip::render(app, &cfg.dns_and_leak.server, cx),
        )
    };
    let settings = if app.compact {
        v_flex().gap_3().child(left).child(right)
    } else {
        h_flex()
            .gap_3()
            .items_stretch()
            .child(left.flex_1().min_w_0())
            .child(right.flex_1().min_w_0())
    };
    v_flex()
        .gap_3()
        .child(strict::render(app, cx))
        .child(diagnostics(app, cx))
        .child(settings)
        .child(global_dns)
        .child(builtin_dns)
}

fn diagnostics(app: &ProxyFilterApp, cx: &App) -> Div {
    let counts = app.core.loop_guard.diagnostics();
    let events = [
        (tr::self_loop(), counts.self_loops),
        (tr::tcp_burst(), counts.connection_bursts),
        (tr::flow_limit_hits(), counts.flow_limit_hits),
        (tr::dns_loop(), counts.dns_loops),
        (tr::dns_type(), counts.dns_type_blocks),
        (tr::dns_malformed(), counts.malformed_dns),
    ];
    card(cx)
        .child(section_header(
            tr::diagnostics_title(),
            tr::diagnostics_summary(),
            None,
            cx,
        ))
        .child(
            h_flex()
                .flex_wrap()
                .gap_1p5()
                .children(events.into_iter().map(|(label, count)| {
                    semantic_badge(
                        format!("{label}  {count}"),
                        if count > 0 {
                            cx.theme().warning
                        } else {
                            cx.theme().muted_foreground
                        },
                        cx,
                    )
                })),
        )
}

fn parse_exempt_processes(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for part in raw.split([',', ';', '\n', '\r']) {
        let name = part.trim();
        if !name.is_empty() && seen.insert(name.to_ascii_lowercase()) {
            out.push(name.to_owned());
        }
    }
    out
}

fn detection(
    app: &ProxyFilterApp,
    adv: &AdvancedProtectionConfig,
    dns: &DnsAndLeakConfig,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let limits = &adv.loop_detection;
    let saved_exempt = dns.exempt_process_names.join(", ");
    let exempt_text = app.exempt_procs_input.text(cx);
    let exempt_dirty = exempt_text != saved_exempt;
    let reset_exempt = saved_exempt.clone();
    let sep = || horizontal_rule(cx);
    card(cx)
        .gap_2()
        .child(section_header(
            tr::detection_title(),
            tr::detection_summary(),
            None,
            cx,
        ))
        .child(hint(tr::engine_scope(), cx))
        .child(sep())
        .child(toggle(
            "sw-inf-conn-loop",
            tr::repeat_tcp(),
            tr::repeat_tcp_detail(),
            limits.infinite_connection_loop_detection,
            |cfg, on| {
                cfg.advanced_protection
                    .loop_detection
                    .infinite_connection_loop_detection = on
            },
            cx,
        ))
        .child(sep())
        .child(toggle(
            "sw-inf-dns-loop",
            tr::repeat_dns(),
            tr::repeat_dns_detail(),
            limits.infinite_dns_loop_detection,
            |cfg, on| {
                cfg.advanced_protection
                    .loop_detection
                    .infinite_dns_loop_detection = on
            },
            cx,
        ))
        .child(sep())
        .child(choices(
            "burst-window",
            tr::window(limits.burst_window_secs),
            limits.burst_window_secs,
            [
                (2, tr::two_seconds()),
                (5, tr::five_seconds()),
                (10, tr::ten_seconds()),
            ],
            |cfg, value| cfg.advanced_protection.loop_detection.burst_window_secs = value,
            cx,
        ))
        .child(choices(
            "burst-limit",
            tr::limit(limits.burst_max_conns_per_target),
            limits.burst_max_conns_per_target,
            [(20, tr::twenty()), (40, tr::forty()), (80, tr::eighty())],
            |cfg, value| {
                cfg.advanced_protection
                    .loop_detection
                    .burst_max_conns_per_target = value
            },
            cx,
        ))
        .child(hint(tr::shared_limit(), cx))
        .child(sep())
        .child(toggle(
            "sw-block-non-aaaa",
            tr::dns_a_aaaa(),
            tr::dns_a_aaaa_detail(),
            adv.block_non_a_aaaa_dns_over_proxy,
            |cfg, on| cfg.advanced_protection.block_non_a_aaaa_dns_over_proxy = on,
            cx,
        ))
        .child(sep())
        .child(toggle(
            "sw-auto-exempt-cores",
            tr::auto_exempt(),
            tr::auto_exempt_detail(),
            dns.auto_exempt_proxy_cores,
            |cfg, on| cfg.dns_and_leak.auto_exempt_proxy_cores = on,
            cx,
        ))
        .when(crate::core::os_is("windows"), |col| {
            col.child(sep()).child(toggle(
                "sw-dnscache-loop",
                tr::dnscache_loop(),
                tr::dnscache_loop_detail(),
                dns.prevent_dnscache_loop,
                |cfg, on| cfg.dns_and_leak.prevent_dnscache_loop = on,
                cx,
            ))
        })
        .child(sep())
        .child(toggle(
            "sw-bypass-lan-multicast",
            tr::bypass_lan_multicast(),
            tr::bypass_lan_multicast_detail(),
            dns.bypass_lan_multicast,
            |cfg, on| cfg.dns_and_leak.bypass_lan_multicast = on,
            cx,
        ))
        .child(sep())
        .child(
            v_flex()
                .gap_1p5()
                .child(
                    div()
                        .text_size(tokens::BODY)
                        .font_medium()
                        .text_color(cx.theme().foreground)
                        .child(tr::exempt_procs_title()),
                )
                .child(hint(tr::exempt_procs_detail(), cx))
                .child(
                    h_flex()
                        .when(app.compact, |row| row.flex_wrap())
                        .items_center()
                        .gap_2()
                        .child(div().flex_1().min_w(px(180.)).child(control::input(
                            &app.exempt_procs_input.entity(),
                            tr::exempt_procs_placeholder(),
                        )))
                        .when(exempt_dirty, |row| {
                            row.child(
                                Button::new("revert-exempt-procs")
                                    .ghost()
                                    .text_label(tr::discard())
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        app.exempt_procs_input.set_text(
                                            reset_exempt.clone(),
                                            window,
                                            cx,
                                        );
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(
                            Button::new("save-exempt-procs")
                                .text_label(tr::save())
                                .disabled(!exempt_dirty)
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    let submitted_raw = app.exempt_procs_input.text(cx);
                                    let parsed = parse_exempt_processes(&submitted_raw);
                                    let normalized = parsed.join(", ");
                                    let input = app.exempt_procs_input.entity();
                                    let weak_win = window.window_handle();
                                    app.change_config(
                                        tr::saved(),
                                        window,
                                        cx,
                                        move |cfg| {
                                            cfg.dns_and_leak.exempt_process_names = parsed.clone()
                                        },
                                        move |_, ok, cx| {
                                            if ok {
                                                let _ = weak_win.update(cx, |_, window, cx| {
                                                    input.update(cx, |state, cx| {
                                                        let composing = state
                                                            .marked_text_range(window, cx)
                                                            .is_some();
                                                        if should_normalize_exempt_input(
                                                            state.value().as_ref(),
                                                            &submitted_raw,
                                                            composing,
                                                        ) {
                                                            state.set_value(normalized, window, cx);
                                                        }
                                                    });
                                                });
                                            }
                                        },
                                    );
                                })),
                        ),
                ),
        )
        .child(hint(tr::dns_scope(), cx))
}

fn routing(
    adv: &AdvancedProtectionConfig,
    dns: &DnsAndLeakConfig,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let effective_ipv6 = if adv.dns_ip_leak_protection {
        dns.ipv6_policy
    } else if dns.ipv6_policy == Ipv6LeakPolicy::BlockIpv6WhenProxyIsV4 {
        Ipv6LeakPolicy::DualStack
    } else {
        dns.ipv6_policy
    };
    let sep = || horizontal_rule(cx);
    card(cx)
        .gap_2()
        .child(section_header(tr::udp_title(), tr::udp_summary(), None, cx))
        .child(sep())
        .child(dropdown(
            "udp-pol",
            tr::udp(),
            adv.udp_policy,
            [
                (UdpPolicy::FollowRules, tr::follow_rules()),
                (UdpPolicy::BypassUdp, tr::direct_only()),
                (UdpPolicy::ProxyUdpViaSocks5, tr::proxy_only()),
                (UdpPolicy::BlockQuic443OnRuleMatch, tr::disable_443()),
                (UdpPolicy::BlockAllUdpOnRuleMatch, tr::block_all()),
            ],
            |cfg, value| cfg.advanced_protection.udp_policy = value,
            cx,
        ))
        .child(hint(tr::udp_help(), cx))
        .child(sep())
        .child(dropdown(
            "quic-pol",
            tr::quic(),
            dns.quic_policy,
            [
                (QuicFallbackPolicy::FollowRules, tr::quic_allow()),
                (QuicFallbackPolicy::DirectUdp, tr::direct_only()),
                (QuicFallbackPolicy::ProxyOverSocks5Udp, tr::proxy_only()),
                (QuicFallbackPolicy::DropUdp443ToForceTcp, tr::drop_443()),
            ],
            |cfg, value| cfg.dns_and_leak.quic_policy = value,
            cx,
        ))
        .child(hint(tr::quic_help(), cx))
        .child(sep())
        .child(choices(
            "udp-idle",
            tr::idle(dns.udp_session_timeout_secs),
            dns.udp_session_timeout_secs,
            [
                (60, tr::sixty()),
                (180, tr::one_eighty()),
                (300, tr::three_hundred()),
            ],
            |cfg, value| cfg.dns_and_leak.udp_session_timeout_secs = value,
            cx,
        ))
        .child(hint(tr::idle_hint(), cx))
        .child(sep())
        .child(dropdown(
            "ipv6-pol",
            tr::ipv6(),
            effective_ipv6,
            [
                (Ipv6LeakPolicy::DualStack, tr::ipv6_policy_dual()),
                (
                    Ipv6LeakPolicy::BlockIpv6WhenProxyIsV4,
                    tr::ipv6_policy_block_v4(),
                ),
                (Ipv6LeakPolicy::DirectIpv6, tr::ipv6_policy_direct()),
            ],
            |cfg, value| {
                cfg.dns_and_leak.ipv6_policy = value;
                cfg.advanced_protection.dns_ip_leak_protection =
                    value == Ipv6LeakPolicy::BlockIpv6WhenProxyIsV4;
            },
            cx,
        ))
        .child(hint(tr::ipv6_detail(), cx))
        .child(sep())
        .child(choices(
            "flow-limit",
            tr::flow_limit(adv.max_concurrent_flows),
            adv.max_concurrent_flows,
            [
                (2048, tr::flows_2048()),
                (8192, tr::flows_8192()),
                (32768, tr::flows_32768()),
            ],
            |cfg, value| cfg.advanced_protection.max_concurrent_flows = value,
            cx,
        ))
        .child(hint(tr::flow_limit_hint(), cx))
        .child(sep())
        .child(toggle(
            "sw-handle-direct",
            tr::direct_details(),
            tr::direct_details_detail(),
            adv.handle_direct_connections,
            |cfg, on| cfg.advanced_protection.handle_direct_connections = on,
            cx,
        ))
}

fn should_normalize_exempt_input(current: &str, submitted: &str, has_ime_mark: bool) -> bool {
    let trimmed = current.trim();
    !has_ime_mark
        && !trimmed.ends_with([',', ';'])
        && parse_exempt_processes(current) == parse_exempt_processes(submitted)
}

#[cfg(test)]
mod tests {
    #[test]
    fn exempt_process_list_trims_splits_and_deduplicates() {
        assert_eq!(
            super::parse_exempt_processes(" clash , xray.exe; Clash\n\nsing-box "),
            vec!["clash", "xray.exe", "sing-box"]
        );
        assert!(super::parse_exempt_processes(" , ; \n ").is_empty());
    }

    #[test]
    fn repro_async_writeback_does_not_clobber_newer_edits_or_active_ime() {
        assert!(super::should_normalize_exempt_input(
            " clash , xray ",
            "clash, xray",
            false
        ));
        assert!(!super::should_normalize_exempt_input(
            "clash, xray, ",
            "clash, xray",
            false
        ));
        assert!(!super::should_normalize_exempt_input(
            "clash, xray, sing-box",
            "clash, xray",
            false
        ));
        assert!(!super::should_normalize_exempt_input(
            "clash, xray",
            "clash, xray",
            true
        ));
    }
}
