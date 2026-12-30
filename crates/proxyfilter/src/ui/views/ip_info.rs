//! Manual IP queries. Places adapt to the active language using local CLDR
//! country names, localized carriers, and one cached background lookup per language.
use crate::core::ip_info::{LookupState, NodeIps, Place};
use crate::i18n::ip_info as tr;
use crate::ui::views::ip_places;
use crate::ui::{
    components::{card, hint, horizontal_rule, section_header},
    fields::Field,
    tokens::BODY,
    widgets::control::{refresh_button, ControlExt},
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
use std::net::IpAddr;

pub(in crate::ui) struct State {
    input: Field,
}
impl State {
    pub(in crate::ui) fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            input: Field::new_no_space("", tr::input_placeholder, window, cx),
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
            card.child(horizontal_rule(cx))
                .child(result(state, app, cx))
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

fn compact_line(
    id: &'static str,
    label: &str,
    value: impl Into<String>,
    cx: &App,
) -> Stateful<Div> {
    let value = value.into();
    h_flex()
        .id(id)
        .role(Role::Label)
        .aria_value(format!("{label} · {value}"))
        .items_start()
        .gap_2()
        .flex_wrap()
        .text_size(BODY)
        .child(
            div()
                .w(px(92.))
                .text_color(cx.theme().muted_foreground)
                .child(label.to_owned()),
        )
        .child(div().flex_1().min_w(px(140.)).child(value))
}

fn join_fields(fields: &[Option<String>]) -> String {
    let joined = fields
        .iter()
        .flatten()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" · ");
    if joined.is_empty() {
        tr::result_unknown().into()
    } else {
        joined
    }
}

fn result(state: LookupState, app: &ProxyFilterApp, cx: &App) -> Div {
    let body = v_flex()
        .gap_1()
        .child(div().font_semibold().child(tr::section_result()));
    match state {
        LookupState::Found(result) => {
            let live = app.core.ip_place(result.ip);
            let pending = matches!(live, Place::Pending);
            let a = match live {
                Place::Known(fresh) => fresh,
                _ => result.attribution.clone(),
            };
            let code = a.country_code.or(result.attribution.country_code);
            let location = if pending {
                let mut parts = Vec::new();
                if let Some(country) = ip_places::country_value(&a) {
                    parts.push(country);
                }
                parts.push(tr::place_pending().into());
                parts.join(" · ")
            } else {
                let parts = ip_places::region_parts(&a);
                if parts.is_empty() {
                    tr::result_unknown().into()
                } else {
                    parts.join(" · ")
                }
            };
            let isp = a
                .isp
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(ip_places::carrier);
            let ip_row = h_flex()
                .id("ip")
                .role(Role::Label)
                .aria_value(format!("{} · {}", tr::result_ip(), result.ip))
                .items_center()
                .gap_2()
                .flex_wrap()
                .text_size(BODY)
                .child(
                    div()
                        .w(px(92.))
                        .text_color(cx.theme().muted_foreground)
                        .child(tr::result_ip()),
                )
                .child(
                    h_flex()
                        .flex_1()
                        .min_w(px(140.))
                        .items_center()
                        .gap_1p5()
                        .children(code.and_then(ip_places::flag))
                        .child(result.ip.to_string()),
                );
            body.child(ip_row)
                .child(compact_line("country", tr::result_country(), location, cx))
                .child(compact_line(
                    "isp",
                    tr::result_isp(),
                    join_fields(&[isp, a.asn]),
                    cx,
                ))
                .child(compact_line("source", tr::result_source(), a.provider, cx))
        }
        LookupState::Local(ip) => body
            .child(compact_line(
                "local-ip",
                tr::result_ip(),
                ip.to_string(),
                cx,
            ))
            .child(compact_line(
                "local-status",
                tr::col_status(),
                format!("{} · {}", tr::result_private(), tr::result_private_detail()),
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

fn own_card(
    id: &'static str,
    label: &'static str,
    value: String,
    detail: String,
    place: Option<Place>,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let place_text = place.as_ref().map(ip_places::text);
    let a11y = match &place_text {
        Some(p) => format!("{label} · {value} · {p}"),
        None => format!("{label} · {value} · {detail}"),
    };
    v_flex()
        .id(id)
        .role(Role::Group)
        .aria_label(a11y)
        .relative()
        .overflow_hidden()
        .flex_1()
        .min_w(px(240.))
        .rounded(px(6.))
        .bg(theme.secondary)
        .border_1()
        .border_color(theme.border)
        .p_3()
        .gap_2()
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(1.))
                .bg(cx.theme().border),
        )
        .child(div().text_size(BODY).font_semibold().child(label))
        .child(div().text_size(px(18.)).font_semibold().child(value))
        .map(|card| match &place {
            Some(place) => card.child(ip_places::line(place, cx)),
            None => card.child(hint(detail, cx)),
        })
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
    let body = card(cx).gap_2().child(section_header(
        tr::section_own(),
        tr::own_hint(),
        Some(button.into_any_element()),
        cx,
    ));
    let (v4_value, v4_detail) = own_family(ips.v4, ips.failed_v4, ips.running);
    let (v6_value, v6_detail) = own_family(ips.v6, ips.failed_v6, ips.running);
    let v4_place = (!ips.running)
        .then_some(ips.v4)
        .flatten()
        .map(|ip| app.core.ip_place(ip));
    let v6_place = (!ips.running)
        .then_some(ips.v6)
        .flatten()
        .map(|ip| app.core.ip_place(ip));
    body.child(
        h_flex()
            .gap_2()
            .flex_wrap()
            .child(own_card(
                "public-v4",
                "IPv4",
                v4_value,
                v4_detail,
                v4_place,
                cx,
            ))
            .child(own_card(
                "public-v6",
                "IPv6",
                v6_value,
                v6_detail,
                v6_place,
                cx,
            )),
    )
}

fn own_family(
    ip: Option<std::net::IpAddr>,
    problem: Option<crate::problem::Problem>,
    running: bool,
) -> (String, String) {
    if running {
        return (tr::state_running().into(), String::new());
    }
    match (ip, problem) {
        (Some(ip), _) => (ip.to_string(), tr::state_checked().into()),
        (None, Some(p)) => ("—".into(), tr::status_failed(p.text(), p.code())),
        (None, None) => ("—".into(), tr::state_idle().into()),
    }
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
    // Every node, then every chain: its id, name, kind and the node this
    // machine connects to.
    let entries: Vec<_> = cfg
        .proxies
        .iter()
        .map(|n| {
            (
                n.id.clone(),
                n.name.clone(),
                n.protocol.label().to_owned(),
                Some(n.id.clone()),
            )
        })
        .chain(cfg.proxy_chains.iter().map(|c| {
            (
                c.id.clone(),
                c.name.clone(),
                crate::i18n::chains::type_label(c.hops.len()),
                c.hops.first().cloned(),
            )
        }))
        .collect();
    let busy = entries.iter().any(|(id, ..)| app.core.node_ips(id).running);
    let refresh = refresh_button(
        "ip-info-refresh-all-spin",
        Button::new("ip-info-refresh-all")
            .text_label(tr::refresh_exits())
            .icon(AssetIcon::RefreshCw)
            .disabled(busy || entries.is_empty()),
        cx.listener(|this, _, _, cx| {
            match this.core.refresh_node_ips(&[]) {
                Ok(count) => this.message(tr::batch_queued(count)),
                Err(err) => this.problem(&err),
            }
            cx.notify();
        }),
        AssetIcon::RefreshCw,
        busy,
        cx,
    );
    let body = card(cx).gap_2().child(section_header(
        tr::section_nodes(),
        tr::nodes_hint(),
        Some(refresh),
        cx,
    ));
    if entries.is_empty() {
        return body.child(hint(tr::no_nodes(), cx));
    }
    let mut list = v_flex()
        .id("ip-nodes")
        .max_h(px(340.))
        .overflow_y_scroll()
        .gap_1();
    for (id, name, kind, entry) in entries {
        let ips = app.core.node_ips(&id);
        let (v4, v6) = entry
            .map(|entry| app.core.node_server_ips(&entry))
            .unwrap_or_default();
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
        // Where the server and the exit are, one line for each.
        let shown_exit = (!ips.running && !ips.failed)
            .then(|| ips.v4.map(IpAddr::V4).or(ips.v6.map(IpAddr::V6)))
            .flatten();
        let places: Vec<_> = [v4.map(IpAddr::V4).or(v6.map(IpAddr::V6)), shown_exit]
            .into_iter()
            .flatten()
            .map(|ip| (ip, app.core.ip_place(ip)))
            .collect();
        let label = format!("{} · {} · {}", name, kind, tr::server_ip(server));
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
                        .child(hint(status, cx))
                        .children(places.iter().map(|(ip, place)| {
                            h_flex()
                                .gap_2()
                                .child(hint(ip.to_string(), cx))
                                .child(ip_places::line(place, cx))
                        })),
                )
                .child(refresh_button(
                    format!("ip-node-{id}-spin"),
                    Button::new(format!("ip-node-{id}"))
                        .icon(AssetIcon::RefreshCw)
                        .text_label(tr::refresh_one())
                        .disabled(ips.running)
                        .accessibility_label(format!("{} · {}", tr::refresh_one(), name)),
                    cx.listener(move |this, _, _, cx| {
                        if let Err(err) = this.core.refresh_node_ips(std::slice::from_ref(&id)) {
                            this.problem(&err);
                        }
                        cx.notify();
                    }),
                    AssetIcon::RefreshCw,
                    ips.running,
                    cx,
                )),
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
