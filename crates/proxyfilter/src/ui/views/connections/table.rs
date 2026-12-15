//! Connections views shared across Table (`List`), `Cards`, and `Compact` modes.
//! Table and Compact views reuse `widgets::data_table` so header tint, borders,
//! zebra striping, 3px left selection rail, sortable column chevrons and hover states
//! match Routing Rules 100% uniformly, while every row renders native Windows `.exe` icons.
use super::{common, display, select, tr, ConnSort, ConnectionStyle, Mode};
use crate::format::format_bytes;
use crate::ui::app_icons;
use crate::ui::components::hint;
use crate::ui::palette;
use crate::ui::tokens::{CAPTION, ROW_RADIUS, TABLE_COMPACT_ROW_H, TABLE_ROW_H, TABLE_TEXT};
use crate::ui::widgets::{data_table, pill::semantic_badge};
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{ConnectionRecord, ConnectionState};

const PROTOCOL: Pixels = px(62.);
const RESULT: Pixels = px(68.);
const TRAFFIC: Pixels = px(124.);
const COMPACT_BYTES: Pixels = px(78.);
const DURATION: Pixels = px(82.);
const ACTIONS_W: Pixels = px(86.);

#[allow(clippy::too_many_arguments)]
pub(super) fn render(
    rows: &[&ConnectionRecord],
    compact: bool,
    style: ConnectionStyle,
    mode: Mode,
    sort: ConnSort,
    sort_desc: bool,
    copied_id: Option<u64>,
    summary_text: &str,
    owner: &WeakEntity<ProxyFilterApp>,
    control: &Entity<Mode>,
    cx: &App,
) -> Div {
    match style {
        ConnectionStyle::List => render_table(
            rows,
            compact,
            mode,
            sort,
            sort_desc,
            copied_id,
            summary_text,
            owner,
            control,
            cx,
        ),
        ConnectionStyle::Compact => render_compact(
            rows,
            mode,
            sort,
            sort_desc,
            copied_id,
            summary_text,
            owner,
            control,
            cx,
        ),
        ConnectionStyle::Cards => {
            render_cards(rows, mode, copied_id, summary_text, owner, control, cx)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_table(
    rows: &[&ConnectionRecord],
    compact: bool,
    mode: Mode,
    sort: ConnSort,
    sort_desc: bool,
    copied_id: Option<u64>,
    summary_text: &str,
    owner: &WeakEntity<ProxyFilterApp>,
    control: &Entity<Mode>,
    cx: &App,
) -> Div {
    let border = cx.theme().border;
    data_table::table_card(cx)
        .child(heading(compact, sort, sort_desc, owner, cx))
        .children(rows.iter().enumerate().map(|(idx, row)| {
            let open = mode == Mode::Details(row.id);
            let copied = copied_id == Some(row.id);
            v_flex()
                .when(idx > 0, |cell| cell.border_t_1().border_color(border))
                .child(record(row, idx, compact, open, copied, owner, control, cx))
                .when(open, |cell| cell.child(details(row, cx)))
        }))
        .child(data_table::table_footer(cx).child(hint(summary_text.to_owned(), cx)))
}

#[allow(clippy::too_many_arguments)]
fn render_compact(
    rows: &[&ConnectionRecord],
    mode: Mode,
    sort: ConnSort,
    sort_desc: bool,
    copied_id: Option<u64>,
    summary_text: &str,
    owner: &WeakEntity<ProxyFilterApp>,
    control: &Entity<Mode>,
    cx: &App,
) -> Div {
    let theme = cx.theme().clone();
    let header = data_table::table_header(cx)
        .py_1p5()
        .child(fixed(px(176.)).child(sort_col(
            "conn-cmp-app",
            tr::app(),
            ConnSort::App,
            sort,
            sort_desc,
            owner,
            false,
            cx,
        )))
        .child(flexible().child(sort_col(
            "conn-cmp-target",
            tr::target(),
            ConnSort::Target,
            sort,
            sort_desc,
            owner,
            false,
            cx,
        )))
        .child(fixed(PROTOCOL).child(sort_col(
            "conn-cmp-proto",
            common::protocol(),
            ConnSort::Protocol,
            sort,
            sort_desc,
            owner,
            false,
            cx,
        )))
        .child(flexible().child(sort_col(
            "conn-cmp-rule",
            tr::action_rule(),
            ConnSort::Rule,
            sort,
            sort_desc,
            owner,
            false,
            cx,
        )))
        .child(fixed(COMPACT_BYTES).child(sort_col(
            "conn-cmp-up",
            tr::col_sent(),
            ConnSort::UpBytes,
            sort,
            sort_desc,
            owner,
            true,
            cx,
        )))
        .child(fixed(COMPACT_BYTES).child(sort_col(
            "conn-cmp-down",
            tr::col_recv(),
            ConnSort::DownBytes,
            sort,
            sort_desc,
            owner,
            true,
            cx,
        )))
        .child(fixed(RESULT).child(sort_col(
            "conn-cmp-state",
            tr::result(),
            ConnSort::State,
            sort,
            sort_desc,
            owner,
            false,
            cx,
        )))
        .child(fixed(ACTIONS_W).text_center().child(tr::view()));

    data_table::table_card(cx)
        .child(header)
        .children(rows.iter().enumerate().map(|(idx, row)| {
            let open = mode == Mode::Details(row.id);
            let copied = copied_id == Some(row.id);
            let active_row = open || copied;
            let hover_bg = theme.secondary_hover;
            let summary = display::copy_summary(row);
            let owner_click = owner.clone();
            let row_id = row.id;
            let item = h_flex()
                .id(("conn-compact", row_id))
                .w_full()
                .min_w_0()
                .h(TABLE_COMPACT_ROW_H)
                .items_center()
                .gap_2()
                .px_3()
                .text_size(CAPTION)
                .cursor_pointer()
                .when(idx > 0, |r| r.border_t_1().border_color(theme.border))
                .when(idx % 2 == 1 && !active_row, |r| {
                    r.bg(data_table::zebra_bg(cx))
                })
                .when(active_row, |r| r.bg(theme.sidebar_accent))
                .when(!active_row, |r| r.hover(move |s| s.bg(hover_bg)))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(summary.clone()));
                    let _ = owner_click.update(cx, |this, cx| {
                        this.conn_copied_id = Some(row_id);
                        this.message(tr::copied_connection());
                        cx.notify();
                    });
                })
                .child(data_table::row_rail(active_row, theme.primary))
                .child(
                    h_flex()
                        .w(px(176.))
                        .flex_shrink_0()
                        .items_center()
                        .gap_1p5()
                        .min_w_0()
                        .child(app_icons::app_icon(
                            &row.process_path,
                            &row.process_name,
                            16.,
                            cx,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_medium()
                                .truncate()
                                .child(display::process_name(row).to_owned()),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_ellipsis_middle()
                        .child(display::endpoint(&row.dst_host, row.dst_port)),
                )
                .child(
                    fixed(PROTOCOL)
                        .items_start()
                        .child(proto_badge(row.protocol, cx)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(theme.muted_foreground)
                        .child(format!("{} : {}", display::rule(row), display::action(row))),
                )
                .child(
                    div()
                        .w(COMPACT_BYTES)
                        .flex_shrink_0()
                        .text_right()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!("↑ {}", format_bytes(row.up_bytes))),
                )
                .child(
                    div()
                        .w(COMPACT_BYTES)
                        .flex_shrink_0()
                        .text_right()
                        .text_xs()
                        .child(format!("↓ {}", format_bytes(row.down_bytes))),
                )
                .child(fixed(RESULT).items_start().child(result(row.state, cx)))
                .child(
                    fixed(ACTIONS_W)
                        .items_end()
                        .child(row_actions(row, open, copied, owner, control, true, cx)),
                );
            v_flex()
                .child(item)
                .when(open, |cell| cell.child(details(row, cx)))
        }))
        .child(data_table::table_footer(cx).child(hint(summary_text.to_owned(), cx)))
}

fn render_cards(
    rows: &[&ConnectionRecord],
    mode: Mode,
    copied_id: Option<u64>,
    summary_text: &str,
    owner: &WeakEntity<ProxyFilterApp>,
    control: &Entity<Mode>,
    cx: &App,
) -> Div {
    let theme = cx.theme().clone();
    v_flex()
        .gap_2()
        .children(rows.iter().map(|row| {
            let open = mode == Mode::Details(row.id);
            let copied = copied_id == Some(row.id);
            let summary = display::copy_summary(row);
            let owner_click = owner.clone();
            let row_id = row.id;
            let target = display::endpoint(&row.dst_host, row.dst_port);
            let pid_text = if row.pid == 0 {
                tr::unknown_pid().to_owned()
            } else {
                tr::pid_short(row.pid)
            };
            v_flex()
                .id(("conn-card", row_id))
                .rounded(ROW_RADIUS)
                .border_1()
                .border_color(if copied || open {
                    theme.primary
                } else {
                    theme.border
                })
                .bg(if copied || open {
                    theme.primary.opacity(0.06)
                } else {
                    theme.secondary
                })
                .p_2p5()
                .gap_1p5()
                .cursor_pointer()
                .hover(|s| s.border_color(theme.input).bg(theme.secondary_hover))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(summary.clone()));
                    let _ = owner_click.update(cx, |this, cx| {
                        this.conn_copied_id = Some(row_id);
                        this.message(tr::copied_connection());
                        cx.notify();
                    });
                })
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .min_w_0()
                                .flex_1()
                                .child(app_icons::app_icon(
                                    &row.process_path,
                                    &row.process_name,
                                    20.,
                                    cx,
                                ))
                                .child(
                                    div()
                                        .text_size(TABLE_TEXT)
                                        .font_semibold()
                                        .truncate()
                                        .child(display::process_name(row).to_owned()),
                                )
                                .child(hint(pid_text, cx))
                                .child(proto_badge(row.protocol, cx))
                                .child(result(row.state, cx)),
                        )
                        .child(row_actions(row, open, copied, owner, control, false, cx)),
                )
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            v_flex()
                                .min_w_0()
                                .flex_1()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_size(TABLE_TEXT)
                                        .truncate()
                                        .text_ellipsis_middle()
                                        .child(target),
                                )
                                .child(hint(
                                    format!(
                                        "{}: {}  ->  {}",
                                        tr::rule_route(),
                                        display::rule(row),
                                        display::action(row)
                                    ),
                                    cx,
                                )),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_3()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(tr::recv_short(format_bytes(row.down_bytes)))
                                .child(tr::sent_short(format_bytes(row.up_bytes)))
                                .child(display::elapsed(row.lifetime_ms)),
                        ),
                )
                .when(open, |cell| cell.child(details(row, cx)))
        }))
        .child(div().px_1().child(hint(summary_text.to_owned(), cx)))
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

#[allow(clippy::too_many_arguments)]
fn sort_col(
    id: &'static str,
    label: impl Into<SharedString>,
    col_sort: ConnSort,
    active_sort: ConnSort,
    sort_desc: bool,
    owner: &WeakEntity<ProxyFilterApp>,
    right_align: bool,
    cx: &App,
) -> Stateful<Div> {
    let weak = owner.clone();
    let active = active_sort == col_sort && col_sort != ConnSort::Default;
    data_table::sort_header(
        id,
        label,
        active,
        sort_desc,
        right_align,
        move |_, _, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.set_conn_sort(col_sort);
                cx.notify();
            });
        },
        cx,
    )
}

fn heading(
    compact: bool,
    sort: ConnSort,
    sort_desc: bool,
    owner: &WeakEntity<ProxyFilterApp>,
    cx: &App,
) -> Div {
    data_table::table_header(cx)
        .child(flexible().child(sort_col(
            "conn-hdr-app",
            if compact { tr::app_target() } else { tr::app() },
            ConnSort::App,
            sort,
            sort_desc,
            owner,
            false,
            cx,
        )))
        .when(!compact, |row| {
            row.child(flexible().child(sort_col(
                "conn-hdr-target",
                tr::target(),
                ConnSort::Target,
                sort,
                sort_desc,
                owner,
                false,
                cx,
            )))
        })
        .child(fixed(PROTOCOL).child(sort_col(
            "conn-hdr-proto",
            if compact {
                tr::protocol_result()
            } else {
                common::protocol()
            },
            ConnSort::Protocol,
            sort,
            sort_desc,
            owner,
            false,
            cx,
        )))
        .child(flexible().child(sort_col(
            "conn-hdr-rule",
            tr::action_rule(),
            ConnSort::Rule,
            sort,
            sort_desc,
            owner,
            false,
            cx,
        )))
        .when(!compact, |row| {
            row.child(fixed(RESULT).child(sort_col(
                "conn-hdr-state",
                tr::result(),
                ConnSort::State,
                sort,
                sort_desc,
                owner,
                false,
                cx,
            )))
        })
        .child(fixed(TRAFFIC).child(sort_col(
            "conn-hdr-traffic",
            tr::traffic(),
            ConnSort::TotalBytes,
            sort,
            sort_desc,
            owner,
            true,
            cx,
        )))
        .child(fixed(DURATION).child(sort_col(
            "conn-hdr-duration",
            tr::duration(),
            ConnSort::Duration,
            sort,
            sort_desc,
            owner,
            true,
            cx,
        )))
        .child(fixed(ACTIONS_W).text_center().child(tr::view()))
}

pub(in crate::ui) fn clipped(value: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_ellipsis_middle()
        .child(value.into())
}

fn result(state: ConnectionState, cx: &App) -> Div {
    let theme = cx.theme();
    let color = match state {
        ConnectionState::Active => theme.success,
        ConnectionState::Closed => theme.muted_foreground,
        ConnectionState::Blocked => theme.warning,
        ConnectionState::Error => theme.danger,
    };
    semantic_badge(display::state_label(state), color, cx)
}

fn proto_badge(protocol: proxyfilter_core::TransportProtocol, cx: &App) -> Div {
    let theme = cx.theme();
    let mc = palette::metric_colors(cx);
    let color = match protocol {
        proxyfilter_core::TransportProtocol::Tcp => mc.down,
        proxyfilter_core::TransportProtocol::Udp => mc.up,
        proxyfilter_core::TransportProtocol::Quic => mc.active,
        proxyfilter_core::TransportProtocol::Icmp | proxyfilter_core::TransportProtocol::Any => {
            theme.muted_foreground
        }
    };
    semantic_badge(common::transport(protocol), color, cx).min_w(px(42.))
}

fn row_actions(
    row: &ConnectionRecord,
    open: bool,
    copied: bool,
    owner: &WeakEntity<ProxyFilterApp>,
    control: &Entity<Mode>,
    small_only: bool,
    cx: &App,
) -> Div {
    let id = row.id;
    let summary = display::copy_summary(row);
    let weak = owner.clone();
    let copy_btn = Button::new(("connection-copy", id))
        .xsmall()
        .ghost()
        .icon(if copied {
            IconName::Check
        } else {
            IconName::Copy
        })
        .tooltip(tr::copy_row())
        .on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(summary.clone()));
            let _ = weak.update(cx, |this, cx| {
                this.conn_copied_id = Some(id);
                this.message(tr::copied_connection());
                cx.notify();
            });
        });

    let label = if open { tr::hide() } else { tr::details() };
    let next = if open { Mode::List } else { Mode::Details(id) };
    let control = control.clone();
    let detail_btn = Button::new(("connection-detail", id))
        .xsmall()
        .ghost()
        .when(small_only, |b| b.label(label))
        .when(!small_only, |b| b.label(label))
        .toggled(open)
        .accessibility_label(tr::toggle(label, id))
        .on_click(move |_, _, cx| select(&control, next, cx));

    let _ = cx;
    h_flex()
        .flex_shrink_0()
        .items_center()
        .gap_0p5()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(copy_btn)
        .child(detail_btn)
}

#[allow(clippy::too_many_arguments)]
fn record(
    row: &ConnectionRecord,
    index: usize,
    compact: bool,
    open: bool,
    copied: bool,
    owner: &WeakEntity<ProxyFilterApp>,
    control: &Entity<Mode>,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let target = display::endpoint(&row.dst_host, row.dst_port);
    let hover_bg = theme.secondary_hover;
    let active_row = open || copied;
    let summary = display::copy_summary(row);
    let owner_click = owner.clone();
    let row_id = row.id;

    let mut cols = h_flex()
        .id(("conn-row", row_id))
        .w_full()
        .min_w_0()
        .h(TABLE_ROW_H)
        .items_center()
        .text_size(TABLE_TEXT)
        .gap_2()
        .px_3()
        .cursor_pointer()
        .when(index % 2 == 1 && !active_row, |r| {
            r.bg(data_table::zebra_bg(cx))
        })
        .when(active_row, |r| r.bg(theme.sidebar_accent))
        .when(!active_row, |r| r.hover(move |s| s.bg(hover_bg)))
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(summary.clone()));
            let _ = owner_click.update(cx, |this, cx| {
                this.conn_copied_id = Some(row_id);
                this.message(tr::copied_connection());
                cx.notify();
            });
        })
        .child(data_table::row_rail(active_row, theme.primary));

    let app_icon_el = app_icons::app_icon(&row.process_path, &row.process_name, 16., cx);

    if compact {
        let app_cell = h_flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap_1p5()
            .child(app_icon_el)
            .child(clipped(display::process_name(row).to_owned()).font_medium())
            .child(clipped(target).text_size(CAPTION).text_color(muted));
        cols = cols.child(app_cell).child(
            h_flex()
                .w(PROTOCOL)
                .flex_shrink_0()
                .items_center()
                .gap_1()
                .child(proto_badge(row.protocol, cx)),
        );
    } else {
        let app_cell = h_flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap_1p5()
            .child(app_icon_el)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_medium()
                    .child(display::process_name(row).to_owned()),
            )
            .when(row.pid != 0, |cell| {
                cell.child(
                    div()
                        .flex_shrink_0()
                        .text_size(CAPTION)
                        .text_color(muted)
                        .child(format!("#{}", row.pid)),
                )
            });
        cols = cols
            .child(app_cell)
            .child(div().flex_1().min_w_0().child(clipped(target)))
            .child(
                fixed(PROTOCOL)
                    .items_start()
                    .child(proto_badge(row.protocol, cx)),
            );
    }
    let path = h_flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap_1()
        .overflow_hidden()
        .child(
            div()
                .flex_shrink_0()
                .font_medium()
                .child(display::action(row)),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(CAPTION)
                .text_color(muted)
                .child(format!("· {}", display::rule(row))),
        );
    let traffic = h_flex()
        .w(TRAFFIC)
        .flex_shrink_0()
        .items_center()
        .justify_end()
        .gap_1p5()
        .text_size(CAPTION)
        .child(
            div()
                .text_color(theme.foreground)
                .child(format!("↓{}", format_bytes(row.down_bytes))),
        )
        .child(
            div()
                .text_color(muted)
                .child(format!("↑{}", format_bytes(row.up_bytes))),
        );
    let duration = div()
        .w(DURATION)
        .flex_shrink_0()
        .text_right()
        .text_size(CAPTION)
        .text_color(muted)
        .child(display::elapsed(row.lifetime_ms));
    cols.child(path)
        .when(!compact, |cols| {
            cols.child(fixed(RESULT).items_start().child(result(row.state, cx)))
        })
        .child(traffic)
        .child(duration)
        .child(
            fixed(ACTIONS_W)
                .items_end()
                .child(row_actions(row, open, copied, owner, control, false, cx)),
        )
}

fn details(row: &ConnectionRecord, cx: &App) -> Div {
    v_flex()
        .min_w_0()
        .mx_3()
        .mb_2()
        .bg(cx.theme().muted.opacity(0.45))
        .border_1()
        .border_color(cx.theme().border)
        .rounded(ROW_RADIUS)
        .p_3()
        .gap_1p5()
        .text_size(CAPTION)
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .child(app_icons::app_icon(
                    &row.process_path,
                    &row.process_name,
                    18.,
                    cx,
                ))
                .child(div().font_semibold().child(tr::fields())),
        )
        .children(display::details(row).into_iter().map(|(label, value)| {
            h_flex()
                .items_start()
                .gap_3()
                .child(hint(label, cx).w(px(116.)).flex_shrink_0())
                .child(div().min_w_0().flex_1().child(value))
        }))
}
