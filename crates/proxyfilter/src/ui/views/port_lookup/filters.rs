//! Structured filter form: protocol multi-select, side, address family,
//! exact/range port, program, PID and free-text row filter. Every control
//! writes structured state through a listener, so changing a language never
//! changes what the filter means.
use super::{state, tr};
use crate::i18n::common;
use crate::ui::components::{card, hint};
use crate::ui::fields;
use crate::ui::widgets::control::{search_input, ControlExt};
use crate::ui::widgets::segmented::segmented_wrap;
use crate::ui::ProxyFilterApp;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{h_flex, v_flex, Disableable, Selectable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::TransportProtocol;

pub(in crate::ui) fn form(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    let lookup = &app.port_lookup;
    let protocol_chips = h_flex()
        .flex_wrap()
        .gap_1p5()
        .child(choice(
            "port-proto-tcp",
            common::transport(TransportProtocol::Tcp),
            lookup.tcp,
            cx.listener(|this, _, _, cx| {
                this.port_lookup.tcp = !this.port_lookup.tcp;
                cx.notify();
            }),
        ))
        .child(choice(
            "port-proto-udp",
            common::transport(TransportProtocol::Udp),
            lookup.udp,
            cx.listener(|this, _, _, cx| {
                this.port_lookup.udp = !this.port_lookup.udp;
                cx.notify();
            }),
        ));
    let directions = [
        (state::Direction::Local, tr::direction_local()),
        (state::Direction::Remote, tr::direction_remote()),
    ];
    let families = [
        (state::Family::Both, state::Family::Both.label()),
        (state::Family::V4, state::Family::V4.label()),
        (state::Family::V6, state::Family::V6.label()),
    ];
    let states = [
        (0usize, tr::state_listen()),
        (1, tr::state_established()),
        (2, tr::state_active()),
        (3, tr::state_udp()),
    ];
    let state_chips =
        states
            .into_iter()
            .fold(h_flex().gap_1p5().flex_wrap(), |row, (ix, label)| {
                let selected = match ix {
                    0 => lookup.state_filter.listen,
                    1 => lookup.state_filter.established,
                    2 => lookup.state_filter.active,
                    _ => lookup.state_filter.udp,
                };
                row.child(choice(
                    ("port-state", ix),
                    label,
                    selected,
                    cx.listener(move |this, _, _, cx| {
                        let filter = &mut this.port_lookup.state_filter;
                        match ix {
                            0 => filter.listen = !filter.listen,
                            1 => filter.established = !filter.established,
                            2 => filter.active = !filter.active,
                            _ => filter.udp = !filter.udp,
                        }
                        cx.notify();
                    }),
                ))
            });
    let error = lookup
        .query(cx, proxyfilter_engine::connections::StateQuery::Any)
        .err();
    let advanced = lookup.show_advanced;
    let refined = lookup.direction != state::Direction::Local
        || lookup.family != state::Family::Both
        || lookup.state_filter.any()
        || !lookup.address.text(cx).is_empty()
        || !lookup.tcp
        || !lookup.udp
        || !lookup.search.text(cx).is_empty();
    let mut panel = card(cx).flex_shrink_0().gap_2().child(
        h_flex()
            .flex_wrap()
            .items_end()
            .gap_2()
            .child(field(
                tr::port_range(),
                &lookup.port,
                tr::port_placeholder(),
                px(100.),
                cx,
            ))
            .child(field(
                tr::range_end(),
                &lookup.port_end,
                tr::port_end_placeholder(),
                px(120.),
                cx,
            ))
            .child(field(
                tr::query_process(),
                &lookup.process,
                tr::process_placeholder(),
                px(160.),
                cx,
            ))
            .child(field(
                tr::query_pid(),
                &lookup.pid,
                tr::pid_placeholder(),
                px(100.),
                cx,
            ))
            .child(
                Button::new("lookup-expand")
                    .text_label(if advanced {
                        tr::collapse()
                    } else if refined {
                        tr::active_filters()
                    } else {
                        tr::advanced()
                    })
                    .selected(advanced)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.port_lookup.show_advanced = !this.port_lookup.show_advanced;
                        cx.notify();
                    })),
            ),
    );
    if advanced {
        panel = panel
            .child(
                h_flex()
                    .flex_wrap()
                    .items_end()
                    .gap_2()
                    .child(group(tr::query_protocol(), protocol_chips, cx))
                    .child(
                        v_flex()
                            .gap_1()
                            .child(hint(tr::query_direction(), cx))
                            .child(segmented_wrap(
                                "port-direction",
                                &directions,
                                lookup.direction,
                                |this, value, _, _| this.port_lookup.direction = value,
                                cx,
                            )),
                    )
                    .child(v_flex().gap_1().child(hint(tr::query_family(), cx)).child(
                        segmented_wrap(
                            "port-family",
                            &families,
                            lookup.family,
                            |this, value, _, _| this.port_lookup.family = value,
                            cx,
                        ),
                    ))
                    .child(group(tr::query_states(), state_chips, cx)),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .items_end()
                    .gap_2()
                    .child(field(
                        tr::query_address(),
                        &lookup.address,
                        tr::address_placeholder(),
                        px(180.),
                        cx,
                    ))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(200.))
                            .gap_1()
                            .child(hint(tr::search_placeholder(), cx))
                            .child(search_input(
                                &lookup.search.entity(),
                                tr::search_placeholder(),
                            )),
                    ),
            )
            .child(hint(tr::state_note(), cx));
    }
    panel
        .child(hint(tr::port_hint(), cx))
        .when(advanced, |p| {
            p.child(hint(tr::process_hint(), cx))
                .child(hint(tr::pid_hint(), cx))
        })
        .when_some(error, |view, why| view.child(hint(why, cx)))
        .child(
            h_flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    Button::new("port-select-all")
                        .text_label(tr::select_all())
                        .on_click(cx.listener(|this, _, _, cx| {
                            let rows = this.port_lookup.visible_rows(cx);
                            *this.port_lookup.selected.borrow_mut() =
                                rows.into_iter().map(|row| row.id).collect();
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("port-clear-selection")
                        .text_label(tr::clear_selected())
                        .disabled(lookup.selected.borrow().is_empty())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.port_lookup.selected.borrow_mut().clear();
                            *this.port_lookup.detail.borrow_mut() = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("port-clear-filters")
                        .text_label(tr::clear_filters())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.port_lookup.clear_filters_from_listener(window, cx);
                            cx.notify();
                        })),
                )
                .child(hint(
                    tr::selected(app.port_lookup.selected.borrow().len()),
                    cx,
                )),
        )
}

fn group(title: &'static str, body: Div, cx: &Context<ProxyFilterApp>) -> Div {
    v_flex()
        .min_w(px(180.))
        .gap_1()
        .child(hint(title, cx))
        .child(body)
}

fn choice(
    id: impl Into<ElementId>,
    label: &'static str,
    checked: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    Button::new(id)
        .text_label(label)
        .selected(checked)
        .when(checked, |b| b.primary())
        .on_click(on_click)
}

fn field(
    title: &'static str,
    entity: &fields::Field,
    placeholder: &'static str,
    width: Pixels,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    v_flex()
        .w(width)
        .min_w_0()
        .gap_1()
        .when(!title.is_empty(), |col| col.child(hint(title, cx)))
        .child(crate::ui::widgets::control::input(
            &entity.entity(),
            placeholder,
        ))
}
