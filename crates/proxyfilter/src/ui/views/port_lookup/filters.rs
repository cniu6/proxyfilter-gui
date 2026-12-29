//! A single live search with optional protocol, endpoint and state filters.
use super::{state, tr};
use crate::i18n::common;
use crate::ui::components::hint;
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::segmented::segmented_wrap;
use crate::ui::ProxyFilterApp;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{h_flex, v_flex, Disableable, Selectable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::TransportProtocol;

pub(super) fn actions(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> (Button, Button) {
    let lookup = &app.port_lookup;
    let advanced = lookup.show_advanced;
    let refined = is_refined(lookup);
    let toggle = Button::new("lookup-expand")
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
        }));
    let clear = Button::new("port-clear-filters")
        .text_label(tr::clear_filters())
        .disabled(!refined && lookup.search.text(cx).is_empty())
        .on_click(cx.listener(|this, _, window, cx| {
            this.port_lookup.clear_filters_from_listener(window, cx);
            cx.notify();
        }));
    (toggle, clear)
}

pub(super) fn advanced(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Option<Div> {
    let lookup = &app.port_lookup;
    let error = lookup.filter_error();
    if !lookup.show_advanced && error.is_none() {
        return None;
    }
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
        (state::Direction::Both, tr::direction_both()),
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
    Some(
        v_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .when(lookup.show_advanced, |panel| {
                panel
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
                    .child(hint(tr::state_note(), cx))
            })
            .when_some(error, |view, why| view.child(hint(why, cx))),
    )
}

fn is_refined(lookup: &state::State) -> bool {
    lookup.direction != state::Direction::Both
        || lookup.family != state::Family::Both
        || lookup.state_filter.any()
        || !lookup.tcp
        || !lookup.udp
}

pub(super) fn selection(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    let lookup = &app.port_lookup;
    let visible = lookup.visible_rows(cx);
    let all_selected = !visible.is_empty() && {
        let sel = lookup.selected.borrow();
        visible.iter().all(|row| sel.contains(&row.id))
    };
    h_flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            Button::new("port-select-all")
                .text_label(if all_selected {
                    common::deselect_all()
                } else {
                    tr::select_all()
                })
                .disabled(visible.is_empty())
                .on_click(cx.listener(|this, _, _, cx| {
                    let rows = this.port_lookup.visible_rows(cx);
                    let mut selected = this.port_lookup.selected.borrow_mut();
                    let all_on =
                        !rows.is_empty() && rows.iter().all(|row| selected.contains(&row.id));
                    if all_on {
                        for row in rows.iter() {
                            selected.remove(&row.id);
                        }
                        let mut detail = this.port_lookup.detail.borrow_mut();
                        if detail.as_ref().is_some_and(|id| !selected.contains(id)) {
                            *detail = None;
                        }
                    } else {
                        for row in rows.iter() {
                            selected.insert(row.id.clone());
                        }
                    }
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
        .child(hint(
            tr::selected(app.port_lookup.selected.borrow().len()),
            cx,
        ))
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
