//! Opt-in, pure-RAM connection history view: off by default, auto-sweeps
//! expired records by TTL, evicts oldest entries at the memory/count cap,
//! supports fast `|`-separated search via the titlebar input and one-click clear.
use super::{display, tr, ConnStateFilter};
use crate::format::format_bytes;
use crate::i18n::{common, logs as copy_tr};
use crate::ui::components::{card, hint, section_header};
use crate::ui::palette;
use crate::ui::tokens::{CAPTION, ROW_RADIUS};
use crate::ui::widgets::control::{self, ControlExt};
use crate::ui::widgets::segmented::segmented_wrap;
use crate::ui::{tokens, ProtoFilter, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    scroll::ScrollableElement,
    switch::Switch,
    tag::Tag,
    theme::ActiveTheme,
    v_flex, Disableable, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::telemetry::CONN_HISTORY_TTL_CHOICES;
use proxyfilter_core::{ConnectionState, TransportProtocol};
use std::rc::Rc;

const RENDER_LIMIT: usize = 2_000;
const ROW_H: Pixels = px(24.);

fn ttl_label(secs: u64) -> String {
    tr::history_ttl_minutes((secs / 60).max(1))
}

fn history_state_filter(filter: ConnStateFilter) -> ConnStateFilter {
    match filter {
        ConnStateFilter::Active => ConnStateFilter::All,
        other => other,
    }
}

fn history_proto_filter(filter: ProtoFilter) -> ProtoFilter {
    match filter {
        ProtoFilter::Quic => ProtoFilter::All,
        other => other,
    }
}

fn state_arg(filter: ConnStateFilter) -> Option<ConnectionState> {
    match history_state_filter(filter) {
        ConnStateFilter::All | ConnStateFilter::Active => None,
        ConnStateFilter::Closed => Some(ConnectionState::Closed),
        ConnStateFilter::Blocked => Some(ConnectionState::Blocked),
        ConnStateFilter::Error => Some(ConnectionState::Error),
    }
}

fn proto_arg(filter: ProtoFilter) -> Option<TransportProtocol> {
    match history_proto_filter(filter) {
        ProtoFilter::All | ProtoFilter::Quic => None,
        ProtoFilter::Tcp => Some(TransportProtocol::Tcp),
        ProtoFilter::Udp => Some(TransportProtocol::Udp),
    }
}

pub(super) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> AnyElement {
    let query = app.conn_search.text(cx);
    let ring = app.core.telemetry.conn_history();
    let state_filter = history_state_filter(app.conn_state_filter);
    let proto_filter = history_proto_filter(app.proto_filter);
    let snap = ring.snapshot(
        &query,
        state_arg(state_filter),
        proto_arg(proto_filter),
        RENDER_LIMIT,
    );
    let names = super::proxy_names(app);
    let lines: Rc<Vec<String>> = Rc::new(
        snap.entries
            .iter()
            .map(|row| display::log_line(row, &names))
            .collect(),
    );
    let copy_text = lines.join("\n");
    let theme = cx.theme();

    let mut summary = tr::history_summary(
        format_bytes(snap.used_bytes as u64),
        format_bytes(snap.max_bytes as u64),
        snap.total_stored,
    );
    if snap.evicted_count > 0 {
        summary = format!("{} · {}", summary, tr::history_evicted(snap.evicted_count));
    }

    let record_switch = h_flex()
        .items_center()
        .gap_1p5()
        .child(
            Switch::new("conn-history-record")
                .accessibility_label(tr::history_record())
                .checked(snap.recording)
                .on_change(cx.listener(|this, on: &bool, _, cx| {
                    this.core.telemetry.conn_history().set_recording(*on);
                    cx.notify();
                })),
        )
        .child(
            div()
                .text_size(CAPTION)
                .text_color(if snap.recording {
                    theme.foreground
                } else {
                    theme.muted_foreground
                })
                .child(tr::history_record()),
        );

    let weak = cx.entity().downgrade();
    let ttl_picker = control::picker("conn-history-ttl")
        .text_label(ttl_label(snap.ttl_secs))
        .tooltip(tr::history_ttl_hint())
        .picker_menu(move |menu, _, _| {
            CONN_HISTORY_TTL_CHOICES
                .into_iter()
                .fold(menu, |menu, secs| {
                    let weak = weak.clone();
                    menu.item(
                        control::menu_item(ttl_label(secs))
                            .checked(snap.ttl_secs == secs)
                            .on_click(move |_, _, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    this.core.telemetry.conn_history().set_ttl_secs(secs);
                                    cx.notify();
                                });
                            }),
                    )
                })
        });

    let copy = Button::new("conn-history-copy")
        .icon(AssetIcon::Copy)
        .text_label(copy_tr::copy_all())
        .disabled(lines.is_empty())
        .on_click(cx.listener(move |this, _, _, cx| this.copy_redacted(&copy_text, cx)));

    let clear = Button::new("conn-history-clear")
        .danger()
        .icon(AssetIcon::Trash)
        .text_label(tr::history_clear())
        .disabled(snap.total_stored == 0)
        .on_click(cx.listener(|this, _, _, cx| {
            this.core.telemetry.conn_history().clear();
            this.conn_view
                .history_scroll
                .scroll_to_item(0, ScrollStrategy::Top);
            cx.notify();
        }));

    let ram_tag = Tag::custom(
        theme.info.opacity(0.14),
        theme.foreground,
        theme.info.opacity(0.5),
    )
    .small()
    .child(tr::history_ram_only());

    let controls = h_flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(ram_tag)
        .child(record_switch)
        .child(ttl_picker)
        .child(copy)
        .child(clear)
        .into_any_element();

    let filters = h_flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(segmented_wrap(
            "conn-history-state",
            &[
                (ConnStateFilter::All, tr::status_all()),
                (ConnStateFilter::Closed, tr::closed()),
                (ConnStateFilter::Blocked, tr::blocked()),
                (ConnStateFilter::Error, tr::failed()),
            ],
            state_filter,
            |this, state, _, cx| {
                this.conn_state_filter = state;
                this.relist_connections(cx);
            },
            cx,
        ))
        .child(segmented_wrap(
            "conn-history-proto",
            &[
                (ProtoFilter::All, common::all()),
                (ProtoFilter::Tcp, common::transport(TransportProtocol::Tcp)),
                (ProtoFilter::Udp, common::transport(TransportProtocol::Udp)),
            ],
            proto_filter,
            |this, proto, _, cx| {
                this.proto_filter = proto;
                this.relist_connections(cx);
            },
            cx,
        ))
        .child(hint(tr::history_search_hint(), cx));

    let body: AnyElement = if lines.is_empty() {
        let msg = if !snap.recording && snap.total_stored == 0 {
            tr::history_off_empty()
        } else if snap.total_stored == 0 {
            tr::history_waiting()
        } else {
            tr::no_matches()
        };
        let mut empty = v_flex()
            .flex_1()
            .min_h(px(140.))
            .w_full()
            .items_center()
            .justify_center()
            .gap_2()
            .rounded(ROW_RADIUS)
            .bg(palette::track(cx))
            .border_1()
            .border_color(theme.border)
            .p_4()
            .child(hint(msg, cx));
        if !snap.recording && snap.total_stored == 0 {
            empty = empty.child(
                Button::new("conn-history-enable")
                    .primary()
                    .text_label(tr::history_enable())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.core.telemetry.conn_history().set_recording(true);
                        cx.notify();
                    })),
            );
        }
        empty.into_any_element()
    } else {
        let total = lines.len();
        let list_lines = lines.clone();
        let list = uniform_list(
            "conn-history-list",
            total,
            cx.processor(move |_this, range: std::ops::Range<usize>, _, cx| {
                let theme = cx.theme();
                range
                    .filter_map(|ix| list_lines.get(ix).map(|line| (ix, line)))
                    .map(|(ix, line)| {
                        div()
                            .id(("conn-history-row", ix))
                            .h(ROW_H)
                            .w_full()
                            .px_2p5()
                            .flex()
                            .items_center()
                            .truncate()
                            .text_size(CAPTION)
                            .text_color(theme.foreground)
                            .when(ix % 2 == 1, |r| r.bg(theme.foreground.opacity(0.025)))
                            .child(line.clone())
                            .into_any_element()
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&app.conn_view.history_scroll)
        .size_full();
        div()
            .relative()
            .flex_1()
            .min_h(px(140.))
            .w_full()
            .rounded(ROW_RADIUS)
            .bg(palette::track(cx))
            .border_1()
            .border_color(theme.border)
            .overflow_hidden()
            .child(list)
            .vertical_scrollbar(&app.conn_view.history_scroll)
            .into_any_element()
    };

    card(cx)
        .flex_1()
        .min_h_0()
        .when(!app.tables_fill(), |c| {
            c.flex_none().h(tokens::SCROLLED_TABLE_H)
        })
        .child(section_header(tr::history(), summary, Some(controls), cx))
        .child(filters)
        .child(body)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{history_proto_filter, history_state_filter, proto_arg, state_arg};
    use crate::ui::views::connections::ConnStateFilter;
    use crate::ui::ProtoFilter;
    use proxyfilter_core::{ConnectionState, TransportProtocol};

    #[test]
    fn unsupported_filters_map_to_all_on_history_page() {
        assert_eq!(
            history_state_filter(ConnStateFilter::Active),
            ConnStateFilter::All
        );
        assert_eq!(state_arg(ConnStateFilter::Active), None);
        assert_eq!(
            state_arg(ConnStateFilter::Closed),
            Some(ConnectionState::Closed)
        );
        assert_eq!(history_proto_filter(ProtoFilter::Quic), ProtoFilter::All);
        assert_eq!(proto_arg(ProtoFilter::Quic), None);
        assert_eq!(proto_arg(ProtoFilter::Tcp), Some(TransportProtocol::Tcp));
    }
}
