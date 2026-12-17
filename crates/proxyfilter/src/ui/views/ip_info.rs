//! Manual IP queries. Neither a render nor switching the language starts a lookup.
use crate::core::ip_info::{LookupState, NodeIps};
use crate::i18n::ip_info as tr;
use crate::ui::{
    components::{card, hint, horizontal_rule, section_header},
    fields::Field,
    tokens::BODY,
    widgets::control::ControlExt,
    ProxyFilterApp,
};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, Disableable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

pub(in crate::ui) struct State {
    input: Field,
}
impl State {
    pub(in crate::ui) fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            input: Field::new("", tr::input_placeholder, window, cx),
        }
    }
    pub(in crate::ui) fn refresh(&self, window: &mut Window, cx: &mut App) {
        self.input.refresh(window, cx);
    }
}

pub(in crate::ui) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let state = app.core.ip_lookup();
    let busy = matches!(state, LookupState::Running);
    let query = card(cx)
        .gap_2()
        .child(section_header(
            tr::section_lookup(),
            tr::lookup_hint(),
            None,
            cx,
        ))
        .child(
            h_flex()
                .items_end()
                .gap_2()
                .flex_wrap()
                .child(
                    app.ip_info
                        .input
                        .render(tr::result_ip(), cx)
                        .min_w(px(220.)),
                )
                .child(
                    Button::new("ip-info-lookup")
                        .primary()
                        .icon(AssetIcon::Search)
                        .text_label(if busy {
                            tr::lookup_busy()
                        } else {
                            tr::lookup_button()
                        })
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let raw = this.ip_info.input.text(cx);
                            if let Err(err) = this.core.lookup_ip(&raw) {
                                this.problem(&err);
                            }
                            cx.notify();
                        })),
                ),
        )
        .child(hint(tr::privacy_notice(), cx))
        .when(!matches!(state, LookupState::Idle), |card| {
            card.child(horizontal_rule(cx)).child(result(state, cx))
        });
    v_flex()
        .w_full()
        .gap_3()
        .child(query)
        .child(own(app, cx))
        .child(nodes(app, cx))
}

fn line(id: &'static str, label: &str, value: impl Into<String>, cx: &App) -> Stateful<Div> {
    let value = value.into();
    h_flex()
        .id(id)
        .role(Role::Label)
        .aria_value(format!("{label} · {value}"))
        .items_start()
        .gap_3()
        .flex_wrap()
        .text_size(BODY)
        .child(
            div()
                .w(px(125.))
                .text_color(cx.theme().muted_foreground)
                .child(label.to_owned()),
        )
        .child(div().flex_1().min_w(px(155.)).child(value))
}

fn result(state: LookupState, cx: &App) -> Div {
    let mut body = v_flex()
        .gap_1()
        .child(div().font_semibold().child(tr::section_result()));
    match state {
        LookupState::Found(result) => {
            let a = result.attribution;
            body = body.child(line("ip", tr::result_ip(), result.ip.to_string(), cx));
            for (id, label, field) in [
                ("country", tr::result_country(), a.country),
                ("region", tr::result_region(), a.region),
                ("city", tr::result_city(), a.city),
                ("isp", tr::result_isp(), a.isp),
                ("asn", tr::result_asn(), a.asn),
            ] {
                body = body.child(line(
                    id,
                    label,
                    field.as_deref().unwrap_or_else(|| tr::result_unknown()),
                    cx,
                ));
            }
            body.child(line(
                "provider",
                tr::result_source(),
                tr::provider_tip(a.provider),
                cx,
            ))
        }
        LookupState::Local(ip) => body
            .child(line("local-ip", tr::result_ip(), ip.to_string(), cx))
            .child(line(
                "local-status",
                tr::result_private(),
                tr::result_private_detail(),
                cx,
            )),
        LookupState::Failed(p) => body.child(line(
            "ip-error",
            tr::col_status(),
            tr::status_failed(p.text(), p.code()),
            cx,
        )),
        LookupState::Running => body.child(hint(tr::lookup_busy(), cx)),
        LookupState::Idle => body,
    }
}

fn own(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    let ips = app.core.own_ips();
    let button = Button::new("ip-info-own")
        .icon(AssetIcon::Globe)
        .text_label(if ips.running {
            tr::refresh_exits_busy()
        } else {
            tr::own_button()
        })
        .disabled(ips.running)
        .on_click(cx.listener(|this, _, _, cx| {
            if let Err(err) = this.core.refresh_own_ips() {
                this.problem(&err);
            }
            cx.notify();
        }));
    let mut body = card(cx).gap_2().child(section_header(
        tr::section_own(),
        tr::own_hint(),
        Some(button.into_any_element()),
        cx,
    ));
    for (id, label, value, err) in [
        ("public-v4", "IPv4", ips.v4, ips.failed_v4),
        ("public-v6", "IPv6", ips.v6, ips.failed_v6),
    ] {
        let value = if ips.running {
            tr::state_running().to_owned()
        } else if let Some(ip) = value {
            ip.to_string()
        } else if let Some(p) = err {
            tr::status_failed(p.text(), p.code())
        } else {
            tr::state_idle().into()
        };
        body = body.child(line(id, label, value, cx));
    }
    body
}

fn exit_text(ips: NodeIps) -> String {
    if ips.running {
        return tr::state_running().into();
    }
    if ips.failed {
        return tr::err_node_no_exit().into();
    }
    match (ips.v4, ips.v6) {
        (Some(a), Some(b)) => format!("{a} · {b}"),
        (Some(a), None) => format!("{a} · {}", tr::exit_v4_only()),
        (None, Some(b)) => format!("{b} · {}", tr::exit_v6_only()),
        _ => tr::state_idle().into(),
    }
}

fn nodes(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    let cfg = app.core.config.read();
    let busy = cfg.proxies.iter().any(|n| app.core.node_ips(&n.id).running);
    let refresh = Button::new("ip-info-refresh-all")
        .text_label(tr::refresh_exits())
        .icon(AssetIcon::RefreshCw)
        .disabled(busy || cfg.proxies.is_empty())
        .on_click(cx.listener(|this, _, _, cx| {
            match this.core.refresh_node_ips(&[]) {
                Ok(count) => this.message(tr::batch_queued(count)),
                Err(err) => this.problem(&err),
            }
            cx.notify();
        }));
    let body = card(cx).gap_2().child(section_header(
        tr::section_nodes(),
        tr::nodes_hint(),
        Some(refresh.into_any_element()),
        cx,
    ));
    if cfg.proxies.is_empty() {
        return body.child(hint(tr::no_nodes(), cx));
    }
    let mut list = v_flex()
        .id("ip-nodes")
        .max_h(px(340.))
        .overflow_y_scroll()
        .gap_1();
    for node in &cfg.proxies {
        let id = node.id.clone();
        let ips = app.core.node_ips(&id);
        let (v4, v6) = app.core.node_server_ips(&id);
        let mut server = [v4.map(|a| a.to_string()), v6.map(|a| a.to_string())]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        if server.is_empty() {
            server = tr::state_idle().to_owned();
        }
        let status = app
            .core
            .node_ip_problem(&id)
            .map(|p| tr::status_failed(p.text(), p.code()))
            .unwrap_or_else(|| exit_text(ips));
        let label = format!(
            "{} · {} · {}",
            node.name,
            node.protocol.label(),
            tr::server_ip(server)
        );
        list = list.child(
            h_flex()
                .id(SharedString::from(format!("ip-row-{id}")))
                .role(Role::Group)
                .aria_label(format!("{label} · {status}"))
                .items_center()
                .gap_2()
                .py_1()
                .flex_shrink_0()
                .child(
                    v_flex()
                        .gap_1()
                        .flex_1()
                        .min_w_0()
                        .child(div().font_medium().child(label))
                        .child(hint(status, cx)),
                )
                .child(
                    Button::new(format!("ip-node-{id}"))
                        .icon(AssetIcon::RefreshCw)
                        .text_label(tr::refresh_one())
                        .disabled(ips.running)
                        .accessibility_label(format!("{} · {}", tr::refresh_one(), node.name))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Err(err) = this.core.refresh_node_ips(std::slice::from_ref(&id))
                            {
                                this.problem(&err);
                            }
                            cx.notify();
                        })),
                ),
        );
    }
    body.child(list)
}

#[cfg(test)]
mod tests {
    use super::{exit_text, NodeIps};
    #[test]
    fn partial_egress_does_not_conflate_families() {
        let ips = NodeIps {
            v4: Some("203.0.113.7".parse().unwrap()),
            ..Default::default()
        };
        assert!(exit_text(ips).contains("203.0.113.7"));
        assert!(exit_text(ips).contains("IPv4"));
        assert!(!exit_text(ips).contains("IPv6"));
    }
}
