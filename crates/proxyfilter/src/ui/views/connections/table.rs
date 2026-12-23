//! The connections table on `widgets::dense_table`: one compact layout,
//! sortable headers, virtual rows and a detail panel for the selected row.
//! `line`, `flexible`, `fixed` and `clipped` stay public for the rule
//! editor's "pick from recent connections" lists.
use super::{common, display, tr, visible, ConnSort};
use crate::format::format_bytes;
use crate::ui::app_icons;
use crate::ui::palette;
use crate::ui::tokens::{BODY, CAPTION, CARD_RADIUS, SIDE_PANEL_W, TABLE_TEXT};
use crate::ui::widgets::dense_table::{self as dt, Col};
use crate::ui::widgets::pill::semantic_badge;
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{
    h_flex, menu::ContextMenuExt, theme::ActiveTheme, v_flex, Icon, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{ConnectionRecord, ConnectionState, TransportProtocol};

const COLS: [Col; 8] = [
    Col::grow_by(140., 1.),
    Col::grow_by(104., 1.5),
    Col::fixed(66.),
    Col::grow_by(124., 1.4),
    Col::fixed(78.),
    Col::fixed(76.).end(),
    Col::fixed(76.).end(),
    Col::fixed(78.).end(),
];

/// Five narrower columns for a small window; byte counts and lifetime move
/// to the details.
const COMPACT: [Col; 5] = [
    Col::grow_by(112., 1.),
    Col::grow_by(96., 1.4),
    Col::fixed(60.),
    Col::grow_by(104., 1.3),
    Col::fixed(78.),
];

pub(super) fn columns(compact: bool) -> &'static [Col] {
    if compact {
        &COMPACT
    } else {
        &COLS
    }
}

pub(super) fn header(
    sort: ConnSort,
    desc: bool,
    compact: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let layout = columns(compact);
    let columns = [
        (ConnSort::App, tr::app()),
        (ConnSort::Target, tr::target()),
        (ConnSort::Protocol, tr::col_protocol()),
        (ConnSort::Rule, tr::action_rule()),
        (ConnSort::State, tr::col_state()),
        (ConnSort::DownBytes, tr::col_down()),
        (ConnSort::UpBytes, tr::col_up()),
        (ConnSort::Duration, tr::col_duration()),
    ];
    let labels = columns
        .into_iter()
        .take(layout.len())
        .enumerate()
        .map(|(ix, (col_sort, text))| {
            dt::sort_label(
                ("conn-sort", ix),
                text,
                sort == col_sort,
                desc,
                cx.listener(move |this, _, _, cx| {
                    this.set_conn_sort(col_sort);
                    cx.notify();
                }),
                cx,
            )
        })
        .collect();
    dt::header(layout, labels, cx)
}

pub(super) fn body(
    count: usize,
    scroll: &UniformListScrollHandle,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    dt::body("conn-rows", count, scroll, cx, |this, range, _, cx| {
        let rows = visible(this, cx);
        let names = super::proxy_names(this);
        range
            .filter_map(|ix| rows.get(ix).copied())
            .map(|row| {
                let selected = this.conn_batch.is_selected(row.id);
                record(row, selected, this.compact, &names, cx)
            })
            .collect()
    })
}

fn record(
    row: &ConnectionRecord,
    selected: bool,
    compact: bool,
    names: &display::ProxyNames,
    cx: &Context<ProxyFilterApp>,
) -> AnyElement {
    let theme = cx.theme();
    let id = row.id;
    let action = display::action_named(row, names);
    let cells: [AnyElement; 8] = [
        h_flex()
            .min_w_0()
            .items_center()
            .gap_1p5()
            .child(tick_box(selected, cx))
            .child(app_icons::app_icon(
                &row.process_path,
                &row.process_name,
                16.,
                cx,
            ))
            // The name keeps most of the cell; the PID gives way first.
            .child(
                clipped(display::process_name(row).to_owned())
                    .flex_shrink_0()
                    .max_w(relative(0.7))
                    .font_medium(),
            )
            .when(row.pid != 0, |cell| {
                cell.child(dt::muted(format!("#{}", row.pid), cx))
            })
            .into_any_element(),
        endpoint_cell(&display::endpoint(&row.dst_host, row.dst_port)).into_any_element(),
        proto_badge(row.protocol, cx).into_any_element(),
        h_flex()
            .min_w_0()
            .items_center()
            .gap_1()
            .child(div().flex_shrink_0().child(action.clone()))
            .child(dt::muted(format!("· {}", display::rule(row)), cx))
            .into_any_element(),
        state_badge(row.state, cx).into_any_element(),
        div().child(format_bytes(row.down_bytes)).into_any_element(),
        div()
            .text_color(theme.muted_foreground)
            .child(format_bytes(row.up_bytes))
            .into_any_element(),
        div()
            .text_color(theme.muted_foreground)
            .child(display::elapsed(row.lifetime_ms))
            .into_any_element(),
    ];
    let mut line = dt::row(("conn-row", id), selected, false, cx)
        .tab_index(0)
        .role(Role::CheckBox)
        .aria_label(format!(
            "{} · {} · {} · {} · {} · ↓ {} · ↑ {}",
            display::process_name(row),
            display::endpoint(&row.dst_host, row.dst_port),
            common::transport(row.protocol),
            action,
            display::state_label(row.state),
            format_bytes(row.down_bytes),
            format_bytes(row.up_bytes)
        ))
        .aria_toggled(if selected {
            Toggled::True
        } else {
            Toggled::False
        })
        .focus_visible(|style| style.border_1().border_color(theme.primary))
        .cursor_pointer()
        .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
            let ordered = super::batch_bar::visible_ids(this, cx);
            this.conn_batch
                .toggle(id, event.modifiers().shift, &ordered);
            this.conn_selected = this.conn_batch.is_selected(id).then_some(id);
            this.sync_conn_hold();
            cx.notify();
        }))
        // Ticking the row holds the live list still while its menu is open.
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, _, _, cx| {
                if !this.conn_batch.is_selected(id) {
                    let ordered = super::batch_bar::visible_ids(this, cx);
                    this.conn_batch.toggle(id, false, &ordered);
                    this.sync_conn_hold();
                    cx.notify();
                }
            }),
        );
    for (col, cell) in columns(compact).iter().zip(cells) {
        line = line.child(dt::cell(*col).child(cell));
    }
    let weak = cx.weak_entity();
    let name = row.process_name.clone();
    let path = row.process_path.clone();
    line.context_menu(move |menu, _, _| super::row_menu::build(menu, &weak, &name, &path))
        .into_any_element()
}

/// The row's selection state as a checkbox; the whole row is the click target.
pub(in crate::ui) fn tick_box(selected: bool, cx: &Context<ProxyFilterApp>) -> Div {
    let theme = cx.theme();
    div()
        .flex_none()
        .size(px(14.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.))
        .border_1()
        .map(|b| {
            if selected {
                b.bg(theme.primary)
                    .border_color(theme.primary)
                    .text_color(theme.primary_foreground)
                    .child(Icon::new(IconName::Check).with_size(px(10.)))
            } else {
                b.border_color(theme.input)
            }
        })
}

/// Everything recorded about one connection. Beside the table on wide
/// windows, below it (shorter, two columns) on narrow ones.
pub(super) fn detail_panel(
    row: &ConnectionRecord,
    wide: bool,
    names: &display::ProxyNames,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let theme = cx.theme();
    let named = display::action_named(row, names);
    let fields = display::details(row).into_iter().map(|(label, value)| {
        let value = if label == tr::action() {
            named.clone()
        } else {
            value
        };
        h_flex()
            .min_w_0()
            .items_start()
            .gap_3()
            .py_1()
            .pr_3()
            .child(
                div()
                    .w(px(96.))
                    .flex_shrink_0()
                    .text_size(CAPTION)
                    .text_color(theme.muted_foreground)
                    .child(label),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(TABLE_TEXT)
                    .text_color(theme.foreground)
                    .child(value),
            )
    });
    let close = dt::icon_action("conn-detail-close", IconName::Close, tr::close_detail()).on_click(
        cx.listener(|this, _, _, cx| {
            this.conn_selected = None;
            cx.notify();
        }),
    );
    let title = h_flex()
        .flex_shrink_0()
        .w_full()
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .border_b_1()
        .border_color(theme.border)
        .child(app_icons::app_icon(
            &row.process_path,
            &row.process_name,
            20.,
            cx,
        ))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    clipped(display::process_name(row).to_owned())
                        .text_size(BODY)
                        .font_semibold(),
                )
                .child(dt::muted(
                    display::endpoint(&row.dst_host, row.dst_port),
                    cx,
                )),
        )
        .child(state_badge(row.state, cx))
        .child(close);
    let list = div()
        .id("conn-detail-fields")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .pl_3()
        .py_1p5();
    let list = if wide {
        list.children(fields.map(|f| f.w_full()))
    } else {
        list.child(
            h_flex()
                .w_full()
                .flex_wrap()
                .children(fields.map(|f| f.w_1_2())),
        )
    };
    v_flex()
        .flex_shrink_0()
        .min_h_0()
        .overflow_hidden()
        .rounded(CARD_RADIUS)
        .bg(theme.secondary)
        .border_1()
        .border_color(theme.border)
        .when(wide, |p| p.w(SIDE_PANEL_W))
        .when(!wide, |p| {
            p.w_full().flex_1().min_h(px(105.)).max_h(px(196.))
        })
        .child(title)
        .child(list)
}

fn state_badge(state: ConnectionState, cx: &App) -> Div {
    let theme = cx.theme();
    let color = match state {
        ConnectionState::Active => theme.success,
        ConnectionState::Closed => theme.muted_foreground,
        ConnectionState::Blocked => theme.warning,
        ConnectionState::Error => theme.danger,
    };
    semantic_badge(display::state_label(state), color, cx)
}

fn proto_badge(protocol: TransportProtocol, cx: &App) -> Div {
    let mc = palette::metric_colors(cx);
    let color = match protocol {
        TransportProtocol::Tcp => mc.down,
        TransportProtocol::Udp => mc.up,
        TransportProtocol::Quic => mc.active,
        TransportProtocol::Icmp | TransportProtocol::Any => cx.theme().muted_foreground,
    };
    semantic_badge(common::transport(protocol), color, cx)
}

pub(in crate::ui) fn line() -> Div {
    h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .text_size(CAPTION)
        .py_2()
        .gap_2()
}

pub(in crate::ui) fn flexible() -> Div {
    v_flex().gap_0p5().flex_1().min_w_0()
}

pub(in crate::ui) fn fixed(width: Pixels) -> Div {
    v_flex().gap_0p5().w(width).flex_shrink_0()
}

/// An address with its port: when space runs out the host is shortened and
/// the port stays whole, so two nodes on one host remain distinguishable.
pub(in crate::ui) fn endpoint_cell(text: &str) -> Div {
    let split = text.rsplit_once(':').filter(|(host, port)| {
        !host.is_empty()
            && !port.is_empty()
            && port.len() <= 5
            && port.bytes().all(|b| b.is_ascii_digit())
            && (!host.contains(':') || host.ends_with(']'))
    });
    match split {
        Some((host, port)) => div()
            .flex()
            .min_w_0()
            .child(clipped(host.to_owned()))
            .child(div().flex_shrink_0().child(format!(":{port}"))),
        None => clipped(text.to_owned()),
    }
}

pub(in crate::ui) fn clipped(value: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_ellipsis_middle()
        .child(value.into())
}
